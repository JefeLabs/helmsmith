//! The daemon's routes, read from its route files: the `.rs` files
//! directly in the route folders. A `.route(` in a comment, a string or a
//! `#[cfg(test)]` item is no route. A folder inside a route folder, or a
//! route declared in any other file the search finds, is refused: its
//! routes would be missing from the wire's schema without anyone seeing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct RouteSpec {
    pub(crate) path: String,
    pub(crate) method: String,
}

/// The route methods, by the name of the function that makes each.
const METHODS: [(&str, &str); 5] = [
    ("get", "GET"),
    ("post", "POST"),
    ("patch", "PATCH"),
    ("put", "PUT"),
    ("delete", "DELETE"),
];

/// Every route of the daemon, sorted, from the `.rs` files directly in
/// `route_dirs` (paths from the repository's root): `files` is every `.rs`
/// file searched, each with its path from the root and its text. A test
/// module's file is not read.
pub(crate) fn routes_of(
    files: &[(PathBuf, String)],
    route_dirs: &[&str],
) -> Result<Vec<RouteSpec>, String> {
    let codes: Vec<(&Path, Code)> = files
        .iter()
        .map(|(path, text)| (path.as_path(), Code::of(text)))
        .collect();
    let for_tests: BTreeMap<&Path, &BTreeSet<String>> = codes
        .iter()
        .map(|(path, code)| (*path, &code.test_modules))
        .collect();
    let mut routes = Vec::new();
    let mut refused = BTreeSet::new();
    for (path, code) in &codes {
        if code.whole_file_is_a_test || in_a_test_module(path, &for_tests) {
            continue;
        }
        let route_dir = route_dirs
            .iter()
            .find(|dir| path.starts_with(dir))
            .map(Path::new);
        match route_dir {
            Some(dir) if path.parent() == Some(dir) => {
                routes.extend(routes_in(path, code)?);
            }
            Some(dir) => {
                let inner = path
                    .strip_prefix(dir)
                    .ok()
                    .and_then(|rest| rest.components().next())
                    .map_or_else(PathBuf::new, |first| dir.join(first));
                refused.insert(format!(
                    "{} is a folder inside the route folder {}, and only the files directly \
                     in a route folder are read: list it among the route folders",
                    inner.display(),
                    dir.display()
                ));
            }
            None if declares_a_route(code)? => {
                refused.insert(format!(
                    "{} declares a route outside the route folders ({}), where it is not \
                     read: list its folder among them",
                    path.display(),
                    route_dirs.join(", ")
                ));
            }
            None => {}
        }
    }
    if !refused.is_empty() {
        return Err(refused.into_iter().collect::<Vec<_>>().join("\n"));
    }
    if routes.is_empty() {
        return Err(format!(
            "no routes parsed from the route folders ({})",
            route_dirs.join(", ")
        ));
    }
    routes.sort();
    routes.dedup();
    Ok(routes)
}

/// Whether the module of the file at `path` is, or is inside, one that a
/// file declares under `#[cfg(test)]` (`mod tests;`). The module `name` in
/// the folder `dir` is declared by `dir/mod.rs`, `dir/lib.rs`,
/// `dir/main.rs` or the file `dir.rs` beside the folder.
fn in_a_test_module(path: &Path, for_tests: &BTreeMap<&Path, &BTreeSet<String>>) -> bool {
    let declared = |dir: &Path, name: &str| {
        let mut declarers: Vec<PathBuf> = ["mod.rs", "lib.rs", "main.rs"]
            .iter()
            .map(|file| dir.join(file))
            .collect();
        if dir.file_name().is_some() {
            declarers.push(dir.with_extension("rs"));
        }
        declarers.iter().any(|declarer| {
            for_tests
                .get(declarer.as_path())
                .is_some_and(|names| names.contains(name))
        })
    };
    let mut dir = PathBuf::new();
    let components: Vec<_> = path.components().collect();
    for (at, component) in components.iter().enumerate() {
        let name = if at + 1 == components.len() {
            path.file_stem().and_then(|stem| stem.to_str())
        } else {
            component.as_os_str().to_str()
        };
        if name.is_some_and(|name| declared(&dir, name)) {
            return true;
        }
        dir.push(component);
    }
    false
}

