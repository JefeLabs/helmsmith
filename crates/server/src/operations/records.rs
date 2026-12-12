//! The records a call of an operation is given: which, in which order, and how
//! many. Nothing here is logged, and no `Debug` here prints a record: its
//! fields are a plugin's text.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, Monitor, MonitorKind, MonitorTarget, ShapeRecord,
};
use smithagents_core::plugin::ResourceItem;
use smithagents_core::prompt_operation::{
    CallTarget, OperationScope, OperationTarget, PromptOperation, MAX_RECORDS_FILE_BYTES,
    MAX_SELECTION,
};
use smithagents_plugin_protocol::{Filter, ResourceDecl, SortDir};

use super::compose::record_text;
use super::rules::applies;
use super::OperationError;
use crate::monitors::{
    compare, resolve, MonitorError, MonitorService, ShapeSort, Watched, WatchedFilter,
};
use crate::plugins::{ItemsRequest, ManagerError, PluginManager};
use crate::record_intent::MAX_RECORD_ID_BYTES;
use crate::store::{ItemsQuery, Store};

// The sentences a call's `invalid_call` answers with. None quotes anything a
// client sent.
const TAKES_ONE: &str = "this operation takes one record";
const TAKES_SELECTED: &str = "this operation takes selected records";
const TAKES_VIEW: &str = "this operation takes the records of a view";
const NOT_THESE: &str = "this operation does not apply to these records";
const BAD_SELECTION: &str = "a selection is 1 to 10000 record ids";
const NOT_THIS_MONITOR: &str = "this operation does not apply to what this alert's monitor watches";
const BAD_VIEW: &str = "the view's sort, filter or parent is not valid for this resource";

/// How many records one read of a listing takes.
const PAGE: u32 = 200;

/// One resource the records came from.
#[derive(Clone)]
pub struct Source {
    pub plugin_id: String,
    pub plugin_name: String,
    pub decl: ResourceDecl,
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("plugin_id", &self.plugin_id)
            .field("resource", &self.decl.kind)
            .finish_non_exhaustive()
    }
}

/// The alert a call was made on.
#[derive(Clone)]
pub struct AlertContext {
    pub monitor_label: String,
    pub level: AlertLevel,
    pub opened_at: DateTime<Utc>,
    /// The alert's message, which can hold a record's text.
    pub message: String,
}

impl fmt::Debug for AlertContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AlertContext")
            .field("level", &self.level)
            .field("opened_at", &self.opened_at)
            .finish_non_exhaustive()
    }
}

/// What a call is given.
#[derive(Clone)]
pub struct Gathered {
    pub sources: Vec<Source>,
    /// Each record read, with its source's index, in the order handed over.
    pub records: Vec<(usize, ResourceItem)>,
    /// Records that match but were not read because of the cap.
    pub past_cap: u64,
    /// Records not read because their JSON lines passed 50 MiB.
    pub past_size: u64,
    /// Ids of a selection that name no stored record.
    pub missing: u64,
    pub alert: Option<AlertContext>,
}

impl fmt::Debug for Gathered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gathered")
            .field("sources", &self.sources)
            .field("records", &self.records.len())
            .field("past_cap", &self.past_cap)
            .field("past_size", &self.past_size)
            .field("missing", &self.missing)
            .field("alert", &self.alert.is_some())
            .finish()
    }
}

impl Gathered {
    fn new(sources: Vec<Source>) -> Self {
        Self {
            sources,
            records: Vec::new(),
            past_cap: 0,
            past_size: 0,
            missing: 0,
            alert: None,
        }
    }
}

/// What reading records needs.
pub struct Gather<'a> {
    pub store: &'a Store,
    pub plugins: &'a PluginManager,
    pub monitors: Option<&'a MonitorService>,
    pub now: DateTime<Utc>,
}

