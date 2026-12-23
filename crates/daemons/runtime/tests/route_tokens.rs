//! Every route the daemon serves needs its token, on the loopback port and
//! on the HTTPS listener's router.
//!
//! axum gives no list of a router's routes, so the list is read from the
//! source of `routes()` in `src/api/mod.rs` and of the `routes()` of each
//! route file it merges (`.merge(<file>::routes(..))`), where every route is
//! declared. It cannot go stale: a route added there is in it the moment it
//! is written, and the checks below fail when one is declared anywhere it
//! would escape the token: after the token's layer in `routes()` (a merge
//! too), in a route file's `routes()` beside a layer, a nest, a merge or a
//! fallback of its own, in a `routes()` that is never merged, or anywhere
//! else in the crate's code or in that of a feature's crate holding a route
//! file (a `.route(`, `.merge(`, `.nest(`, a fallback or another `Router::`
//! call). A merge of a file with no `pub fn routes(`
//! fails too. The router itself confirms the list: with the token, a
//! method no route takes is answered 405 with an `Allow` header naming
//! exactly the methods read for that path, which no handler runs to give.
//! Without the token, that method at each path is answered 401 first, so a
//! route the token does not cover (it would answer 405) fails the requests
//! too, before a request of its own method could run its handler.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
use helmsmith_runtime::api::{https_router, router, AppState};
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::{ManagerConfig, PluginManager};
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::secrets::SecretsService;
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use http_body_util::BodyExt;
use serde_json::Value;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt;

const TOKEN: &str = "test-token-123";
/// The most one request is given: an upper bound for a busy machine.
const WAIT: Duration = Duration::from_secs(10);
/// The calls that add a route or a service to a router. In the crate's code
/// they appear only in `routes()`, before its layers, and as routes in the
/// `routes()` of the route files it merges.
const ROUTING_CALLS: [&str; 7] = [
    "route",
    "route_service",
    "nest",
    "nest_service",
    "merge",
    "fallback",
    "fallback_service",
];

// ---------------------------------------------------------------- source

