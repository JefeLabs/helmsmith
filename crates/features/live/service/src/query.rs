//! What a subscription asks, checked against its source's declaration.

use helmsmith_protocol::live::{
    LiveCode, LiveColumn, LiveSubscription, LiveWindow, Shape, SourceDecl, MAX_ENTRY_FIELDS,
    MAX_POINT_FIELDS, MAX_ROW_FIELDS,
};

/// A checked subscription in canonical form: its source, the positions of its
/// fields in the declaration, and its window. Two subscriptions with equal
/// queries share a view.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Query {
    source: String,
    fields: Vec<usize>,
    window: LiveWindow,
}

impl Query {
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The positions of the asked fields among the declaration's.
    pub fn fields(&self) -> &[usize] {
        &self.fields
    }

    pub fn window(&self) -> LiveWindow {
        self.window
    }

    /// The columns of a reset for this query: the asked fields of `decl`.
    pub fn columns(&self, decl: &SourceDecl) -> Vec<LiveColumn> {
        self.fields
            .iter()
            .filter_map(|at| decl.fields.get(*at))
            .map(|f| LiveColumn {
                key: f.key.clone(),
                label: f.label.clone(),
                kind: f.kind,
                unit: f.unit,
                values: f.values.clone(),
            })
            .collect()
    }
}

/// The most fields a subscription to a source of `shape` asks for.
fn most_fields(shape: Shape) -> usize {
    match shape {
        Shape::Rows => MAX_ROW_FIELDS,
        Shape::Points => MAX_POINT_FIELDS,
        Shape::Entries => MAX_ENTRY_FIELDS,
    }
}

/// Checks `sub` against `decl`, in order: not live → `NotLive`; a filter →
/// `BadFilter`; a sort other than the declared order → `BadSort`; a window
/// of another shape → `ShapeMismatch`; a window out of bounds →
/// `WindowTooLarge`; an undeclared field, one not of a live type, or more
/// than the shape's bound → `UnknownField`.
///
/// # Errors
///
/// The first of those codes that applies.
pub fn check(decl: &SourceDecl, sub: &LiveSubscription) -> Result<Query, LiveCode> {
    if !decl.live {
        return Err(LiveCode::NotLive);
    }
    if sub.filter.is_some() {
        return Err(LiveCode::BadFilter);
    }
    if sub.sort.as_ref().is_some_and(|sort| *sort != decl.order) {
        return Err(LiveCode::BadSort);
    }
    if sub.window.shape() != decl.shape {
        return Err(LiveCode::ShapeMismatch);
    }
    if !sub.window.is_within_bounds() {
        return Err(LiveCode::WindowTooLarge);
    }
    if sub.fields.len() > most_fields(decl.shape) {
        return Err(LiveCode::UnknownField);
    }
    let fields = sub
        .fields
        .iter()
        .map(|asked| {
            decl.fields
                .iter()
                .position(|f| f.key == *asked && f.kind.is_live())
                .ok_or(LiveCode::UnknownField)
        })
        .collect::<Result<Vec<usize>, LiveCode>>()?;
    Ok(Query {
        source: decl.id.clone(),
        fields,
        window: sub.window,
    })
}