/// The records `target` names for `op`, in the view's order, at most `cap`
/// (`None`: no limit), reading no more once their JSON lines (as
/// `records.jsonl` holds them) pass 50 MiB.
///
/// # Errors
///
/// `InvalidCall` when the target does not fit the operation's scope or
/// target; `RecordNotFound` for a `row` whose record is not stored;
/// `AlertNotFound`; a manager's or store's failure.
pub async fn gather(
    g: &Gather<'_>,
    op: &PromptOperation,
    target: &CallTarget,
    cap: Option<u32>,
) -> Result<Gathered, OperationError> {
    match target {
        CallTarget::Records {
            plugin_id,
            resource,
            ids,
        } => row_or_selection(g, op, (plugin_id, resource), ids, cap).await,
        CallTarget::View {
            plugin_id,
            resource,
            q,
            sort,
            filter,
            parent,
        } => {
            let req = ItemsRequest {
                limit: PAGE,
                after: None,
                q: q.clone(),
                sort: sort.clone(),
                filter: filter.clone(),
                parent: parent.clone(),
            };
            view(g, op, (plugin_id, resource), req, cap).await
        }
        CallTarget::ShapeView {
            shape,
            filter,
            sort,
        } => shape_view(g, op, shape, filter.as_ref(), sort.as_deref(), cap).await,
        CallTarget::Alert { alert_id } => alert_records(g, op, *alert_id, cap).await,
    }
}

/// The records of an automatic run: the record that alerted (`each`), or the
/// monitor's matching records, newest first (`count`).
///
/// # Errors
///
/// As [`gather`].
pub async fn gather_for_alert(
    g: &Gather<'_>,
    op: &PromptOperation,
    monitor: &Monitor,
    alert: &Alert,
    cap: Option<u32>,
) -> Result<Gathered, OperationError> {
    let catalog = Catalog::read(g.plugins);
    let mut out = match (monitor.kind, op.applies_to.scope) {
        (MonitorKind::Each, OperationScope::Row) => each_alert(g, &catalog, op, alert).await?,
        (MonitorKind::Count, OperationScope::Dataset) => {
            count_alert(g, &catalog, op, monitor, cap).await?
        }
        (_, scope) => return Err(invalid(takes(scope))),
    };
    out.alert = Some(AlertContext {
        monitor_label: monitor.label.clone(),
        level: alert.level,
        opened_at: alert.opened_at,
        message: alert.message.clone(),
    });
    Ok(out)
}

/// One record's line of `records.jsonl`:
/// `{"plugin_id","resource","id","title","url","updated_at","fields"}`.
pub fn record_line(source: &Source, item: &ResourceItem) -> Value {
    json!({
        "plugin_id": source.plugin_id,
        "resource": source.decl.kind,
        "id": item.id,
        "title": item.title,
        "url": item.url,
        "updated_at": item.updated_at,
        "fields": item.fields,
    })
}

fn invalid(sentence: &str) -> OperationError {
    OperationError::InvalidCall(sentence.to_owned())
}

/// What a scope takes, as the sentence of a call that gives it something else.
fn takes(scope: OperationScope) -> &'static str {
    match scope {
        OperationScope::Row => TAKES_ONE,
        OperationScope::Selection => TAKES_SELECTED,
        OperationScope::Dataset => TAKES_VIEW,
    }
}

/// Refuses a view's records to an operation that does not take them.
fn takes_a_view(op: &PromptOperation) -> Result<(), OperationError> {
    match op.applies_to.scope {
        OperationScope::Dataset => Ok(()),
        scope => Err(invalid(takes(scope))),
    }
}

/// The resources and plugin names this daemon holds, copied out once per call.
struct Catalog {
    watched: Vec<Watched>,
    names: BTreeMap<String, String>,
}

impl Catalog {
    fn read(plugins: &PluginManager) -> Self {
        let (watched, _) = plugins.monitor_inputs();
        let (_, names) = plugins.operation_inputs();
        Self { watched, names }
    }