/// `source` with every comment blanked and the inside of every string and
/// character literal replaced by `_`, each byte where it was: what is left
/// can be read for brackets and calls with no comment or literal fooling
/// it, and a literal is read back from `source` at the same place.
fn masked(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let blank = |out: &mut [u8], from: usize, to: usize, with: u8| {
        for byte in &mut out[from..to] {
            if *byte != b'\n' {
                *byte = with;
            }
        }
    };
    let ident = |i: usize| i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
    let mut i = 0;
    while i < bytes.len() {
        let rest = &source[i..];
        if rest.starts_with("//") {
            let end = rest.find('\n').map_or(bytes.len(), |n| i + n);
            blank(&mut out, i, end, b' ');
            i = end;
        } else if rest.starts_with("/*") {
            // Rust's block comments nest.
            let (mut depth, mut j) = (0usize, i);
            loop {
                if source[j..].starts_with("/*") {
                    depth += 1;
                    j += 2;
                } else if source[j..].starts_with("*/") {
                    depth -= 1;
                    j += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    j += 1;
                }
            }
            blank(&mut out, i, j, b' ');
            i = j;
        } else if bytes[i] == b'r'
            && (!ident(i) || (bytes[i - 1] == b'b' && !ident(i - 1)))
            && rest[1..].trim_start_matches('#').starts_with('"')
        {
            let hashes = rest[1..].len() - rest[1..].trim_start_matches('#').len();
            let open = i + 1 + hashes + 1;
            let close = format!("\"{}", "#".repeat(hashes));
            let end = open + source[open..].find(&close).expect("a raw string ends");
            blank(&mut out, open, end, b'_');
            i = end + close.len();
        } else if bytes[i] == b'"' {
            let mut j = i + 1;
            while bytes[j] != b'"' {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            blank(&mut out, i + 1, j, b'_');
            i = j + 1;
        } else if bytes[i] == b'\'' {
            // A character literal, or a lifetime (left as it is).
            let mut chars = rest[1..].char_indices();
            let literal_end = match chars.next() {
                Some((_, '\\')) => rest[2..].find('\'').map(|n| i + 2 + n),
                Some((_, c)) => {
                    let after = 1 + c.len_utf8();
                    rest[after..].starts_with('\'').then_some(i + after)
                }
                None => None,
            };
            match literal_end {
                Some(end) => {
                    blank(&mut out, i + 1, end, b'_');
                    i = end + 1;
                }
                None => i += 1,
            }
        } else {
            i += 1;
        }
    }
    String::from_utf8(out).expect("only ASCII replaced whole literals and comments")
}

/// Where the bracket opened at `open` closes in masked `code`.
fn closing(code: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (i, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    panic!("the bracket at {open} never closes");
}

/// One call in a method chain: `.name(args)`, `args` the range between the
/// brackets.
struct Call {
    name: String,
    at: usize,
    args: (usize, usize),
}

/// The calls of the chain that is `code[from..to]`, at its own level (a
/// call inside another's arguments is not one of them).
fn chain_calls(code: &str, from: usize, to: usize) -> Vec<Call> {
    let bytes = code.as_bytes();
    let mut calls = Vec::new();
    let mut i = from;
    while i < to {
        match bytes[i] {
            b'(' | b'[' | b'{' => i = closing(code, i) + 1,
            b'.' => {
                let name_at = i + 1 + (code[i + 1..].len() - code[i + 1..].trim_start().len());
                let name_len = code[name_at..]
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(0);
                let after = name_at + name_len;
                let open = after + (code[after..].len() - code[after..].trim_start().len());
                if name_len > 0 && bytes[open] == b'(' {
                    let close = closing(code, open);
                    calls.push(Call {
                        name: code[name_at..after].to_owned(),
                        at: i,
                        args: (open + 1, close),
                    });
                    i = close + 1;
                } else {
                    i = after.max(i + 1);
                }
            }
            _ => i += 1,
        }
    }
    calls
}

/// `code[from..to]` split at its commas of its own level.
fn arguments(code: &str, from: usize, to: usize) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let (mut parts, mut start, mut i) = (Vec::new(), from, from);
    while i < to {
        match bytes[i] {
            b'(' | b'[' | b'{' => i = closing(code, i) + 1,
            b',' => {
                parts.push((start, i));
                start = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if !code[start..to].trim().is_empty() {
        parts.push((start, to));
    }
    parts
}

/// The range of the body of `fn <name>(` in masked `code`, the code of
/// `file`, between its braces; there must be exactly one.
fn fn_body(code: &str, name: &str, file: &str) -> (usize, usize) {
    let head = format!("fn {name}(");
    let found: Vec<usize> = code.match_indices(&head).map(|(i, _)| i).collect();
    assert_eq!(found.len(), 1, "one `{head}` in {file}");
    let params = found[0] + head.len() - 1;
    let open = closing(code, params) + code[closing(code, params)..].find('{').unwrap();
    (open + 1, closing(code, open))
}

/// Where `.name(` is called in masked `code[from..to]`, at any depth.
fn calls_of(code: &str, from: usize, to: usize, name: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    (from..to)
        .filter(|&i| bytes[i] == b'.')
        .filter(|&i| {
            let rest = code[i + 1..to].trim_start();
            rest.strip_prefix(name)
                .is_some_and(|after| after.trim_start().starts_with('('))
        })
        .collect()
}

/// The line of byte `at` in `code`, from 1.
fn line_of(code: &str, at: usize) -> usize {
    code[..at].matches('\n').count() + 1
}

/// What `routes()` in `src/api/mod.rs` declares, with the route files it
/// merges.
struct Declared {
    /// Every `.route(` of its chain and of each merged file's `routes()`, as
    /// (methods, path), in order: those after the token's layer too, so the
    /// requests below find them answered without the token.
    routes: Vec<(BTreeSet<Method>, String)>,
    /// Each call the token's layer does not cover (one of the chain after
    /// its first layer that is not a layer), and each call of a merged
    /// file's `routes()` that is not a route, by its line.
    misplaced: Vec<String>,
    /// The route files `routes()` merges.
    merged: BTreeSet<PathBuf>,
}

/// The methods and the path of the route `call` declares in `file`.
/// Panics, naming the line, at a shape this reading does not know.
fn route_of(source: &str, code: &str, call: &Call, file: &str) -> (BTreeSet<Method>, String) {
    let line = line_of(code, call.at);
    let args = arguments(code, call.args.0, call.args.1);
    assert_eq!(
        args.len(),
        2,
        "{file}:{line}: a route has a path and its methods"
    );
    let path = source[args[0].0..args[0].1].trim();
    assert!(
        path.starts_with('"') && path.ends_with('"') && path.len() >= 2,
        "{file}:{line}: a route's path is a string literal here, so it can be read"
    );
    let path = path[1..path.len() - 1].to_owned();
    let mut methods = BTreeSet::new();
    let (m_from, m_to) = args[1];
    let expression = code[m_from..m_to].trim_start();
    let first = expression
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(expression.len());
    let mut names = vec![expression[..first].to_owned()];
    names.extend(chain_calls(code, m_from, m_to).into_iter().map(|c| c.name));
    for name in names {
        let method = match name.as_str() {
            "get" => Method::GET,
            "post" => Method::POST,
            "put" => Method::PUT,
            "patch" => Method::PATCH,
            "delete" => Method::DELETE,
            // A route's own layer, inside the token's.
            "layer" => continue,
            other => panic!(
                "{file}:{line}: `{other}` in a route's methods: teach this test what it serves"
            ),
        };
        methods.insert(method);
    }
    assert!(!methods.is_empty(), "{file}:{line}: a route with no method");
    (methods, path)
}

/// The calls a merged file's `routes()` may not hold anywhere: what would
/// add a route, a layer or a fallback the reading above does not see. A
/// `.layer(` inside a route's own methods is that route's, and allowed.
const NOT_IN_A_ROUTE_FILE: [&str; 8] = [
    "route_service",
    "route_layer",
    "nest",
    "nest_service",
    "merge",
    "fallback",
    "fallback_service",
    "layer",
];

/// The route files `routes()` merges that a feature's crate holds: the
/// module each is merged as, and the file's path from the repository's
/// root. Any other is `src/api/<module>.rs` in this crate.
const FEATURE_ROUTE_FILES: [(&str, &str); 21] = [
    (
        "actions",
        "crates/features/plugins/service/src/routes/actions.rs",
    ),
    (
        "agent_files",
        "crates/features/agents/service/src/routes/agent_files.rs",
    ),
    (
        "agents",
        "crates/features/agents/service/src/routes/agents.rs",
    ),
    (
        "artifacts",
        "crates/features/artifacts/service/src/routes.rs",
    ),
    (
        "feedback",
        "crates/features/feedback/service/src/routes/feedback.rs",
    ),
    ("flows", "crates/features/flows/service/src/routes/flows.rs"),
    (
        "flow_runs",
        "crates/features/flows/service/src/routes/runs.rs",
    ),
    (
        "intents",
        "crates/features/intents/service/src/routes/intents.rs",
    ),
    ("live", "crates/features/live/service/src/routes/live.rs"),
    (
        "monitors",
        "crates/features/monitors/service/src/routes/monitors.rs",
    ),
    (
        "operations",
        "crates/features/operations/service/src/routes/operations.rs",
    ),
    (
        "container_image",
        "crates/features/isolation/service/src/routes/container_image.rs",
    ),
    (
        "sandbox_records",
        "crates/features/isolation/service/src/routes/sandbox_records.rs",
    ),
    (
        "hosts",
        "crates/features/repositories/service/src/routes/hosts.rs",
    ),
    (
        "plugins",
        "crates/features/plugins/service/src/routes/plugins.rs",
    ),
    (
        "repos",
        "crates/features/repositories/service/src/routes/repos.rs",
    ),
    ("routines", "crates/features/routines/service/src/routes.rs"),
    (
        "terminals",
        "crates/features/agents/service/src/routes/terminals.rs",
    ),
    ("secrets", "crates/features/secrets/service/src/routes.rs"),
    ("sign_ins", "crates/features/sign-ins/service/src/routes.rs"),
    (
        "skill_packs",
        "crates/features/skill-packs/service/src/routes.rs",
    ),
];

/// The source folders, from the repository's root, of the features'
/// crates that left this one: their code is read as this crate's is, so a
/// route added there outside a merged route file still fails. Read from the
/// repository (every `crates/features/<feature>/service/src`), so a feature
/// that leaves later is searched without being listed.
fn feature_sources() -> Vec<String> {
    let root = helmsmith_test_support::repo_root();
    let mut folders: Vec<String> = std::fs::read_dir(root.join("crates/features"))
        .unwrap_or_else(|e| panic!("the features' folder cannot be read: {e}"))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("a feature's folder cannot be read: {e}"))
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .map(|feature| format!("crates/features/{feature}/service/src"))
        .filter(|folder| root.join(folder).is_dir())
        .collect();
    folders.sort();
    folders
}

#[test]
fn every_feature_service_is_searched() {
    let features = helmsmith_test_support::repo_root().join("crates/features");
    let mut services: Vec<String> = std::fs::read_dir(&features)
        .unwrap_or_else(|e| panic!("the features' folder cannot be read: {e}"))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("a feature's folder cannot be read: {e}"))
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|feature| features.join(feature).join("service/Cargo.toml").is_file())
        .map(|feature| format!("crates/features/{feature}/service/src"))
        .collect();
    services.sort();
    assert!(!services.is_empty(), "no feature service was found");
    assert_eq!(feature_sources(), services);
}

/// The route file `routes()` merges as `<module>::routes(..)`: its name as
/// shown, and its path.
fn route_file(module: &str) -> (String, PathBuf) {
    match FEATURE_ROUTE_FILES.iter().find(|(name, _)| *name == module) {
        Some((_, file)) => (
            (*file).to_owned(),
            helmsmith_test_support::repo_root().join(file),
        ),
        None => {
            let file = format!("src/api/{module}.rs");
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(&file);
            (file, path)
        }
    }
}

/// What the route file `.merge(<module>::routes(..))` names at `line` of
/// `routes()` declares, added to `declared`. Its `pub fn routes(` starts
/// from `Router::new()`, declares routes (each with its own layer at most)
/// and ends by giving them their state; anything else in it is misplaced.
fn merged(argument: &str, line: usize, declared: &mut Declared) {
    let argument = argument.trim();
    // Nothing may follow the call: a router a merge adds to it would not be
    // read here.
    if let Some(at) = argument.find("::routes(") {
        let open = at + "::routes".len();
        if closing(argument, open) + 1 != argument.len() {
            declared.misplaced.push(format!(
                "src/api/mod.rs:{line}: a merge's argument is `<route file>::routes(..)` and \
                 nothing more"
            ));
        }
    }
    let module = argument
        .split_once("::routes(")
        .map(|(module, _)| module.trim())
        .filter(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or_else(|| {
            panic!("src/api/mod.rs:{line}: a merge of `{argument}`: teach this test what it serves")
        });
    let (file, path) = route_file(module);
    let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
    let (code, _) = without_test_modules(&masked(&source));
    declared.merged.insert(path);
    let heads = code.matches("pub fn routes(").count();
    if heads != 1 || code.matches("fn routes(").count() != 1 {
        declared.misplaced.push(format!(
            "src/api/mod.rs:{line}: merges {file}, which has {heads} `pub fn routes(` (it needs one)"
        ));
        return;
    }
    let (from, to) = fn_body(&code, "routes", &file);
    if !code[from..to].trim_start().starts_with("Router::new()") {
        declared
            .misplaced
            .push(format!("{file}: routes() starts from Router::new()"));
    }
    let routers = code[from..to].matches("Router::").count();
    if routers != 1 {
        declared.misplaced.push(format!(
            "{file}: routes() names `Router::` {routers} times: only its one `Router::new()`"
        ));
    }
    let calls = chain_calls(&code, from, to);
    let mut own = Vec::new();
    for (n, call) in calls.iter().enumerate() {
        match call.name.as_str() {
            "route" => {
                declared.routes.push(route_of(&source, &code, call, &file));
                own.push(call.args);
            }
            "with_state" if n + 1 == calls.len() => {}
            other => declared.misplaced.push(format!(
                "{file}:{}: `.{other}(` in routes(): a route file's routes() only declares \
                 routes and gives them their state",
                line_of(&code, call.at)
            )),
        }
    }
    // Nothing was read past: a `.route(` inside another call, or a call that
    // adds a layer, a route or a fallback anywhere but a route's own methods.
    if calls_of(&code, from, to, "route").len() != own.len() {
        declared.misplaced.push(format!(
            "{file}: a `.route(` in routes() that is not one of its chain's own"
        ));
    }
    let chain: BTreeSet<usize> = calls.iter().map(|call| call.at).collect();
    for name in NOT_IN_A_ROUTE_FILE {
        for at in calls_of(&code, from, to, name) {
            let in_a_route = name == "layer" && own.iter().any(|&(a, b)| a < at && at < b);
            if !in_a_route && !chain.contains(&at) {
                declared.misplaced.push(format!(
                    "{file}:{}: `.{name}(` in routes() outside a route's own methods",
                    line_of(&code, at)
                ));
            }
        }
    }
}

/// The routes `routes()` in `src/api/mod.rs` declares, its own and those of
/// each route file it merges. Panics, naming the line, at a shape this
/// reading does not know (so it is taught, never skipped).
fn declared() -> Declared {
    let file = "src/api/mod.rs";
    let source = include_str!("../src/api/mod.rs");
    let code = masked(source);
    let (from, to) = fn_body(&code, "routes", file);
    assert!(
        code[from..to].trim_start().starts_with("Router::new()"),
        "routes() starts from Router::new()"
    );
    let calls = chain_calls(&code, from, to);
    let first_layer = calls
        .iter()
        .position(|call| call.name == "layer")
        .expect("routes() ends with its layers");
    assert!(
        calls[first_layer..]
            .iter()
            .any(|call| call.name == "layer"
                && code[call.args.0..call.args.1].contains("authenticate")),
        "routes() ends with the token's layer (`authenticate`)"
    );
    let mut declared = Declared {
        routes: Vec::new(),
        misplaced: Vec::new(),
        merged: BTreeSet::new(),
    };
    let mut own = 0;
    for (n, call) in calls.iter().enumerate() {
        let line = line_of(&code, call.at);
        if n >= first_layer && call.name != "layer" {
            declared.misplaced.push(format!(
                "{file}:{line}: `.{}(` after the token's layer in routes(): what it adds \
                 is served without the token",
                call.name
            ));
        }
        match call.name.as_str() {
            "route" => {
                declared.routes.push(route_of(source, &code, call, file));
                own += 1;
            }
            // Reported as misplaced after the token's layer, and its routes
            // read all the same, so the requests below find them answered.
            "merge" => merged(&code[call.args.0..call.args.1], line, &mut declared),
            // The routes above it, given the router's whole state.
            "with_state" | "fallback" | "layer" => {}
            // Reported as misplaced: the token does not cover it.
            _ if n >= first_layer => {}
            other => {
                panic!("{file}:{line}: `.{other}(` in routes(): teach this test what it serves")
            }
        }
    }
    // Nothing was read past: a `.route(` deeper in the chain (inside
    // another call) is one this reading did not see.
    assert_eq!(
        calls_of(&code, from, to, "route").len(),
        own,
        "every `.route(` in routes() is one of the chain's own"
    );
    declared
}

/// Every `.rs` file under `dir`, in a fixed order.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// How many source files the route check must read, at least: the runtime's
/// and the feature services' together held 173 when it was set.
const ROUTE_SCAN_FLOOR: usize = 100;

/// Every `.rs` file of each source folder of `roots`, with the name it is
/// shown by. Each folder must hold one, and together they must hold more
/// than `floor`: a folder that moved, or a listing that found too little,
/// fails here instead of leaving the check with nothing to read.
fn scanned(roots: &[(String, PathBuf)], floor: usize) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for (shown, root) in roots {
        let mut found = Vec::new();
        sources(root, &mut found);
        assert!(!found.is_empty(), "no source file was found under {shown}");
        for file in found {
            let name = file
                .strip_prefix(root)
                .unwrap_or_else(|e| panic!("{} is outside {shown}: {e}", file.display()))
                .display()
                .to_string();
            files.push((file, format!("{shown}/{name}")));
        }
    }
    assert!(
        files.len() > floor,
        "the route check read {} source files, not more than {floor}",
        files.len()
    );
    files
}

#[test]
#[should_panic(expected = "no source file was found under empty")]
fn a_source_folder_with_no_file_fails_the_route_check() {
    let tmp = TempDir::new().unwrap();
    scanned(&[("empty".to_owned(), tmp.path().to_path_buf())], 0);
}

#[test]
#[should_panic(expected = "the route check read 1 source files, not more than 100")]
fn fewer_files_than_the_floor_fail_the_route_check() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("one.rs"), "fn one() {}").unwrap();
    scanned(
        &[("one".to_owned(), tmp.path().to_path_buf())],
        ROUTE_SCAN_FLOOR,
    );
}