/// The routes the `.route(` calls of the file at `path` declare.
fn routes_in(path: &Path, code: &Code) -> Result<Vec<RouteSpec>, String> {
    let mut routes = Vec::new();
    for (body, _) in code.route_calls(path)? {
        let first_quote = body.find('"').ok_or_else(|| {
            format!(
                "missing path literal in .route({body}) in {}",
                path.display()
            )
        })?;
        let after_first = &body[first_quote + 1..];
        let end_quote = after_first.find('"').ok_or_else(|| {
            format!(
                "unterminated path literal in .route({body}) in {}",
                path.display()
            )
        })?;
        let route = &after_first[..end_quote];
        let rest = &after_first[end_quote + 1..];
        for (name, method) in METHODS {
            if calls(rest, name) {
                routes.push(RouteSpec {
                    path: route.to_owned(),
                    method: method.to_owned(),
                });
            }
        }
    }
    Ok(routes)
}

/// Whether a `.route(` call of `code` is a route: its first argument is a
/// string literal, or it calls a route method. A method of another type
/// named `route` (`self.inner.route()`, `routes.route(action, cx)`) is not.
fn declares_a_route(code: &Code) -> Result<bool, String> {
    Ok(code.route_calls(Path::new(""))?.iter().any(|(_, bare)| {
        bare.trim_start().starts_with('"') || METHODS.iter().any(|(name, _)| calls(bare, name))
    }))
}

/// Whether `text` calls `name`: `name(` that is not the end of a longer
/// name (`budget(` and `target(` call no `get`).
fn calls(text: &str, name: &str) -> bool {
    let call = format!("{name}(");
    text.match_indices(&call).any(|(at, _)| {
        !matches!(
            text[..at].chars().next_back(),
            Some(c) if c.is_alphanumeric() || c == '_'
        )
    })
}

/// A file's code: its text with every comment, and every item
/// `#[cfg(test)]` stands on, made spaces (lines kept), and the same with
/// each string's and char's contents made spaces too (`bare`), so a search
/// of `bare` finds only code and its brackets.
struct Code {
    text: String,
    bare: String,
    /// The modules it declares under `#[cfg(test)]` in files of their own
    /// (`mod tests;`).
    test_modules: BTreeSet<String>,
    /// It starts with `#![cfg(test)]`.
    whole_file_is_a_test: bool,
}

impl Code {
    fn of(source: &str) -> Self {
        let mut text = source.as_bytes().to_vec();
        let mut bare = text.clone();
        blank_comments_and_literals(source.as_bytes(), &mut text, &mut bare);
        let mut code = Self {
            text: String::new(),
            bare: String::new(),
            test_modules: BTreeSet::new(),
            whole_file_is_a_test: false,
        };
        blank_test_items(&mut text, &mut bare, &mut code);
        // Only ASCII bytes were written, over whole characters.
        code.text = String::from_utf8_lossy(&text).into_owned();
        code.bare = String::from_utf8_lossy(&bare).into_owned();
        code
    }

    /// Each `.route(` call's arguments, as written and bare.
    fn route_calls(&self, path: &Path) -> Result<Vec<(&str, &str)>, String> {
        const CALL: &str = ".route(";
        let mut found = Vec::new();
        for (at, _) in self.bare.match_indices(CALL) {
            let start = at + CALL.len();
            let end = closing(self.bare.as_bytes(), start, b'(', b')')
                .ok_or_else(|| format!("unterminated .route(...) call in {}", path.display()))?;
            found.push((&self.text[start..end], &self.bare[start..end]));
        }
        Ok(found)
    }
}