    fn resource(&self, plugin_id: &str, resource: &str) -> Option<&Watched> {
        self.watched
            .iter()
            .find(|w| w.plugin_id == plugin_id && w.decl.kind == resource)
    }

    fn source(&self, w: &Watched) -> Source {
        Source {
            plugin_id: w.plugin_id.clone(),
            plugin_name: self
                .names
                .get(&w.plugin_id)
                .cloned()
                .unwrap_or_else(|| w.plugin_id.clone()),
            decl: w.decl.clone(),
        }
    }

    /// The resource a call names, when the operation takes its records.
    fn taken_by(
        &self,
        op: &PromptOperation,
        (plugin_id, resource): (&str, &str),
    ) -> Result<&Watched, OperationError> {
        self.resource(plugin_id, resource)
            .filter(|w| applies(&op.applies_to.target, plugin_id, &w.decl))
            .ok_or_else(|| invalid(NOT_THESE))
    }
}

/// How many records a cap allows.
fn limit_of(cap: Option<u32>) -> usize {
    cap.map_or(usize::MAX, |c| usize::try_from(c).unwrap_or(usize::MAX))
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// How many bytes of `records.jsonl` the records read so far take: once a
/// record would pass the file's bound, it and every one after it are left out.
struct Budget {
    used: u64,
    stopped: bool,
}

impl Budget {
    fn new() -> Self {
        Self {
            used: 0,
            stopped: false,
        }
    }

    /// Whether `item`'s line, as [`record_text`] writes it, still fits.
    fn takes(&mut self, source: &Source, item: &ResourceItem) -> bool {
        if self.stopped {
            return false;
        }
        let line = count(record_text(&record_line(source, item)).len());
        let size = line.saturating_add(1);
        if self.used.saturating_add(size) > MAX_RECORDS_FILE_BYTES {
            self.stopped = true;
            return false;
        }
        self.used += size;
        true
    }
}

/// Sets what a listing's read left out: of the `total` that match, those past
/// the cap, and, when the size bound stopped the read, those it cut.
fn finish(out: &mut Gathered, total: u64, wanted: u64, stopped: bool) {
    out.past_cap = total.saturating_sub(wanted);
    if stopped {
        out.past_size = wanted.saturating_sub(count(out.records.len()));
    }
}

/// A manager's refusal of a view's request, as a call's. Every variant is
/// named, so one added to `ManagerError` is placed here before it builds.
fn view_error(e: ManagerError) -> OperationError {
    match e {
        ManagerError::UnknownPlugin | ManagerError::UnknownResource => invalid(NOT_THESE),
        ManagerError::InvalidSort(_) | ManagerError::InvalidFilter(_) => invalid(BAD_VIEW),
        ManagerError::Store(e) => OperationError::Store(e),
        // A listing and its count answer none of these.
        ManagerError::Disabled
        | ManagerError::Busy
        | ManagerError::InvalidSettings(_)
        | ManagerError::NotAllowed
        | ManagerError::UnknownCommand
        | ManagerError::UnknownTool
        | ManagerError::NoIconFile
        | ManagerError::InstallInProgress
        | ManagerError::Install(_)
        | ManagerError::Command(_)
        | ManagerError::CommandSecret { .. }
        | ManagerError::NotATicket
        | ManagerError::UnknownRecord
        | ManagerError::UnknownAction
        | ManagerError::InvalidTargets(_)
        | ManagerError::InvalidInputs(_)
        | ManagerError::ActionInProgress
        | ManagerError::UnknownRun
        | ManagerError::UnknownBatch
        | ManagerError::NotCancellable
        | ManagerError::NotApprovable
        | ManagerError::PlanChanged
        | ManagerError::BadApprovals(_)
        | ManagerError::Panicked
        | ManagerError::MiseTakenAway
        | ManagerError::InvalidVocabulary(_)
        | ManagerError::VocabularyNotRebuilt => invalid(BAD_VIEW),
    }
}

/// One record (`row`), or the selected ones in the order given (`selection`):
/// an id named twice is read once, where it was first named, and a selected
/// id no longer stored is counted, not read.
async fn row_or_selection(
    g: &Gather<'_>,
    op: &PromptOperation,
    (plugin_id, resource): (&str, &str),
    ids: &[String],
    cap: Option<u32>,
) -> Result<Gathered, OperationError> {
    let row = match op.applies_to.scope {
        OperationScope::Row if ids.len() == 1 => true,
        OperationScope::Row => return Err(invalid(TAKES_ONE)),
        OperationScope::Selection => {
            let fits = (1..=MAX_SELECTION).contains(&ids.len())
                && ids
                    .iter()
                    .all(|id| (1..=MAX_RECORD_ID_BYTES).contains(&id.len()));
            if !fits {
                return Err(invalid(BAD_SELECTION));
            }
            false
        }
        OperationScope::Dataset => return Err(invalid(TAKES_VIEW)),
    };
    let catalog = Catalog::read(g.plugins);
    let w = catalog.taken_by(op, (plugin_id, resource))?;
    let limit = limit_of(cap);
    let mut out = Gathered::new(vec![catalog.source(w)]);
    let mut budget = Budget::new();
    let mut named = BTreeSet::new();
    let ids: Vec<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| named.insert(*id))
        .collect();
    for (i, id) in ids.iter().copied().enumerate() {
        let remaining = count(ids.len() - i);
        if out.records.len() >= limit {
            out.past_cap = remaining;
            break;
        }
        let Some(item) = g.store.get_item(plugin_id, resource, id).await? else {
            if row {
                return Err(OperationError::RecordNotFound);
            }
            out.missing += 1;
            continue;
        };
        if !budget.takes(&out.sources[0], &item) {
            let room = count(limit - out.records.len());
            out.past_size = remaining.min(room);
            out.past_cap = remaining - out.past_size;
            break;
        }
        out.records.push((0, item));
    }
    Ok(out)
}