/// Masked `code` with every module under `#[cfg(test)]` or
/// `#[cfg(all(test, ...))]` blanked, and the names of those among them that
/// live in a file of their own (`mod name;`). Any other item under such an
/// attribute is kept: it is read too, which can only find more.
fn without_test_modules(code: &str) -> (String, Vec<String>) {
    let mut out = code.to_owned();
    let mut modules = Vec::new();
    for needle in ["#[cfg(test)]", "#[cfg(all(test"] {
        for (found, _) in code.match_indices(needle) {
            // Past this attribute and any others, to the item.
            let mut item = closing(code, found + 1) + 1;
            loop {
                item += code[item..].len() - code[item..].trim_start().len();
                if !code[item..].starts_with("#[") {
                    break;
                }
                item = closing(code, item + 1) + 1;
            }
            let head_end = code[item..]
                .find(['{', ';'])
                .map_or(code.len(), |n| item + n);
            let mut words = code[item..head_end].split_whitespace();
            if !words.any(|word| word == "mod") {
                continue;
            }
            let end = if code.as_bytes().get(head_end) == Some(&b';') {
                if let Some(name) = words.next() {
                    modules.push(name.to_owned());
                }
                head_end
            } else {
                closing(code, head_end)
            };
            out.replace_range(found..=end, &" ".repeat(end + 1 - found));
        }
    }
    (out, modules)
}