/// The index of the `close` that ends a group whose `open` is just before
/// `start`, nested groups skipped.
fn closing(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 1usize;
    for (at, &byte) in bytes.iter().enumerate().skip(start) {
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// Makes `range` of `bytes` spaces, its line ends kept.
fn blank(bytes: &mut [u8], range: std::ops::Range<usize>) {
    for byte in &mut bytes[range] {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

fn is_ident(byte: Option<&u8>) -> bool {
    byte.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || !b.is_ascii())
}

/// Makes every comment of `source` spaces in `text` and `bare`, and every
/// string's and char's contents spaces in `bare`.
fn blank_comments_and_literals(source: &[u8], text: &mut [u8], bare: &mut [u8]) {
    let mut at = 0;
    while at < source.len() {
        at = match source[at] {
            b'/' if source.get(at + 1) == Some(&b'/') => {
                let end = source[at..]
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(source.len(), |n| at + n);
                blank(text, at..end);
                blank(bare, at..end);
                end
            }
            b'/' if source.get(at + 1) == Some(&b'*') => {
                let end = block_comment_end(source, at);
                blank(text, at..end);
                blank(bare, at..end);
                end
            }
            b'"' => {
                let end = string_end(source, at + 1);
                blank(bare, at + 1..end.saturating_sub(1).max(at + 1));
                end
            }
            b'r' if raw_string_can_start(source, at) => match raw_string(source, at) {
                Some((contents, end)) => {
                    blank(bare, contents);
                    end
                }
                None => at + 1,
            },
            b'\'' => match char_literal_end(source, at) {
                Some(end) => {
                    blank(bare, at + 1..end - 1);
                    end
                }
                None => at + 1,
            },
            _ => at + 1,
        };
    }
}

/// Where the block comment that starts at `at` ends, nested ones included.
fn block_comment_end(source: &[u8], at: usize) -> usize {
    let mut depth = 0usize;
    let mut i = at;
    while i < source.len() {
        match (source[i], source.get(i + 1)) {
            (b'/', Some(b'*')) => {
                depth += 1;
                i += 2;
            }
            (b'*', Some(b'/')) => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return i;
                }
            }
            _ => i += 1,
        }
    }
    source.len()
}

/// Where the string whose contents start at `start` ends: just after its
/// closing quote.
fn string_end(source: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < source.len() {
        match source[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    source.len()
}

/// Whether the `r` at `at` is not inside a name (`br` aside).
fn raw_string_can_start(source: &[u8], at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|i| source.get(i));
    let byte_raw =
        before == Some(&b'b') && !is_ident(at.checked_sub(2).and_then(|i| source.get(i)));
    !is_ident(before) || byte_raw
}

/// The raw string that starts with the `r` at `at`, if one does: its
/// contents and where it ends.
fn raw_string(source: &[u8], at: usize) -> Option<(std::ops::Range<usize>, usize)> {
    let hashes = source[at + 1..].iter().take_while(|b| **b == b'#').count();
    let open = at + 1 + hashes;
    if source.get(open) != Some(&b'"') {
        return None;
    }
    let mut closer = vec![b'"'];
    closer.extend(std::iter::repeat_n(b'#', hashes));
    let close = source[open + 1..]
        .windows(closer.len())
        .position(|window| window == closer.as_slice())
        .map_or(source.len(), |n| open + 1 + n);
    Some((open + 1..close, (close + closer.len()).min(source.len())))
}

/// Where the char literal that starts with the `'` at `at` ends, just after
/// its closing `'`; `None` for a lifetime.
fn char_literal_end(source: &[u8], at: usize) -> Option<usize> {
    if source.get(at + 1) == Some(&b'\\') {
        let close = source[at + 3..].iter().position(|b| *b == b'\'')?;
        return Some(at + 3 + close + 1);
    }
    let first = *source.get(at + 1)?;
    let width = match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    };
    (source.get(at + 1 + width) == Some(&b'\'')).then_some(at + 2 + width)
}

/// Makes each item `#[cfg(test)]` stands on spaces in `text` and `bare`
/// (`bare` has no comment or literal left to mislead the search), noting in
/// `code` each module it declares in a file of its own, and whether the
/// whole file is a test (`#![cfg(test)]`).
fn blank_test_items(text: &mut [u8], bare: &mut [u8], code: &mut Code) {
    let mut from = 0;
    while let Some(found) = find(bare, b"#", from) {
        let Some((inner, after)) = attribute(bare, found) else {
            from = found + 1;
            continue;
        };
        let is_cfg_test = squeezed(&bare[found..after]) == b"#[cfg(test)]";
        if inner && squeezed(&bare[found..after]) == b"#![cfg(test)]" {
            code.whole_file_is_a_test = true;
            return;
        }
        if !is_cfg_test {
            from = after;
            continue;
        }
        let start = skip_attributes(bare, after);
        let end = item_end(bare, start);
        if let Some(name) = module_file(&bare[start..end]) {
            code.test_modules.insert(name);
        }
        blank(text, found..end);
        blank(bare, found..end);
        from = end;
    }
}

fn find(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|n| from + n)
}

