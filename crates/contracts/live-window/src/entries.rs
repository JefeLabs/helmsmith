//! A window of entries: the newest, appended.

use std::collections::VecDeque;

use helmsmith_protocol::live::LiveColumn;
use serde_json::Value;

/// The newest `limit` entries, each its time, then its values.
#[derive(Debug, Clone)]
pub struct EntriesWindow {
    pub(crate) columns: Vec<LiveColumn>,
    limit: usize,
    entries: VecDeque<Vec<Value>>,
}

impl EntriesWindow {
    pub fn new(columns: Vec<LiveColumn>, limit: usize) -> EntriesWindow {
        EntriesWindow {
            columns,
            limit,
            entries: VecDeque::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Appends `entries`, then drops the oldest past the limit.
    pub fn append(&mut self, entries: &[Vec<Value>]) {
        self.entries.extend(entries.iter().cloned());
        while self.entries.len() > self.limit {
            self.entries.pop_front();
        }
    }

    /// The entries, oldest first.
    pub fn entries(&self) -> &VecDeque<Vec<Value>> {
        &self.entries
    }
}