#[test]
fn routes_are_added_only_in_routes_before_the_token_s_layer() {
    let declared = declared();
    assert!(!declared.routes.is_empty());

    // Each source folder, by how its files are shown.
    let mut roots = vec![(
        "src".to_owned(),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
    )];
    for folder in feature_sources() {
        let root = helmsmith_test_support::repo_root().join(&folder);
        roots.push((folder, root));
    }
    let files = scanned(&roots, ROUTE_SCAN_FLOOR);
    let mut test_files = BTreeSet::new();
    let mut checked = Vec::new();
    for (file, shown) in &files {
        let source = std::fs::read_to_string(file).unwrap();
        let (mut code, modules) = without_test_modules(&masked(&source));
        // A test-only `mod name;` in a crate root or `x/mod.rs` lives beside
        // it, in `x.rs` under `x/`: in `name.rs` or `name/`.
        let root_file = matches!(
            file.file_name().and_then(|n| n.to_str()),
            Some("mod.rs" | "lib.rs" | "main.rs")
        ) || file.parent().is_some_and(|dir| dir.ends_with("src/bin"));
        let dir = if root_file {
            file.parent().unwrap().to_owned()
        } else {
            file.with_extension("")
        };
        for name in modules {
            test_files.insert(dir.join(format!("{name}.rs")));
            test_files.insert(dir.join(&name));
        }
        let routed = file.ends_with("src/api/mod.rs") || declared.merged.contains(file);
        if routed {
            let (from, to) = fn_body(&code, "routes", shown);
            code.replace_range(from..to, &" ".repeat(to - from));
        }
        checked.push((file.clone(), shown, code, routed));
    }
    let mut found = declared.misplaced;
    for (file, shown, code, routed) in &checked {
        if test_files
            .iter()
            .any(|test| file == test || file.starts_with(test))
        {
            continue;
        }
        if let Some(at) = code.find("fn routes(").filter(|_| !routed) {
            // Its routes would be served by nothing, or by a router that
            // never passes the token's layer.
            found.push(format!(
                "{shown}:{}: `fn routes(` that routes() in src/api/mod.rs does not merge",
                line_of(code, at)
            ));
        }
        for name in ROUTING_CALLS {
            for at in calls_of(code, 0, code.len(), name) {
                found.push(format!("{shown}:{}: `.{name}(`", line_of(code, at)));
            }
        }
        for (at, _) in code.match_indices("Router::") {
            found.push(format!("{shown}:{}: `Router::`", line_of(code, at)));
        }
    }
    assert!(
        found.is_empty(),
        "routes are added only in routes() in src/api/mod.rs, or in a route file's routes() \
         it merges, before the token's layer; anywhere else they can be served without it:\n{}",
        found.join("\n")
    );
}

