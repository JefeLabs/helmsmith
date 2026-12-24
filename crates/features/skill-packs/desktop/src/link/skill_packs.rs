//! What the link reads of the runtime's skill packs (`GET /v1/skill-packs`),
//! and the commands the feature sends: the list read again, a new list, the
//! person's answer to the fetch question, a pack address's tags, what each
//! pack holds, and a skill's text.
//!
//! A daemon older than skill packs answers 404: the reads say so
//! (`SkillPacksOlder`) and nothing more is asked of it. No log line here
//! holds an address or a sentence of the daemon's.

use std::sync::atomic::Ordering;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_client::{Client, ClientError};
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::skill_packs::{
    FetchSkillPacksRequest, PackTags, SkillCatalog, SkillPackChoice, SkillPacks,
};

use super::{logged_client_error, CommandSource, DaemonLink, Known, LinkError, OverviewReads};
use crate::model::Action;

/// The answer of a skill packs command.
pub type SkillPackAnswer<T> = LocalBoxFuture<'static, Result<T, LinkError>>;

/// The commands the feature sends to the daemon. [`DaemonLink`] is the
/// production implementation; headless tests inject a fake through
/// `ShellOptions::skill_pack_commands`. The futures are `'static` and need
/// not be `Send`.
pub trait SkillPackCommands {
    /// Reads the list again.
    fn refresh_skill_packs(&self) -> SkillPackAnswer<SkillPacks>;
    /// Sends the Workspace's whole list.
    fn put_skill_packs(&self, packs: Vec<SkillPackChoice>) -> SkillPackAnswer<SkillPacks>;
    /// Gives the person's answer to the fetch question.
    fn answer_skill_packs(&self, req: FetchSkillPacksRequest) -> SkillPackAnswer<SkillPacks>;
    /// Reads the tags at a pack's address.
    fn skill_pack_tags(&self, address: String) -> SkillPackAnswer<PackTags>;
    /// Reads what each pack of the list holds.
    fn skill_catalog(&self) -> SkillPackAnswer<SkillCatalog>;
    /// Reads the text of skill `skill` of pack `pack`.
    fn skill_text(&self, pack: String, skill: String) -> SkillPackAnswer<FileText>;
}

/// The shell's access to [`SkillPackCommands`]: the ones the shell was given,
/// else the link's; `None` while there is neither.
pub trait SkillPackCommandsOf: CommandSource {
    fn skill_pack_commands(&self) -> Option<&dyn SkillPackCommands> {
        match self.given().get::<std::rc::Rc<dyn SkillPackCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self
                .daemon_link()
                .map(|link| link as &dyn SkillPackCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> SkillPackCommandsOf for T {}

/// A read and an answer send the list they read, so a view shows it; a new
/// list's answer is taken by the push that sent it.
impl SkillPackCommands for DaemonLink {
    fn refresh_skill_packs(&self) -> SkillPackAnswer<SkillPacks> {
        let known = self.runner().known(Known::SkillPacks);
        self.runner()
            .run(move |c, tx| async move {
                let packs = c.skill_packs().await?;
                known.store(true, Ordering::Release);
                let _ = tx.send(Action::SkillPacksLoaded(packs.clone())).await;
                Ok(packs)
            })
            .boxed_local()
    }

    fn put_skill_packs(&self, packs: Vec<SkillPackChoice>) -> SkillPackAnswer<SkillPacks> {
        self.runner()
            .run(move |c, _| async move { Ok(c.put_skill_packs(&packs).await?) })
            .boxed_local()
    }

    fn answer_skill_packs(&self, req: FetchSkillPacksRequest) -> SkillPackAnswer<SkillPacks> {
        self.runner()
            .run(move |c, tx| async move {
                let packs = c.answer_skill_packs(&req).await?;
                let _ = tx.send(Action::SkillPacksLoaded(packs.clone())).await;
                Ok(packs)
            })
            .boxed_local()
    }

    fn skill_pack_tags(&self, address: String) -> SkillPackAnswer<PackTags> {
        self.runner()
            .run(move |c, _| async move { Ok(c.skill_pack_tags(&address).await?) })
            .boxed_local()
    }

    fn skill_catalog(&self) -> SkillPackAnswer<SkillCatalog> {
        self.runner()
            .run(move |c, _| async move { Ok(c.skill_catalog().await?) })
            .boxed_local()
    }

    fn skill_text(&self, pack: String, skill: String) -> SkillPackAnswer<FileText> {
        self.runner()
            .run(move |c, _| async move { Ok(c.skill_text(&pack, &skill).await?) })
            .boxed_local()
    }
}

/// Whether `e` is a daemon's 404: one older than skill packs.
pub fn is_older(e: &ClientError) -> bool {
    matches!(e, ClientError::Api { status: 404, .. })
}

/// Whether `e` is the skill text's own `404 skill_not_found`: the skill is
/// no longer in its pack. Told by its code from any other 404.
pub fn is_skill_not_found(e: &ClientError) -> bool {
    matches!(e, ClientError::Api { status: 404, code, .. } if code == "skill_not_found")
}

async fn read_at_connect(limit: std::time::Duration, client: Client) -> Action {
    let failure = match tokio::time::timeout(limit, client.skill_packs()).await {
        Ok(Ok(packs)) => return Action::SkillPacksLoaded(packs),
        Ok(Err(e)) if is_older(&e) => return Action::SkillPacksOlder,
        Ok(Err(e)) => logged_client_error(&e),
        Err(_) => format!("no answer in {limit:?}"),
    };
    tracing::warn!("cannot read the skill packs at connect, connecting without them: {failure}");
    Action::SkillPacksUnknown
}

async fn reread(client: Client) -> Option<Action> {
    match client.skill_packs().await {
        Ok(packs) => Some(Action::SkillPacksLoaded(packs)),
        Err(e) if is_older(&e) => Some(Action::SkillPacksOlder),
        Err(e) => {
            tracing::debug!(
                "cannot read the skill packs again: {}",
                logged_client_error(&e)
            );
            None
        }
    }
}

/// The skill packs' reads at connect and after each `skill_packs_updated`.
pub fn connect_reads() -> OverviewReads {
    OverviewReads::new(
        |limit, client| read_at_connect(limit, client).boxed(),
        |client| reread(client).boxed(),
    )
}
