//! A secret's value and the source the host asks for one. A plugin names a
//! secret; only the host sees its value.

pub mod agent_env;

use std::fmt;

use async_trait::async_trait;
use helmsmith_plugin_protocol::{CommandDecl, PluginId};

/// A secret value. Its `Debug` output is `Secret(..)`; it has no `Display` and no `Serialize`.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    /// The value itself, for building a request header. Never log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Why a source could not resolve a secret. No variant carries a secret
/// value, a command's output or path, or a system error's text; nothing in
/// this crate or the daemon makes one (the daemon's service never fails a
/// `get`), so only a source of a test's own does.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// `name` is the variable's name, never its value.
    #[error("environment variable {name} is not valid UTF-8")]
    NotUnicode { name: String },
}

/// Why a secret has no value: one sentence for a person, naming no value and
/// quoting nothing a command printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved(pub String);

/// [`SecretSource::resolve`]'s sentence when nothing provides the secret.
pub const NOTHING_CONFIGURED: &str = "nothing is configured for it";
/// [`SecretSource::resolve`]'s sentence when its source failed: the error
/// itself is logged.
pub const NOT_RESOLVED: &str = "it could not be resolved";

/// Resolves a plugin's secret by key.
#[async_trait]
pub trait SecretSource: Send + Sync {
    /// `Ok(None)` when nothing provides the secret.
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError>;

    /// The value, or why there is none. By default from [`Self::get`]: no
    /// value is [`NOTHING_CONFIGURED`]; an error is logged (plugin, key and
    /// the error) and is [`NOT_RESOLVED`]. The daemon's secrets service
    /// gives its own sentences and never reaches this default.
    async fn resolve(&self, plugin: &PluginId, key: &str) -> Result<Secret, Unresolved> {
        match self.get(plugin, key).await {
            Ok(Some(secret)) => Ok(secret),
            Ok(None) => Err(Unresolved(NOTHING_CONFIGURED.to_string())),
            Err(e) => {
                tracing::warn!(plugin = %plugin, key = %key, error = %e, "cannot resolve a plugin secret");
                Err(Unresolved(NOT_RESOLVED.to_string()))
            }
        }
    }

    /// The variables `decl` (a command of `plugin`) names in its `env`, each
    /// with its secret, in the map's order (by variable name); or, for the
    /// first that does not resolve, its key (the manifest's own `[[secrets]]`
    /// key, as `env` names it) and [`Self::resolve`]'s sentence, apart: a
    /// caller can then say which secret failed without repeating the
    /// sentence, which may name what the secret points at. Each is resolved
    /// through [`Self::resolve`], one after the other, and none after the
    /// first that does not resolve: a provider behind a later one is not run
    /// for nothing. A command without `env` asks for nothing.
    async fn command_env(
        &self,
        plugin: &PluginId,
        decl: &CommandDecl,
    ) -> Result<Vec<(String, Secret)>, (String, Unresolved)> {
        let mut vars = Vec::with_capacity(decl.env.len());
        for (name, key) in &decl.env {
            match self.resolve(plugin, key).await {
                Ok(secret) => vars.push((name.clone(), secret)),
                Err(unresolved) => return Err((key.clone(), unresolved)),
            }
        }
        Ok(vars)
    }

    /// Drops the values this source remembers for `plugin`, so the next
    /// `get` resolves them again (after a fresh sign-in, say). Sources that
    /// remember nothing do nothing.
    fn forget(&self, _plugin: &PluginId) {}
}