// ---------------------------------------------------------------- requests

/// A daemon's state with nothing in it, its home in `tmp`.
async fn state(tmp: &TempDir) -> AppState {
    let store = Store::open_in_memory().await.unwrap();
    let bus = EventBus::new(64);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), repository_users(&store));
    let harness = FakeHarness::scripted(vec![]);
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: None,
        programs: None,
        agent_env: None,
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: Arc::new(harness),
        agents: service.clone(),
        paths: paths.clone(),
        kicker: None,
        tasks: tasks.clone(),
    });
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![],
        ManagerConfig::default(),
    )
    .await
    .unwrap();
    let secrets = SecretsService::new(
        &paths,
        &[],
        CommandFinder::new(Vec::new()),
        bus.clone(),
        None,
    );
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        plugins.clone(),
        paths,
        tasks.clone(),
    );
    AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        limits: None,
        programs: None,
        sign_ins: None,
        monitors: None,
        flows: None,
        flow_runs: None,
        terminals: None,
        live: None,
        skill_packs: None,
        artifacts: None,
        routines: None,
        tasks,
        token: Arc::from(TOKEN),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(AtomicUsize::new(0)),
        started_at: Instant::now(),
    }
}

/// `path` with each `{name}` (or `{*name}`) segment given a value.
fn concrete(path: &str) -> String {
    path.split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                "x"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// What `app` answers `method path`, with the token or without: the status,
/// the body as JSON (`Null` when it is none) and the `Allow` header.
async fn ask(
    app: &Router,
    method: &Method,
    path: &str,
    token: bool,
) -> (StatusCode, Value, String) {
    let mut request = Request::builder()
        .method(method.clone())
        .uri(path)
        .header(header::HOST, "127.0.0.1");
    if token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    }
    let request = request.body(Body::empty()).unwrap();
    let response = tokio::time::timeout(WAIT, app.clone().oneshot(request))
        .await
        .unwrap_or_else(|_| panic!("{method} {path} was not answered"))
        .unwrap();
    let status = response.status();
    let allow = response
        .headers()
        .get(header::ALLOW)
        .map(|v| v.to_str().unwrap().to_owned())
        .unwrap_or_default();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap_or(Value::Null)
    };
    (status, json, allow)
}