/// A resource's view, paged through the manager as the view lists it.
async fn view(
    g: &Gather<'_>,
    op: &PromptOperation,
    (plugin_id, resource): (&str, &str),
    mut req: ItemsRequest,
    cap: Option<u32>,
) -> Result<Gathered, OperationError> {
    takes_a_view(op)?;
    let catalog = Catalog::read(g.plugins);
    let w = catalog.taken_by(op, (plugin_id, resource))?;
    let total = g
        .plugins
        .count_items(plugin_id, resource, &req)
        .await
        .map_err(view_error)?;
    let wanted = total.min(count(limit_of(cap)));
    let mut out = Gathered::new(vec![catalog.source(w)]);
    let mut budget = Budget::new();
    let mut stopped = false;
    'pages: while count(out.records.len()) < wanted {
        let page = g
            .plugins
            .items(plugin_id, resource, req.clone())
            .await
            .map_err(view_error)?;
        for item in page.items {
            if count(out.records.len()) >= wanted {
                break 'pages;
            }
            if !budget.takes(&out.sources[0], &item) {
                stopped = true;
                break 'pages;
            }
            out.records.push((0, item));
        }
        match page.next {
            Some(next) => req.after = Some(next),
            None => break,
        }
    }
    finish(&mut out, total, wanted, stopped);
    Ok(out)
}

