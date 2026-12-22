//! A window of rows: the rows it holds by key, and their order, which the
//! daemon decides.

use std::collections::HashMap;

use helmsmith_protocol::live::LiveColumn;
use serde_json::Value;

/// The key of a row: its first value, which is text.
pub(crate) fn row_key(row: &[Value]) -> Option<&str> {
    row.first().and_then(Value::as_str)
}

/// At most `limit` rows, in the order last given. A row not named by the
/// order is not held.
#[derive(Debug, Clone)]
pub struct RowsWindow {
    pub(crate) columns: Vec<LiveColumn>,
    limit: usize,
    rows: HashMap<String, Vec<Value>>,
    order: Vec<String>,
}

impl RowsWindow {
    pub fn new(columns: Vec<LiveColumn>, limit: usize) -> RowsWindow {
        RowsWindow {
            columns,
            limit,
            rows: HashMap::new(),
            order: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Replaces everything with `rows`, in `order` (or as they come).
    pub fn replace(&mut self, rows: &[Vec<Value>], order: Option<&[String]>) {
        self.rows.clear();
        self.order.clear();
        let keys: Vec<String> = match order {
            Some(order) => order.to_vec(),
            None => rows
                .iter()
                .filter_map(|r| row_key(r).map(str::to_string))
                .collect(),
        };
        self.upsert(rows);
        self.set_order(&keys);
    }

    /// `gone`, then `rows`, then `order`: order keys with no row held are
    /// ignored, and rows the order does not name leave.
    pub fn apply(&mut self, gone: &[String], rows: &[Vec<Value>], order: Option<&[String]>) {
        for key in gone {
            self.rows.remove(key);
            self.order.retain(|k| k != key);
        }
        self.upsert(rows);
        let order = order.map_or_else(|| self.order.clone(), <[String]>::to_vec);
        self.set_order(&order);
    }

    fn upsert(&mut self, rows: &[Vec<Value>]) {
        for row in rows {
            if let Some(key) = row_key(row) {
                self.rows.insert(key.to_string(), row.clone());
            }
        }
    }

    fn set_order(&mut self, order: &[String]) {
        let mut seen = std::collections::HashSet::new();
        self.order = order
            .iter()
            .filter(|k| self.rows.contains_key(*k) && seen.insert(k.as_str()))
            .take(self.limit)
            .cloned()
            .collect();
        let held: std::collections::HashSet<&String> = self.order.iter().collect();
        self.rows.retain(|k, _| held.contains(k));
    }

    /// The rows in order.
    pub fn rows(&self) -> impl Iterator<Item = &Vec<Value>> {
        self.order.iter().filter_map(|k| self.rows.get(k))
    }

    /// The keys in order.
    pub fn order(&self) -> &[String] {
        &self.order
    }
}