/// What the server on `port` answers `method path` with no token, over a
/// connection of its own: the status and the body as JSON.
async fn ask_over_tcp(port: u16, method: &Method, path: &str) -> (u16, Value) {
    let exchange = async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
             Content-Length: 0\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        answer
    };
    let answer = tokio::time::timeout(WAIT, exchange)
        .await
        .unwrap_or_else(|_| panic!("{method} {path} was not answered on the port"));
    let answer = String::from_utf8_lossy(&answer);
    let status: u16 = answer
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("{method} {path}: no status line in {answer:?}"));
    let body = answer.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

/// The method no route takes: a request with it reaches no handler, so it
/// can be sent anywhere. A path a route serves answers it 405, but only
/// after the token's layer has let it through.
const PROBE: Method = Method::TRACE;

/// Every path `routes()` declares, with each of its methods, then a path no
/// route serves and a method no route takes there (the token's layer wraps
/// the fallbacks too).
fn requests() -> Vec<(Method, String)> {
    let mut requests: Vec<(Method, String)> = declared()
        .routes
        .into_iter()
        .flat_map(|(methods, path)| {
            let path = concrete(&path);
            methods.into_iter().map(move |m| (m, path.clone()))
        })
        .collect();
    requests.push((Method::GET, "/v1/no-such-route".to_owned()));
    requests.push((Method::GET, "/".to_owned()));
    requests.push((Method::DELETE, "/v1/health".to_owned()));
    requests
}

