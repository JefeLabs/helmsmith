//! A flow file a person imports or exports. An import is one file of at
//! most 4 MiB holding a flow or a list of flows (`{ "flows": [...] }`,
//! flow-designer's export); an export is one flow, as two-space JSON.
//! Canvas positions are never in either.

use std::collections::BTreeSet;

use helmsmith_protocol::flow::is_flow_id;
use serde_json::{Map, Value};

/// The largest file an import reads.
pub const MAX_IMPORT_BYTES: u64 = 4 * 1024 * 1024;
/// A file that is neither a flow nor a list of flows.
pub const NOT_A_FLOW: &str = "This file is not a flow or a list of flows.";
/// A file over [`MAX_IMPORT_BYTES`].
pub const TOO_LARGE: &str = "This file is larger than 4 MB.";
/// A list of flows whose products were left out.
pub const PRODUCTS_LEFT_OUT: &str =
    "This file's products are not part of a flow and were left out.";

/// What an import read: each flow by its id, in the file's order, how many
/// flows were left out (an id that is not allowed, or one already read),
/// and whether the file held products.
#[derive(Clone, PartialEq)]
pub struct Imported {
    pub flows: Vec<(String, Value)>,
    pub left_out: u32,
    pub had_products: bool,
}

/// Counts only: never a flow.
impl std::fmt::Debug for Imported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Imported")
            .field("flows", &self.flows.len())
            .field("left_out", &self.left_out)
            .field("had_products", &self.had_products)
            .finish()
    }
}

impl Imported {
    /// What the import tells the person besides the flows it made.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.left_out > 0 {
            lines.push(left_out_sentence(self.left_out));
        }
        if self.had_products {
            lines.push(PRODUCTS_LEFT_OUT.to_owned());
        }
        lines
    }
}

/// `{n} flows were left out: their ids are not allowed.`
pub fn left_out_sentence(n: u32) -> String {
    if n == 1 {
        "1 flow was left out: its id is not allowed.".to_owned()
    } else {
        format!("{n} flows were left out: their ids are not allowed.")
    }
}

/// The flows of an imported file.
///
/// # Errors
/// The sentence that says why the file is not one: too large, not JSON,
/// neither a flow nor `{ "flows": [...] }`, or no flow left.
pub fn read_import(bytes: &[u8]) -> Result<Imported, String> {
    if bytes.len() as u64 > MAX_IMPORT_BYTES {
        return Err(TOO_LARGE.to_owned());
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| NOT_A_FLOW.to_owned())?;
    let Value::Object(object) = value else {
        return Err(NOT_A_FLOW.to_owned());
    };
    let (candidates, had_products) = if is_flow(&object) {
        (vec![Value::Object(object)], false)
    } else if let Some(Value::Array(flows)) = object.get("flows") {
        let products = object
            .get("products")
            .is_some_and(|p| !p.is_null() && p.as_array().is_none_or(|a| !a.is_empty()));
        (flows.clone(), products)
    } else {
        return Err(NOT_A_FLOW.to_owned());
    };
    let mut seen = BTreeSet::new();
    let mut flows = Vec::new();
    let mut left_out = 0u32;
    for candidate in candidates {
        let id = candidate
            .as_object()
            .filter(|flow| is_flow(flow))
            .and_then(|flow| flow.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        match id {
            Some(id) if is_flow_id(&id) && seen.insert(id.clone()) => flows.push((id, candidate)),
            _ => left_out = left_out.saturating_add(1),
        }
    }
    if flows.is_empty() {
        return Err(if left_out > 0 {
            left_out_sentence(left_out)
        } else {
            NOT_A_FLOW.to_owned()
        });
    }
    Ok(Imported {
        flows,
        left_out,
        had_products,
    })
}

/// A flow is an object with its steps in `nodes` and no list of flows.
fn is_flow(object: &Map<String, Value>) -> bool {
    object.get("nodes").is_some_and(Value::is_array) && !object.contains_key("flows")
}

/// `flow` as a file: two-space JSON and a final newline, its keys in their
/// order.
pub fn export_bytes(flow: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(flow).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn flow(id: &str) -> Value {
        json!({ "id": id, "nodes": [{ "id": "start", "kind": "trigger", "config": { "kind": "manual" } }], "edges": [] })
    }

    fn bytes(value: &Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap_or_default()
    }

    #[test]
    fn a_flow_or_a_list_is_read() {
        let one = read_import(&bytes(&flow("a"))).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(one.flows, vec![("a".to_owned(), flow("a"))]);
        assert_eq!((one.left_out, one.had_products), (0, false));
        let list = read_import(&bytes(&json!({ "flows": [flow("a"), flow("b")] })))
            .unwrap_or_else(|e| panic!("{e}"));
        let ids: Vec<&str> = list.flows.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert!(list.lines().is_empty());
    }

    #[test]
    fn products_and_bad_ids_are_said() {
        let file = json!({
            "flows": [flow("a"), flow("Bad"), flow("a"), "not a flow", flow("b")],
            "products": [{ "id": "p" }]
        });
        let read = read_import(&bytes(&file)).unwrap_or_else(|e| panic!("{e}"));
        let ids: Vec<&str> = read.flows.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(read.left_out, 3);
        assert!(read.had_products);
        assert_eq!(
            read.lines(),
            vec![
                "3 flows were left out: their ids are not allowed.".to_owned(),
                PRODUCTS_LEFT_OUT.to_owned()
            ]
        );
        assert_eq!(
            read_import(&bytes(&json!({ "flows": [flow("a")], "products": [] })))
                .map(|r| r.had_products),
            Ok(false)
        );
        assert_eq!(
            read_import(&bytes(&flow("Bad"))),
            Err("1 flow was left out: its id is not allowed.".to_owned())
        );
    }

    #[test]
    fn other_files_are_refused() {
        let layout = json!({ "a": { "start": { "x": 1, "y": 2 } } });
        for file in [
            bytes(&json!([flow("a")])),
            bytes(&json!({})),
            bytes(&layout),
            bytes(&json!({ "flows": [] })),
            b"{ half".to_vec(),
        ] {
            assert_eq!(read_import(&file).map(|_| ()), Err(NOT_A_FLOW.to_owned()));
        }
        let mut big = bytes(&flow("a"));
        big.resize(
            usize::try_from(MAX_IMPORT_BYTES).unwrap_or(usize::MAX) + 1,
            b' ',
        );
        assert_eq!(read_import(&big).map(|_| ()), Err(TOO_LARGE.to_owned()));
        let mut largest = bytes(&flow("a"));
        largest.resize(
            usize::try_from(MAX_IMPORT_BYTES).unwrap_or(usize::MAX),
            b' ',
        );
        assert!(read_import(&largest).is_ok());
    }

    #[test]
    fn an_export_reads_back_the_same() {
        let made: Value =
            serde_json::from_str(r#"{"nodes":[],"id":"a","edges":[],"description":"Made."}"#)
                .unwrap_or_else(|e| panic!("{e}"));
        let file = export_bytes(&made);
        let text = String::from_utf8(file.clone()).unwrap_or_default();
        assert!(text.starts_with("{\n  \"nodes\": []"), "{text}");
        assert!(text.ends_with("}\n"));
        let read = read_import(&file).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(read.flows, vec![("a".to_owned(), made)]);
    }
}
