//! The commands the Alerts entry sends to the daemon about its monitors and
//! alerts: the two reads (the monitors; the open alerts a page at a time,
//! and the newest recovered ones), a monitor made, edited, deleted, turned
//! on or off, and a mute or an unmute of a monitor or of one alert.
//!
//! The commands tell the model nothing: the caller dispatches the answer it
//! wants kept, and the daemon's `monitor_updated`, `alert_raised` and
//! `alert_recovered` events carry every change after it. Nothing here logs:
//! a monitor's label and filter and an alert's message are text the app does
//! not control.

use chrono::{DateTime, Utc};
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_client::{AlertFilter, AlertStates};
use helmsmith_protocol::ids::AlertId;
use helmsmith_protocol::monitor::{Alert, Monitor, NewMonitor};
use std::rc::Rc;

use super::{CommandSource, DaemonLink, LinkError};

/// The commands the Alerts entry sends to the daemon. [`DaemonLink`] is the
/// production implementation; headless tests inject a fake through
/// `ShellOptions::monitor_commands`. The futures are `'static` and need not
/// be `Send`, as for [`AgentCommands`](super::AgentCommands).
pub trait MonitorCommands {
    /// Every monitor the daemon keeps (a plugin's and a person's).
    fn monitors(&self) -> LocalBoxFuture<'static, Result<Vec<Monitor>, LinkError>>;
    /// Open alerts, newest first: `before` is the last of the page before,
    /// `limit` at most 500.
    fn open_alerts(
        &self,
        before: Option<AlertId>,
        limit: u32,
    ) -> LocalBoxFuture<'static, Result<Vec<Alert>, LinkError>>;
    /// The newest recovered alerts, `limit` at most 500.
    fn recovered_alerts(
        &self,
        limit: u32,
    ) -> LocalBoxFuture<'static, Result<Vec<Alert>, LinkError>>;
    /// Makes a person's monitor.
    fn create_monitor(
        &self,
        new: NewMonitor,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
    /// Replaces a person's monitor `id`.
    fn update_monitor(
        &self,
        id: String,
        new: NewMonitor,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
    /// Removes a person's monitor `id`, with its alerts.
    fn delete_monitor(&self, id: String) -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// Turns monitor `id` on or off.
    fn set_monitor_enabled(
        &self,
        id: String,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
    /// Mutes monitor `id` until `until`, or until it is unmuted.
    fn mute_monitor(
        &self,
        id: String,
        until: Option<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
    /// Ends the mute of monitor `id`.
    fn unmute_monitor(&self, id: String) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
    /// Mutes one alert until `until`, or until it is unmuted.
    fn mute_alert(
        &self,
        id: AlertId,
        until: Option<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<Alert, LinkError>>;
    /// Ends the mute of one alert.
    fn unmute_alert(&self, id: AlertId) -> LocalBoxFuture<'static, Result<Alert, LinkError>>;
}

/// The shell's access to [`MonitorCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait MonitorCommandsOf: CommandSource {
    /// The Alerts entry's commands: the ones the shell was given, else the
    /// link's; `None` while there is neither.
    fn monitor_commands(&self) -> Option<&dyn MonitorCommands> {
        match self.given().get::<Rc<dyn MonitorCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn MonitorCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> MonitorCommandsOf for T {}

/// Each command is the client's call with its owned arguments, sent on the
/// link's runtime as the tools' commands are.
impl MonitorCommands for DaemonLink {
    fn monitors(&self) -> LocalBoxFuture<'static, Result<Vec<Monitor>, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.monitors(None).await?) })
            .boxed_local()
    }

    fn open_alerts(
        &self,
        before: Option<AlertId>,
        limit: u32,
    ) -> LocalBoxFuture<'static, Result<Vec<Alert>, LinkError>> {
        let filter = AlertFilter {
            state: Some(AlertStates::Open),
            before,
            limit: Some(limit),
            monitor: None,
        };
        self.runner()
            .run(move |c, _| async move { Ok(c.alerts(&filter).await?) })
            .boxed_local()
    }

    fn recovered_alerts(
        &self,
        limit: u32,
    ) -> LocalBoxFuture<'static, Result<Vec<Alert>, LinkError>> {
        let filter = AlertFilter {
            state: Some(AlertStates::Recovered),
            limit: Some(limit),
            ..AlertFilter::default()
        };
        self.runner()
            .run(move |c, _| async move { Ok(c.alerts(&filter).await?) })
            .boxed_local()
    }

    fn create_monitor(
        &self,
        new: NewMonitor,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.create_monitor(&new).await?) })
            .boxed_local()
    }

    fn update_monitor(
        &self,
        id: String,
        new: NewMonitor,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.update_monitor(&id, &new).await?) })
            .boxed_local()
    }

    fn delete_monitor(&self, id: String) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.delete_monitor(&id).await?) })
            .boxed_local()
    }

    fn set_monitor_enabled(
        &self,
        id: String,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.set_monitor_enabled(&id, enabled).await?) })
            .boxed_local()
    }

    fn mute_monitor(
        &self,
        id: String,
        until: Option<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.mute_monitor(&id, until).await?) })
            .boxed_local()
    }

    fn unmute_monitor(&self, id: String) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.unmute_monitor(&id).await?) })
            .boxed_local()
    }

    fn mute_alert(
        &self,
        id: AlertId,
        until: Option<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<Alert, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.mute_alert(id, until).await?) })
            .boxed_local()
    }

    fn unmute_alert(&self, id: AlertId) -> LocalBoxFuture<'static, Result<Alert, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.unmute_alert(id).await?) })
            .boxed_local()
    }
}