/// The control for a route file of a feature's crate: the terminals' four routes, merged
/// from the agents' service, are among those checked, the socket's included.
#[test]
fn the_terminals_routes_are_among_those_checked() {
    let checked = requests();
    for (method, path) in [
        (Method::POST, "/v1/agents/x/terminals"),
        (Method::GET, "/v1/agents/x/terminals"),
        (Method::DELETE, "/v1/agents/x/terminals/x"),
        (Method::GET, "/v1/agents/x/terminals/x/stream"),
    ] {
        assert!(
            checked.contains(&(method.clone(), path.to_owned())),
            "{method} {path} is not checked"
        );
    }
}

/// Without the token, every request is refused with 401 and the daemon's
/// `unauthorized`. First [`PROBE`] at each path, which runs no handler:
/// a route the token does not cover answers it 405 instead, so the test
/// fails there before any request of a route's own method could run one.
#[tokio::test]
async fn every_route_needs_the_token_on_the_port_and_on_the_https_router() {
    let tmp = TempDir::new().unwrap();
    let state = state(&tmp).await;
    let requests = requests();
    assert!(requests.len() > 3, "the routes were read");
    let paths: BTreeSet<&String> = requests.iter().map(|(_, path)| path).collect();
    let probes: Vec<(Method, String)> = paths
        .into_iter()
        .map(|path| (PROBE, path.clone()))
        .collect();

    // The loopback port, as the daemon serves it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let plain = router(state.clone());
    tokio::spawn(async move { axum::serve(listener, plain).await.unwrap() });
    for (method, path) in probes.iter().chain(&requests) {
        if *method == Method::GET && path == "/v1/identify" {
            // The zero-secret identity challenge probe is intentionally
            // unauthenticated on loopback GET only; verify valid/invalid nonces.
            let (status, body) = ask_over_tcp(
                port,
                method,
                "/v1/identify?nonce=0123456789abcdef0123456789abcdef",
            )
            .await;
            assert_eq!(status, 200, "GET /v1/identify with valid nonce: {body}");
            assert_eq!(body["pid"], std::process::id());
            assert_eq!(body["hmac"].as_str().map(str::len), Some(64));
            let (bad_status, bad_body) =
                ask_over_tcp(port, method, "/v1/identify?nonce=not-hex").await;
            assert_eq!(
                bad_status, 400,
                "GET /v1/identify with bad nonce: {bad_body}"
            );
            continue;
        }
        let (status, body) = ask_over_tcp(port, method, path).await;
        assert_eq!(status, 401, "{method} {path} on the port: {body}");
        assert_eq!(body["error"], "unauthorized", "{method} {path} on the port");
    }

    // The router the HTTPS listener serves (even GET /v1/identify requires the token).
    let https = https_router(state.clone());
    for (method, path) in probes.iter().chain(&requests) {
        let (status, body, _) = ask(&https, method, path, false).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {path} over HTTPS: {body}"
        );
        assert_eq!(body["error"], "unauthorized", "{method} {path} over HTTPS");
    }
}

