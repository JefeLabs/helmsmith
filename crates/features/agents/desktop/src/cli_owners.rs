//! Which window of this app holds each agent's CLI: the one that opened it, or took it with
//! `Use here`. That window's chat tab of the agent draws the CLI; every other view of the agent
//! shows the lock line and cannot take it over. The daemon lets an attach take a terminal (a
//! window's own reconnect needs that), so the rule is the app's.

use std::collections::HashMap;

use gpui_kit::{AnyWindowHandle, App, Global};
use helmsmith_protocol::ids::AgentId;

use crate::cli_vm::CliHold;

/// By agent, the window that holds its CLI.
#[derive(Default)]
pub struct CliOwners(HashMap<AgentId, AnyWindowHandle>);

impl Global for CliOwners {}

impl CliOwners {
    /// Who holds `agent`'s CLI, as seen from `window`. A window that is gone holds nothing.
    pub fn hold(agent: AgentId, window: AnyWindowHandle, cx: &App) -> CliHold {
        let Some(owners) = cx.try_global::<CliOwners>() else {
            return CliHold::Nobody;
        };
        match owners.0.get(&agent) {
            Some(held) if *held == window => CliHold::Here,
            Some(held) if cx.windows().contains(held) => CliHold::Elsewhere,
            Some(_) | None => CliHold::Nobody,
        }
    }

    /// `window` holds `agent`'s CLI from now on.
    pub fn take(agent: AgentId, window: AnyWindowHandle, cx: &mut App) {
        cx.default_global::<CliOwners>().0.insert(agent, window);
    }

    /// `agent`'s CLI is held by no window: it ended, or its holder let it go.
    pub fn release(agent: AgentId, cx: &mut App) {
        cx.default_global::<CliOwners>().0.remove(&agent);
    }
}