/// A view over a shape: every resource of it, its role filter and its sort.
/// The operation takes it when it applies to the resource of every record
/// that matches, whether or not the cap lets that record through; a
/// resource it does not apply to and where nothing matches is left out.
async fn shape_view(
    g: &Gather<'_>,
    op: &PromptOperation,
    shape: &str,
    filter: Option<&Value>,
    sort: Option<&str>,
    cap: Option<u32>,
) -> Result<Gathered, OperationError> {
    takes_a_view(op)?;
    let sort = match sort {
        Some(raw) => ShapeSort::parse(raw).ok_or_else(|| invalid(BAD_VIEW))?,
        None => ShapeSort::UpdatedAt(SortDir::Desc),
    };
    let catalog = Catalog::read(g.plugins);
    let none = json!({});
    let target = MonitorTarget::Shape {
        shape: shape.to_owned(),
    };
    let resolved = resolve(&target, filter.unwrap_or(&none), &catalog.watched);
    if resolved.broken.is_some() {
        return Err(invalid(BAD_VIEW));
    }
    let mut sources = Vec::new();
    for source in resolved.sources {
        let WatchedFilter { watched, filter } = &source;
        if applies(&op.applies_to.target, &watched.plugin_id, &watched.decl) {
            sources.push(source);
            continue;
        }
        // A resource whose filter matches nothing is not read.
        let Some(filter) = filter else { continue };
        let matching = g
            .store
            .count_matching(&watched.plugin_id, &watched.decl, Some(filter), g.now)
            .await?;
        if matching > 0 {
            return Err(invalid(NOT_THESE));
        }
    }
    merged(g, &catalog, sources, sort, cap).await
}

/// The records of `sources`, each listed in `sort`'s order up to the cap,
/// merged in that order and cut at the cap.
async fn merged(
    g: &Gather<'_>,
    catalog: &Catalog,
    sources: Vec<WatchedFilter>,
    sort: ShapeSort,
    cap: Option<u32>,
) -> Result<Gathered, OperationError> {
    let limit = limit_of(cap);
    // Each record read, with the index of its source in `listed`.
    let mut read: Vec<(usize, ShapeRecord)> = Vec::new();
    let mut listed = Vec::new();
    let mut total = 0_u64;
    for WatchedFilter { watched, filter } in sources {
        // A resource whose filter matches nothing is not read.
        let Some(filter) = filter else { continue };
        let source = catalog.source(&watched);
        total += g
            .store
            .count_matching(&watched.plugin_id, &watched.decl, Some(&filter), g.now)
            .await?;
        let items = list_resource(g, &source, &filter, sort, limit).await?;
        let at = listed.len();
        read.extend(items.into_iter().map(|item| {
            let record = ShapeRecord {
                plugin_id: source.plugin_id.clone(),
                resource: source.decl.kind.clone(),
                item,
            };
            (at, record)
        }));
        listed.push(source);
    }
    read.sort_by(|(_, a), (_, b)| compare(a, b, sort));
    read.truncate(limit);
    let mut out = Gathered::new(listed);
    let mut budget = Budget::new();
    let mut stopped = false;
    for (at, record) in read {
        if !budget.takes(&out.sources[at], &record.item) {
            stopped = true;
            break;
        }
        out.records.push((at, record.item));
    }
    let wanted = total.min(count(limit));
    finish(&mut out, total, wanted, stopped);
    Ok(out)
}