/// The list read from the source is the router's: with the token, a method
/// no route takes is refused with 405 at each declared path (an unknown
/// path is 404), and its `Allow` names exactly the methods read there (with
/// HEAD, which axum adds to a GET). No handler runs.
#[tokio::test]
async fn the_routes_read_from_the_source_are_the_router_s() {
    let tmp = TempDir::new().unwrap();
    let state = state(&tmp).await;
    let probe = PROBE;
    let routes = declared().routes;
    assert!(
        routes.iter().all(|(methods, _)| !methods.contains(&probe)),
        "the probe is no route's method, so it reaches no handler"
    );
    for app in [router(state.clone()), https_router(state.clone())] {
        for (methods, path) in &routes {
            let shown = concrete(path);
            let (status, body, allow) = ask(&app, &probe, &shown, true).await;
            assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{path}: {body}");
            let mut expected: BTreeSet<String> =
                methods.iter().map(|m| m.as_str().to_owned()).collect();
            if methods.contains(&Method::GET) {
                expected.insert("HEAD".to_owned());
            }
            let allowed: BTreeSet<String> = allow
                .split(',')
                .map(|m| m.trim().to_owned())
                .filter(|m| !m.is_empty())
                .collect();
            assert_eq!(allowed, expected, "{path}: the methods it is served with");
        }
        let (status, _, _) = ask(&app, &probe, "/v1/no-such-route", true).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "an unknown path is no route");
    }
}

#[test]
fn the_source_reading_skips_comments_and_literals() {
    let code = masked("a(\"(\" /* ( */ // (\n'(' 'a b\"x\\\"y\" r#\"\"(\"# )");
    assert_eq!(code.matches('(').count(), 1, "{code}");
    assert_eq!(code.matches(')').count(), 1, "{code}");
    // A lifetime is no literal.
    assert_eq!(masked("&'a str"), "&'a str");
}