/// The attribute that starts at the `#` at `at`, if one does: whether it
/// is an inner one (`#!`), and where it ends.
fn attribute(bare: &[u8], at: usize) -> Option<(bool, usize)> {
    let mut i = at + 1;
    let inner = bare.get(i) == Some(&b'!');
    if inner {
        i += 1;
    }
    while bare.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    if bare.get(i) != Some(&b'[') {
        return None;
    }
    closing(bare, i + 1, b'[', b']').map(|close| (inner, close + 1))
}

/// `bytes` without their whitespace.
fn squeezed(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect()
}

/// Past the whitespace and outer attributes from `at`.
fn skip_attributes(bare: &[u8], mut at: usize) -> usize {
    loop {
        while bare.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        match attribute(bare, at) {
            Some((false, after)) if bare.get(at) == Some(&b'#') => at = after,
            _ => return at,
        }
    }
}

/// The words an item starts with (after its visibility): a module, a
/// function, a `use`, a type, an impl and so on. Its braces are its own.
const ITEM_KEYWORDS: [&str; 15] = [
    "async",
    "const",
    "enum",
    "extern",
    "fn",
    "impl",
    "macro_rules",
    "mod",
    "static",
    "struct",
    "trait",
    "type",
    "union",
    "unsafe",
    "use",
];

/// Where what `#[cfg(test)]` stands on, from `start`, ends. An item ends
/// after its first `;` outside brackets, or after the `}` that closes its
/// first `{`. Anything else (a field, an argument, a statement, an arm)
/// ends after a block it starts with, after its first `,` or `;` outside
/// brackets, or before a closer it did not open: when unsure it takes
/// less, so no code after it is lost.
fn item_end(bare: &[u8], start: usize) -> usize {
    let head = String::from_utf8_lossy(&bare[start..bare.len().min(start + 200)]);
    let word: String = without_visibility(&head)
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if ITEM_KEYWORDS.contains(&word.as_str()) {
        whole_item_end(bare, start)
    } else {
        part_end(bare, start)
    }
}

fn whole_item_end(bare: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    for (at, &byte) in bare.iter().enumerate().skip(start) {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return at + 1,
            b'{' if depth == 0 => {
                return closing(bare, at + 1, b'{', b'}').map_or(bare.len(), |close| close + 1);
            }
            _ => {}
        }
    }
    bare.len()
}

fn part_end(bare: &[u8], start: usize) -> usize {
    if bare.get(start) == Some(&b'{') {
        return closing(bare, start + 1, b'{', b'}').map_or(bare.len(), |close| close + 1);
    }
    let mut depth = 0usize;
    for (at, &byte) in bare.iter().enumerate().skip(start) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return at,
            b')' | b']' | b'}' => depth -= 1,
            b',' | b';' if depth == 0 => return at + 1,
            _ => {}
        }
    }
    bare.len()
}

/// `text` from its first word on, past a visibility (`pub`, `pub(…)`).
fn without_visibility(text: &str) -> &str {
    let rest = text.trim_start();
    let Some(after) = rest.strip_prefix("pub") else {
        return rest;
    };
    if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        // A name that starts with `pub`.
        return rest;
    }
    let after = after.trim_start();
    if after.starts_with('(') {
        return after
            .find(')')
            .map_or(after, |close| after[close + 1..].trim_start());
    }
    after
}