/// One resource's records that match `filter`, in `sort`'s order, at most
/// `limit`, and none past the first whose line passes the file's bound with
/// this resource's records alone. That one is kept, last: the merge reaches it
/// with no less than this resource's records before it, so it stops there,
/// and no record of another resource that comes after it is read.
async fn list_resource(
    g: &Gather<'_>,
    source: &Source,
    filter: &Filter,
    sort: ShapeSort,
    limit: usize,
) -> Result<Vec<ResourceItem>, OperationError> {
    let mut items = Vec::new();
    let mut budget = Budget::new();
    let mut after: Option<String> = None;
    while items.len() < limit {
        let query = ItemsQuery {
            limit: PAGE,
            after: after.as_deref(),
            q: None,
            sort: sort.parts(),
            filter: Some(filter),
            parent: None,
        };
        let page = g
            .store
            .list_items(&source.plugin_id, &source.decl, &query, g.now)
            .await?;
        for item in page.items {
            if items.len() >= limit {
                break;
            }
            let fits = budget.takes(source, &item);
            items.push(item);
            if !fits {
                return Ok(items);
            }
        }
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    Ok(items)
}

/// A call on an alert: the alert and its monitor, then as an automatic run's.
async fn alert_records(
    g: &Gather<'_>,
    op: &PromptOperation,
    alert_id: AlertId,
    cap: Option<u32>,
) -> Result<Gathered, OperationError> {
    let stored = g
        .store
        .alert(alert_id)
        .await?
        .ok_or(OperationError::AlertNotFound)?;
    let monitors = g.monitors.ok_or(OperationError::AlertNotFound)?;
    let monitor = monitors
        .get(&stored.alert.monitor_id)
        .await
        .map_err(|e| match e {
            MonitorError::NotFound => OperationError::AlertNotFound,
            other => OperationError::Monitor(other),
        })?;
    gather_for_alert(g, op, &monitor, &stored.alert, cap).await
}

/// The record an `each` alert is about.
async fn each_alert(
    g: &Gather<'_>,
    catalog: &Catalog,
    op: &PromptOperation,
    alert: &Alert,
) -> Result<Gathered, OperationError> {
    let not_this = || invalid(NOT_THIS_MONITOR);
    let record = alert.record.as_ref().ok_or_else(not_this)?;
    let w = catalog
        .resource(&record.plugin_id, &record.resource)
        .filter(|w| applies(&op.applies_to.target, &w.plugin_id, &w.decl))
        .ok_or_else(not_this)?;
    let item = g
        .store
        .get_item(&record.plugin_id, &record.resource, &record.id)
        .await?
        .ok_or(OperationError::RecordNotFound)?;
    let mut out = Gathered::new(vec![catalog.source(w)]);
    out.records.push((0, item));
    Ok(out)
}

/// The records a `count` monitor matches, newest first.
async fn count_alert(
    g: &Gather<'_>,
    catalog: &Catalog,
    op: &PromptOperation,
    monitor: &Monitor,
    cap: Option<u32>,
) -> Result<Gathered, OperationError> {
    let not_this = || invalid(NOT_THIS_MONITOR);
    if !takes_monitor(catalog, op, &monitor.target) {
        return Err(not_this());
    }
    let resolved = resolve(&monitor.target, &monitor.filter, &catalog.watched);
    if resolved.broken.is_some() {
        return Err(not_this());
    }
    merged(
        g,
        catalog,
        resolved.sources,
        ShapeSort::UpdatedAt(SortDir::Desc),
        cap,
    )
    .await
}

/// Whether the operation takes the records a monitor over `target` watches.
fn takes_monitor(catalog: &Catalog, op: &PromptOperation, target: &MonitorTarget) -> bool {
    match (&op.applies_to.target, target) {
        (OperationTarget::Shape { shape: a }, MonitorTarget::Shape { shape: b }) => a == b,
        (OperationTarget::Resource { .. }, MonitorTarget::Shape { .. }) => false,
        (
            op_target,
            MonitorTarget::Resource {
                plugin_id,
                resource,
            },
        ) => catalog
            .resource(plugin_id, resource)
            .is_some_and(|w| applies(op_target, plugin_id, &w.decl)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_budget_counts_a_line_as_the_records_file_holds_it() {
        let source = Source {
            plugin_id: "tickets".into(),
            plugin_name: "Tickets".into(),
            decl: serde_json::from_value(
                json!({"kind": "ticket", "label": "Tickets", "interval_secs": 3600}),
            )
            .unwrap(),
        };
        // Each U+200B is three bytes as it is, six escaped.
        let item = ResourceItem {
            id: "T1".into(),
            title: "\u{200b}".repeat(100),
            url: None,
            updated_at: None,
            version: None,
            fields: json!({}),
            synced_at: Utc::now(),
        };
        let mut budget = Budget::new();
        assert!(budget.takes(&source, &item));
        let line = record_text(&record_line(&source, &item));
        assert_eq!(budget.used, count(line.len() + 1));
    }
}
