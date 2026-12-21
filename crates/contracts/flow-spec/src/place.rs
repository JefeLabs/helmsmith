//! The place the validator is checking, written as flow-spec writes
//! places in its sentences.

use std::fmt;

use crate::error::CatalogError;

/// The place the validator is checking: the caller's label and a path
/// written as flow-spec writes it (`flows[0].nodes[2].config`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Where {
    pub label: String,
    pub path: String,
}

impl Where {
    /// The catalog's top: the label alone.
    pub fn top(label: &str) -> Where {
        Where {
            label: label.to_owned(),
            path: String::new(),
        }
    }

    /// One object key further: `.k`.
    pub fn key(&self, k: &str) -> Where {
        self.at(&format!(".{k}"))
    }

    /// One array index further: `[i]`.
    pub fn index(&self, i: usize) -> Where {
        self.at(&format!("[{i}]"))
    }

    /// `s` added as it is: `flows[0]`, `["cheap"]`.
    pub fn at(&self, s: &str) -> Where {
        Where {
            label: self.label.clone(),
            path: format!("{}{s}", self.path),
        }
    }

    /// An error at this place: `{label}: {path} {rest}`.
    pub fn error(&self, rest: &str) -> CatalogError {
        CatalogError::new(self.path.clone(), format!("{self} {rest}"))
    }

    /// An error about this place as a whole: `{label}: {path}: {rest}`,
    /// or `{label}: {rest}` at the top.
    pub fn error_colon(&self, rest: &str) -> CatalogError {
        CatalogError::new(self.path.clone(), format!("{self}: {rest}"))
    }
}

impl fmt::Display for Where {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            f.write_str(&self.label)
        } else {
            write!(f, "{}: {}", self.label, self.path)
        }
    }
}