/// The module's name when `item` is `mod <name>;` (after a visibility, if
/// it has one): a module in a file of its own.
fn module_file(item: &[u8]) -> Option<String> {
    let item = String::from_utf8_lossy(item);
    let name = without_visibility(&item)
        .strip_prefix("mod")?
        .trim_end()
        .strip_suffix(';')?
        .trim();
    let is_name = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    is_name.then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> Vec<(PathBuf, String)> {
        list.iter()
            .map(|(path, text)| (PathBuf::from(path), (*text).to_owned()))
            .collect()
    }

    fn read(list: &[(&str, &str)], route_dirs: &[&str]) -> Result<Vec<(String, String)>, String> {
        routes_of(&files(list), route_dirs)
            .map(|routes| routes.into_iter().map(|r| (r.path, r.method)).collect())
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(path, method)| ((*path).to_owned(), (*method).to_owned()))
            .collect()
    }

    const API: &str = "crates/server/src/api";

    /// `budget(` and `target(` end in `get(`: a method is a call of its own
    /// name only, wherever it falls in the route's call.
    #[test]
    fn a_route_method_is_read_only_as_a_whole_word() {
        let source = r#"
            Router::new()
                .route("/v1/budget", post(budget(limits)))
                .route("/v1/target", put(retarget(runs)).delete(drop_target))
                .route("/v1/runs", post(target(runs)).get(list_runs))
                .route("/v1/plain", axum::routing::get(read))
        "#;
        assert_eq!(
            read(&[("crates/server/src/api/runs.rs", source)], &[API]),
            Ok(pairs(&[
                ("/v1/budget", "POST"),
                ("/v1/plain", "GET"),
                ("/v1/runs", "GET"),
                ("/v1/runs", "POST"),
                ("/v1/target", "DELETE"),
                ("/v1/target", "PUT"),
            ]))
        );
    }

    #[test]
    fn a_route_in_a_comment_is_no_route() {
        let source = r#"
            //! `.route("/v1/module", get(doc))` in the module's doc.
            /// Serves `.route("/v1/item", get(doc))`.
            pub fn routes() -> Router {
                // .route("/v1/line", get(old))
                /* .route("/v1/block", get(old)) /* nested */ .route("/v1/after", get(old)) */
                Router::new().route("/v1/real", get(real)) // .route("/v1/tail", get(x))
            }
        "#;
        assert_eq!(
            read(&[("crates/server/src/api/a.rs", source)], &[API]),
            Ok(pairs(&[("/v1/real", "GET")]))
        );
    }

    #[test]
    fn a_comment_or_a_route_inside_a_literal_is_not_read_as_one() {
        // `//` in a string starts no comment, a `.route(` inside a string
        // or a raw string is text, and a quote or a bracket in a char
        // literal opens nothing.
        let source = concat!(
            "pub fn routes() -> Router {\n",
            "    let url = \"http://example.invalid/x\"; let quote = '\"'; let open = '(';\n",
            "    let said = \".route(\\\"/v1/said\\\", get(x))\";\n",
            "    let raw = r#\"a \".route(\" in a raw string\"#;\n",
            "    let life: &'static str = \"\";\n",
            "    Router::new().route(\"/v1/real\", post(real))\n",
            "}\n",
        );
        assert_eq!(
            read(&[("crates/server/src/api/a.rs", source)], &[API]),
            Ok(pairs(&[("/v1/real", "POST")]))
        );
    }

    #[test]
    fn a_route_in_a_test_module_is_no_route() {
        let source = r#"
            pub fn routes() -> Router {
                Router::new().route("/v1/real", get(real))
            }

            #[cfg(test)]
            mod tests;

            #[cfg(test)]
            #[allow(clippy::unwrap_used)]
            mod inline {
                fn router() -> Router {
                    Router::new().route("/v1/inline", get(|| async { "{" }))
                }
            }

            #[cfg(test)]
            fn helper() -> Router {
                Router::new().route("/v1/helper", get(x))
            }
        "#;
        let in_tests = r#"Router::new().route("/v1/file", get(x))"#;
        let whole = "#![cfg(test)]\nfn f() { Router::new().route(\"/v1/whole\", get(x)); }";
        assert_eq!(
            read(
                &[
                    ("crates/server/src/api/mod.rs", source),
                    ("crates/server/src/api/tests.rs", in_tests),
                    ("crates/server/src/api/whole.rs", whole),
                ],
                &[API]
            ),
            Ok(pairs(&[("/v1/real", "GET")]))
        );
    }

    /// `#[cfg(test)]` on a field, an argument or a statement takes only
    /// that: what follows it is still read.
    #[test]
    fn a_test_only_field_argument_or_statement_hides_nothing_after_it() {
        let field = r#"
            pub struct State {
                #[cfg(test)]
                fail: Arc<AtomicBool>,
            }
            pub fn field() -> Router { Router::new().route("/v1/field", get(x)) }
        "#;
        let made = r#"
            pub fn made() -> State {
                State {
                    #[cfg(test)]
                    fail: Arc::default(),
                }
            }
            pub fn made_routes() -> Router { Router::new().route("/v1/made", get(x)) }
        "#;
        let argument = r#"
            pub fn argument(state: S, #[cfg(test)] probe: P) -> Router {
                Router::new().route("/v1/argument", get(x))
            }
        "#;
        let statement = r#"
            pub fn statement() -> Router {
                #[cfg(test)]
                { probe(); }
                #[cfg(test)]
                let _probe = probe();
                Router::new().route("/v1/statement", get(x))
            }
        "#;
        assert_eq!(
            read(
                &[
                    ("crates/server/src/api/field.rs", field),
                    ("crates/server/src/api/made.rs", made),
                    ("crates/server/src/api/argument.rs", argument),
                    ("crates/server/src/api/statement.rs", statement),
                ],
                &[API]
            ),
            Ok(pairs(&[
                ("/v1/argument", "GET"),
                ("/v1/field", "GET"),
                ("/v1/made", "GET"),
                ("/v1/statement", "GET"),
            ]))
        );
    }

    #[test]
    fn the_routes_are_read_from_every_route_folder() {
        let one = r#"Router::new().route("/v1/one", get(one))"#;
        let two = r#"Router::new().route("/v1/two", delete(two))"#;
        assert_eq!(
            read(
                &[
                    ("crates/server/src/api/one.rs", one),
                    ("crates/feature/src/api/two.rs", two),
                ],
                &[API, "crates/feature/src/api"]
            ),
            Ok(pairs(&[("/v1/one", "GET"), ("/v1/two", "DELETE")]))
        );
    }

    #[test]
    fn a_folder_inside_a_route_folder_is_refused() {
        let one = r#"Router::new().route("/v1/one", get(one))"#;
        let error = read(
            &[
                ("crates/server/src/api/one.rs", one),
                ("crates/server/src/api/more/two.rs", "pub fn two() {}"),
            ],
            &[API],
        )
        .err()
        .unwrap_or_default();
        assert!(
            error.contains("crates/server/src/api/more is a folder inside the route folder"),
            "{error}"
        );
        // A test module's folder is not read and not refused.
        let declared = "#[cfg(test)]\nmod tests;\npub fn routes() -> Router { Router::new().route(\"/v1/one\", get(one)) }";
        assert_eq!(
            read(
                &[
                    ("crates/server/src/api/mod.rs", declared),
                    ("crates/server/src/api/tests/flows.rs", one),
                ],
                &[API]
            ),
            Ok(pairs(&[("/v1/one", "GET")]))
        );
    }

    #[test]
    fn a_route_outside_the_route_folders_is_refused() {
        let one = r#"Router::new().route("/v1/one", get(one))"#;
        let moved =
            r#"pub fn routes() -> Router { Router::new().route("/v1/moved", post(moved)) }"#;
        let error = read(
            &[
                ("crates/server/src/api/one.rs", one),
                ("crates/feature/src/api.rs", moved),
            ],
            &[API],
        )
        .err()
        .unwrap_or_default();
        assert!(
            error.contains("crates/feature/src/api.rs declares a route outside the route folders"),
            "{error}"
        );
        // A path that is not a string literal is a route too.
        let by_name = "Router::new().route(MOVED, get(moved))";
        let error = read(
            &[
                ("crates/server/src/api/one.rs", one),
                ("crates/feature/src/lib.rs", by_name),
            ],
            &[API],
        )
        .err()
        .unwrap_or_default();
        assert!(
            error.contains("crates/feature/src/lib.rs declares a route"),
            "{error}"
        );
    }

    #[test]
    fn a_method_named_route_or_a_test_s_route_outside_is_no_route() {
        let one = r#"Router::new().route("/v1/one", get(one))"#;
        let others = r#"
            fn pick(&self) { self.inner.route(); services.feature_routes.route(action, cx); }
            // .route("/v1/commented", get(x))
            #[cfg(test)]
            mod tests {
                fn server() -> Router { Router::new().route("/ok", get(ok)) }
            }
        "#;
        assert_eq!(
            read(
                &[
                    ("crates/server/src/api/one.rs", one),
                    ("crates/feature/src/relay.rs", others),
                ],
                &[API]
            ),
            Ok(pairs(&[("/v1/one", "GET")]))
        );
    }

    #[test]
    fn no_route_at_all_is_refused() {
        let error = read(&[("crates/server/src/api/a.rs", "pub fn f() {}")], &[API])
            .err()
            .unwrap_or_default();
        assert!(error.contains("no routes parsed"), "{error}");
    }
}
