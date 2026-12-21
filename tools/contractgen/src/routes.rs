//! The daemon's routes, read from its route files: the `.rs` files
//! directly in the route folders, and the route places that are one file
//! (a feature's `routes.rs`). Every searched file is parsed as Rust
//! (with `syn`), so a `.route(` in a comment or a literal is never code, and
//! a file that does not parse is refused. What `#[cfg(test)]` stands on (an
//! item, an impl's or a trait's item, a statement, an expression, a field,
//! an argument, a match arm) is no code; `#![cfg(test)]` makes the whole
//! file a test only when it is among the file's own inner attributes.
//!
//! A folder inside a route folder, or a route declared in any other file
//! the search finds, is refused: its routes would be missing from the
//! wire's schema without anyone seeing. Outside the route folders a
//! `.route(...)` call is a route when its first argument is a string
//! literal, when it calls a route method, or when it has two arguments,
//! whatever it is called on; one that is another type's method is allowed
//! only by its exact file and enclosing item. In a route folder, a route whose path
//! is not a literal or whose methods cannot be read is refused. A `.route(`
//! inside a macro's body is read as one when its arguments are expressions,
//! and refused, by file and enclosing item, when they are not.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use syn::parse::{ParseStream, Parser as _};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, ImplItem, Item, Lit, Token, TraitItem};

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
/// `route_dirs`, and from those of them that are one `.rs` file (paths
/// from the repository's root): `files` is every `.rs`
/// file searched, each with its path from the root and its text. A test
/// module's file is not read. `allowed` lists the files and enclosing
/// items (`impl ShellDispatcher::fn dispatch_all`) of the two-argument
/// `.route(` calls outside the route folders that are another type's
/// method: each must still hold one.
pub(crate) fn routes_of(
    files: &[(PathBuf, String)],
    route_dirs: &[&str],
    allowed: &[(&str, &str)],
) -> Result<Vec<RouteSpec>, String> {
    let codes: Vec<(&Path, Code)> = files
        .iter()
        .map(|(path, text)| Code::of(path, text).map(|code| (path.as_path(), code)))
        .collect::<Result<_, _>>()?;
    let for_tests: BTreeMap<&Path, &BTreeSet<Vec<String>>> = codes
        .iter()
        .map(|(path, code)| (*path, &code.test_modules))
        .collect();
    let mut routes = Vec::new();
    let mut refused = BTreeSet::new();
    let mut allowed_and_found = BTreeSet::new();
    // A place no searched file is, or lies directly in, would read as no
    // routes at all.
    for place in route_dirs.iter().map(Path::new) {
        let found = files
            .iter()
            .any(|(path, _)| path == place || path.parent() == Some(place));
        if !found {
            refused.insert(format!(
                "the route place {} does not exist or holds no .rs file: list only places \
                 that hold the routes",
                place.display()
            ));
        }
    }
    for (path, code) in &codes {
        if code.whole_file_is_a_test || in_a_test_module(path, &for_tests) {
            continue;
        }
        let route_dir = route_dirs
            .iter()
            .find(|dir| path.starts_with(dir))
            .map(Path::new);
        match route_dir {
            // A route file, or a file directly in a route folder.
            Some(dir) if *path == dir || path.parent() == Some(dir) => {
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
            None => {
                for call in code.calls.iter().filter(|call| call.is_a_route()) {
                    let entry = allowed.iter().find(|(file, item)| {
                        Path::new(file) == *path && *item == call.place && call.is_another_method()
                    });
                    if let Some(entry) = entry {
                        allowed_and_found.insert(*entry);
                        continue;
                    }
                    refused.insert(format!(
                        "{}: {}: declares a route outside the route folders ({}), where it \
                         is not read: list its folder among them",
                        path.display(),
                        call.place,
                        route_dirs.join(", ")
                    ));
                }
            }
        }
    }
    for (file, item) in allowed {
        if !allowed_and_found.contains(&(*file, *item)) {
            refused.insert(format!(
                "{file}: {item} is allowed a two-argument .route(...) call that is another \
                 type's method, but holds none: update the allowed list"
            ));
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
/// file declares under `#[cfg(test)]` (`mod tests;`, or `mod tests;` in an
/// inline `mod inner { … }`, whose file is `inner/tests.rs`). The modules
/// of the folder `dir` are declared by `dir/mod.rs`, `dir/lib.rs`,
/// `dir/main.rs` or the file `dir.rs` beside the folder.
fn in_a_test_module(path: &Path, for_tests: &BTreeMap<&Path, &BTreeSet<Vec<String>>>) -> bool {
    let components: Vec<String> = path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    let Some(stem) = path.file_stem().map(|stem| stem.to_string_lossy()) else {
        return false;
    };
    let mut modules = components.clone();
    if let Some(last) = modules.last_mut() {
        *last = stem.into_owned();
    }
    let mut dir = PathBuf::new();
    for (at, component) in components.iter().enumerate() {
        let rest = &modules[at..];
        let mut declarers: Vec<PathBuf> = ["mod.rs", "lib.rs", "main.rs"]
            .iter()
            .map(|file| dir.join(file))
            .collect();
        if dir.file_name().is_some() {
            declarers.push(dir.with_extension("rs"));
        }
        let declared = declarers.iter().any(|declarer| {
            for_tests
                .get(declarer.as_path())
                .is_some_and(|tests| tests.iter().any(|test| rest.starts_with(test)))
        });
        if declared {
            return true;
        }
        dir.push(component);
    }
    false
}

/// The routes the `.route(` calls of the file at `path` declare: each
/// call's first argument is its path, and each route method its other
/// arguments call is one of its methods.
fn routes_in(path: &Path, code: &Code) -> Result<Vec<RouteSpec>, String> {
    let mut routes = Vec::new();
    for call in &code.calls {
        let at = format!("{}: {}", path.display(), call.place);
        let route = match call.args.first() {
            Some(Expr::Lit(literal)) => match &literal.lit {
                Lit::Str(route) => route.value(),
                _ => return Err(missing_path(&at)),
            },
            _ => return Err(missing_path(&at)),
        };
        let mut methods = Methods::default();
        for arg in call.args.iter().skip(1) {
            methods.visit_expr(arg);
        }
        if methods.found.is_empty() {
            return Err(format!(
                "{at}: the .route(\"{route}\", ...) call names no route method ({}), so its \
                 methods cannot be read",
                METHODS.map(|(name, _)| name).join(", ")
            ));
        }
        for method in methods.found {
            routes.push(RouteSpec {
                path: route.clone(),
                method: method.to_owned(),
            });
        }
    }
    Ok(routes)
}

fn missing_path(at: &str) -> String {
    format!("{at}: a .route(...) call has no path literal as its first argument")
}

/// The route methods a route's method router calls: `get(…)`,
/// `axum::routing::post(…)`, `.delete(…)`, nested ones too.
#[derive(Default)]
struct Methods {
    found: BTreeSet<&'static str>,
}

impl Methods {
    fn note(&mut self, name: &str) {
        if let Some((_, method)) = METHODS.iter().find(|(call, _)| *call == name) {
            self.found.insert(method);
        }
    }
}

impl<'ast> Visit<'ast> for Methods {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(function) = call.func.as_ref()
            && let Some(last) = function.path.segments.last()
        {
            self.note(&last.ident.to_string());
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.note(&call.method.to_string());
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        // A route method called inside a macro's body.
        if let Ok(names) = mac.parse_body_with(method_calls_in) {
            for name in names {
                self.note(&name);
            }
        }
    }
}

/// The names called in `input`'s tokens (`name(…)`), at any depth.
fn method_calls_in(input: ParseStream) -> syn::Result<Vec<String>> {
    let mut names = Vec::new();
    while !input.is_empty() {
        if input.peek(syn::Ident) && input.peek2(syn::token::Paren) {
            let name: syn::Ident = input.parse()?;
            names.push(name.to_string());
        } else if let Some(inner) = group(input)? {
            names.extend(method_calls_in(&inner)?);
        } else {
            skip_token(input)?;
        }
    }
    Ok(names)
}

/// The group (`(…)`, `[…]` or `{…}`) that `input` starts with, if it does.
fn group<'a>(input: ParseStream<'a>) -> syn::Result<Option<syn::parse::ParseBuffer<'a>>> {
    let inner;
    if input.peek(syn::token::Paren) {
        syn::parenthesized!(inner in input);
    } else if input.peek(syn::token::Bracket) {
        syn::bracketed!(inner in input);
    } else if input.peek(syn::token::Brace) {
        syn::braced!(inner in input);
    } else {
        return Ok(None);
    }
    Ok(Some(inner))
}

fn skip_token(input: ParseStream) -> syn::Result<()> {
    input.step(|cursor| {
        cursor
            .token_tree()
            .map(|(_, next)| ((), next))
            .ok_or_else(|| cursor.error("expected a token"))
    })
}

/// A `.route(…)` call: its arguments, and the path of the items it is in
/// (`impl ShellDispatcher::fn dispatch_all`).
struct RouteCall {
    args: Vec<Expr>,
    place: String,
}

impl RouteCall {
    /// Whether this call, outside the route folders, is a route (see the
    /// module's doc).
    fn is_a_route(&self) -> bool {
        let path_literal = matches!(
            self.args.first(),
            Some(Expr::Lit(syn::ExprLit {
                lit: Lit::Str(_),
                ..
            }))
        );
        let calls_a_method = self.args.iter().any(|arg| {
            let mut methods = Methods::default();
            methods.visit_expr(arg);
            !methods.found.is_empty()
        });
        path_literal || calls_a_method || self.args.len() == 2
    }

    /// Whether this call could be another type's method: two arguments,
    /// neither a path literal first nor a route method.
    fn is_another_method(&self) -> bool {
        self.args.len() == 2
            && !matches!(
                self.args.first(),
                Some(Expr::Lit(syn::ExprLit {
                    lit: Lit::Str(_),
                    ..
                }))
            )
            && !self.args.iter().any(|arg| {
                let mut methods = Methods::default();
                methods.visit_expr(arg);
                !methods.found.is_empty()
            })
    }
}

/// A file's code, as `syn` reads it.
struct Code {
    /// Its `.route(` calls, none of them under `#[cfg(test)]`.
    calls: Vec<RouteCall>,
    /// The modules it declares under `#[cfg(test)]` in files of their own
    /// (`mod tests;`), each by its path of module names from the file.
    test_modules: BTreeSet<Vec<String>>,
    /// Its own inner attributes say `#![cfg(test)]`.
    whole_file_is_a_test: bool,
}

impl Code {
    fn of(path: &Path, text: &str) -> Result<Self, String> {
        let file = syn::parse_file(text)
            .map_err(|e| format!("{} does not parse as Rust: {e}", path.display()))?;
        let whole_file_is_a_test = is_cfg_test(&file.attrs);
        let mut reader = Reader::default();
        if !whole_file_is_a_test {
            reader.visit_file(&file);
        }
        if let Some(error) = reader.error {
            return Err(format!("{}: {error}", path.display()));
        }
        let test_modules = reader
            .test_modules
            .difference(&reader.other_modules)
            .cloned()
            .collect();
        Ok(Self {
            calls: reader.calls,
            test_modules,
            whole_file_is_a_test,
        })
    }
}

/// Whether `attrs` hold `#[cfg(test)]` (or `#![cfg(test)]`).
fn is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Ident>()
                .is_ok_and(|ident| ident == "test")
    })
}

/// Reads a file's `.route(` calls and module declarations, past what
/// `#[cfg(test)]` stands on.
#[derive(Default)]
struct Reader {
    calls: Vec<RouteCall>,
    /// The inline modules the visit is in, `None` for one with a
    /// `#[path]` (whose files are elsewhere).
    modules: Vec<Option<String>>,
    /// How many blocks (a function's body, a closure's) the visit is in.
    blocks: usize,
    test_modules: BTreeSet<Vec<String>>,
    other_modules: BTreeSet<Vec<String>>,
    /// The items the visit is in, each named (`impl ShellDispatcher`,
    /// `fn dispatch_all`).
    items: Vec<String>,
    error: Option<String>,
}

impl Reader {
    /// The path of the module `name` declared where the visit is, if its
    /// file can be told.
    fn module_path(&self, name: &syn::Ident, attrs: &[Attribute]) -> Option<Vec<String>> {
        if self.blocks > 0 || attrs.iter().any(|attr| attr.path().is_ident("path")) {
            return None;
        }
        let mut path: Vec<String> = self.modules.iter().cloned().collect::<Option<_>>()?;
        path.push(name.to_string());
        Some(path)
    }

    /// Takes the `.route(` calls read from a macro's or an unparsed node's
    /// tokens (by `route_calls_in`).
    fn take_calls(&mut self, scanned: syn::Result<Vec<Vec<Expr>>>) {
        let found = match scanned {
            Ok(found) => found,
            Err(error) => {
                let place = self.place();
                self.error.get_or_insert_with(|| {
                    format!("{place}: a .route(...) call inside a macro cannot be read: {error}")
                });
                return;
            }
        };
        for args in found {
            for arg in &args {
                self.visit_expr(arg);
            }
            let place = self.place();
            self.calls.push(RouteCall { args, place });
        }
    }

    /// The path of the items the visit is in, or `top level`.
    fn place(&self) -> String {
        if self.items.is_empty() {
            "top level".to_owned()
        } else {
            self.items.join("::")
        }
    }

    /// Visits what `visit` visits inside the item named `name`, if it has
    /// one.
    fn inside(&mut self, name: Option<String>, visit: impl FnOnce(&mut Self)) {
        let named = name.is_some();
        self.items.extend(name);
        visit(self);
        if named {
            self.items.pop();
        }
    }
}

/// The arguments of each `.route(…)` call in `input`'s tokens, at any
/// depth. The arguments must be expressions.
fn route_calls_in(input: ParseStream) -> syn::Result<Vec<Vec<Expr>>> {
    let mut found = Vec::new();
    while !input.is_empty() {
        if input.peek(Token![.]) && input.peek2(syn::Ident) && input.peek3(syn::token::Paren) {
            input.parse::<Token![.]>()?;
            let name: syn::Ident = input.parse()?;
            if name == "route" {
                let inner;
                syn::parenthesized!(inner in input);
                let args = Punctuated::<Expr, Token![,]>::parse_terminated(&inner)?;
                found.push(args.into_iter().collect());
            }
        } else if let Some(inner) = group(input)? {
            found.extend(route_calls_in(&inner)?);
        } else {
            skip_token(input)?;
        }
    }
    Ok(found)
}

impl<'ast> Visit<'ast> for Reader {
    fn visit_item(&mut self, item: &'ast Item) {
        let test = is_cfg_test(item_attrs(item));
        match item {
            Item::Mod(module) if module.content.is_none() => {
                if let Some(path) = self.module_path(&module.ident, &module.attrs) {
                    if test {
                        self.test_modules.insert(path);
                    } else {
                        self.other_modules.insert(path);
                    }
                }
            }
            _ if test => {}
            Item::Mod(module) => {
                let has_path = module.attrs.iter().any(|attr| attr.path().is_ident("path"));
                self.modules
                    .push((!has_path).then(|| module.ident.to_string()));
                self.inside(item_name(item), |reader| visit::visit_item(reader, item));
                self.modules.pop();
            }
            Item::Verbatim(tokens) => self.take_calls(route_calls_in.parse2(tokens.clone())),
            _ => self.inside(item_name(item), |reader| visit::visit_item(reader, item)),
        }
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        match item {
            ImplItem::Verbatim(tokens) => self.take_calls(route_calls_in.parse2(tokens.clone())),
            _ if is_cfg_test(impl_item_attrs(item)) => {}
            _ => self.inside(impl_item_name(item), |reader| {
                visit::visit_impl_item(reader, item);
            }),
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        match item {
            TraitItem::Verbatim(tokens) => self.take_calls(route_calls_in.parse2(tokens.clone())),
            _ if is_cfg_test(trait_item_attrs(item)) => {}
            _ => self.inside(trait_item_name(item), |reader| {
                visit::visit_trait_item(reader, item);
            }),
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.blocks += 1;
        visit::visit_block(self, block);
        self.blocks -= 1;
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if !is_cfg_test(&local.attrs) {
            visit::visit_local(self, local);
        }
    }

    fn visit_stmt_macro(&mut self, stmt: &'ast syn::StmtMacro) {
        if !is_cfg_test(&stmt.attrs) {
            visit::visit_stmt_macro(self, stmt);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Verbatim(tokens) => self.take_calls(route_calls_in.parse2(tokens.clone())),
            _ if is_cfg_test(expr_attrs(expr)) => {}
            _ => visit::visit_expr(self, expr),
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method == "route" {
            self.calls.push(RouteCall {
                args: call.args.iter().cloned().collect(),
                place: self.place(),
            });
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.take_calls(mac.parse_body_with(route_calls_in));
    }

    fn visit_field(&mut self, field: &'ast syn::Field) {
        if !is_cfg_test(&field.attrs) {
            visit::visit_field(self, field);
        }
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if !is_cfg_test(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_pat_type(&mut self, argument: &'ast syn::PatType) {
        if !is_cfg_test(&argument.attrs) {
            visit::visit_pat_type(self, argument);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !is_cfg_test(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }

    fn visit_variant(&mut self, variant: &'ast syn::Variant) {
        if !is_cfg_test(&variant.attrs) {
            visit::visit_variant(self, variant);
        }
    }
}

/// How a place names `item`: `fn dispatch_all`, `impl ShellDispatcher`,
/// `impl Trait for Type`, `mod inner`, `macro_rules! routes`,
/// `thread_local!`; `None` for an item with no name of its own.
fn item_name(item: &Item) -> Option<String> {
    Some(match item {
        Item::Const(item) => format!("const {}", item.ident),
        Item::Enum(item) => format!("enum {}", item.ident),
        Item::Fn(item) => format!("fn {}", item.sig.ident),
        Item::Impl(item) => match &item.trait_ {
            Some((_, name, _)) => format!(
                "impl {} for {}",
                last_segment(name),
                type_name(&item.self_ty)
            ),
            None => format!("impl {}", type_name(&item.self_ty)),
        },
        Item::Macro(item) => match &item.ident {
            Some(name) => format!("macro_rules! {name}"),
            None => format!("{}!", last_segment(&item.mac.path)),
        },
        Item::Mod(item) => format!("mod {}", item.ident),
        Item::Static(item) => format!("static {}", item.ident),
        Item::Struct(item) => format!("struct {}", item.ident),
        Item::Trait(item) => format!("trait {}", item.ident),
        Item::Union(item) => format!("union {}", item.ident),
        _ => return None,
    })
}

fn impl_item_name(item: &ImplItem) -> Option<String> {
    Some(match item {
        ImplItem::Const(item) => format!("const {}", item.ident),
        ImplItem::Fn(item) => format!("fn {}", item.sig.ident),
        ImplItem::Macro(item) => format!("{}!", last_segment(&item.mac.path)),
        _ => return None,
    })
}

fn trait_item_name(item: &TraitItem) -> Option<String> {
    Some(match item {
        TraitItem::Const(item) => format!("const {}", item.ident),
        TraitItem::Fn(item) => format!("fn {}", item.sig.ident),
        TraitItem::Macro(item) => format!("{}!", last_segment(&item.mac.path)),
        _ => return None,
    })
}

fn last_segment(path: &syn::Path) -> String {
    path.segments
        .last()
        .map_or_else(String::new, |segment| segment.ident.to_string())
}

/// A type's name in a place: its path's last segment, through references.
fn type_name(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(ty) => last_segment(&ty.path),
        syn::Type::Reference(ty) => type_name(&ty.elem),
        _ => "_".to_owned(),
    }
}

fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

fn impl_item_attrs(item: &ImplItem) -> &[Attribute] {
    match item {
        ImplItem::Const(item) => &item.attrs,
        ImplItem::Fn(item) => &item.attrs,
        ImplItem::Type(item) => &item.attrs,
        ImplItem::Macro(item) => &item.attrs,
        _ => &[],
    }
}

fn trait_item_attrs(item: &TraitItem) -> &[Attribute] {
    match item {
        TraitItem::Const(item) => &item.attrs,
        TraitItem::Fn(item) => &item.attrs,
        TraitItem::Type(item) => &item.attrs,
        TraitItem::Macro(item) => &item.attrs,
        _ => &[],
    }
}

/// An expression's own attributes: `#[cfg(test)]` on a statement that is
/// an expression (`for`, a block, a call) stands here.
fn expr_attrs(expr: &Expr) -> &[Attribute] {
    match expr {
        Expr::Array(e) => &e.attrs,
        Expr::Assign(e) => &e.attrs,
        Expr::Async(e) => &e.attrs,
        Expr::Await(e) => &e.attrs,
        Expr::Binary(e) => &e.attrs,
        Expr::Block(e) => &e.attrs,
        Expr::Break(e) => &e.attrs,
        Expr::Call(e) => &e.attrs,
        Expr::Cast(e) => &e.attrs,
        Expr::Closure(e) => &e.attrs,
        Expr::Const(e) => &e.attrs,
        Expr::Continue(e) => &e.attrs,
        Expr::Field(e) => &e.attrs,
        Expr::ForLoop(e) => &e.attrs,
        Expr::Group(e) => &e.attrs,
        Expr::If(e) => &e.attrs,
        Expr::Index(e) => &e.attrs,
        Expr::Infer(e) => &e.attrs,
        Expr::Let(e) => &e.attrs,
        Expr::Lit(e) => &e.attrs,
        Expr::Loop(e) => &e.attrs,
        Expr::Macro(e) => &e.attrs,
        Expr::Match(e) => &e.attrs,
        Expr::MethodCall(e) => &e.attrs,
        Expr::Paren(e) => &e.attrs,
        Expr::Path(e) => &e.attrs,
        Expr::Range(e) => &e.attrs,
        Expr::RawAddr(e) => &e.attrs,
        Expr::Reference(e) => &e.attrs,
        Expr::Repeat(e) => &e.attrs,
        Expr::Return(e) => &e.attrs,
        Expr::Struct(e) => &e.attrs,
        Expr::Try(e) => &e.attrs,
        Expr::TryBlock(e) => &e.attrs,
        Expr::Tuple(e) => &e.attrs,
        Expr::Unary(e) => &e.attrs,
        Expr::Unsafe(e) => &e.attrs,
        Expr::While(e) => &e.attrs,
        Expr::Yield(e) => &e.attrs,
        _ => &[],
    }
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
        read_allowing(list, route_dirs, &[])
    }

    fn read_allowing(
        list: &[(&str, &str)],
        route_dirs: &[&str],
        allowed: &[(&str, &str)],
    ) -> Result<Vec<(String, String)>, String> {
        routes_of(&files(list), route_dirs, allowed)
            .map(|routes| routes.into_iter().map(|r| (r.path, r.method)).collect())
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(path, method)| ((*path).to_owned(), (*method).to_owned()))
            .collect()
    }

    const API: &str = "crates/server/src/api";
    const ONE: &str = r#"pub fn one() -> Router { Router::new().route("/v1/one", get(one)) }"#;

    /// Reads `source` as a route file and as a file outside the route
    /// folders: the routes it declares, and whether it is refused.
    fn in_and_out(source: &str) -> (Result<Vec<(String, String)>, String>, bool) {
        let inside = read(&[("crates/server/src/api/x.rs", source)], &[API]);
        let outside = read(
            &[
                ("crates/server/src/api/one.rs", ONE),
                ("crates/feature/src/x.rs", source),
            ],
            &[API],
        );
        let refused = outside.as_ref().err().is_some_and(|error| {
            error.contains("crates/feature/src/x.rs: ") && error.contains(": declares a route")
        });
        (inside, refused)
    }

    /// `budget(` and `target(` end in `get(`: a method is a call of its own
    /// name only, wherever it falls in the route's call.
    #[test]
    fn a_route_method_is_read_only_as_a_whole_word() {
        let source = r#"
            pub fn routes() -> Router {
                Router::new()
                    .route("/v1/budget", post(budget(limits)))
                    .route("/v1/target", put(retarget(runs)).delete(drop_target))
                    .route("/v1/runs", post(target(runs)).get(list_runs))
                    .route("/v1/plain", axum::routing::get(read))
            }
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
                /* .route("/v1/block", get(old)) */
                Router::new().route("/v1/real", get(real)) // .route("/v1/tail", get(x))
            }
        "#;
        assert_eq!(
            read(&[("crates/server/src/api/a.rs", source)], &[API]),
            Ok(pairs(&[("/v1/real", "GET")]))
        );
    }

    /// A block comment inside a block comment does not end it.
    #[test]
    fn a_route_in_a_nested_block_comment_is_no_route() {
        let source = r#"
            pub fn routes() -> Router {
                /* outer /* inner */ .route("/v1/after", get(old)) */
                Router::new().route("/v1/real", get(real))
            }
        "#;
        assert_eq!(
            in_and_out(source),
            (Ok(pairs(&[("/v1/real", "GET")])), true)
        );
        let only_comment = r#"
            /* /* inner */ Router::new().route("/v1/after", get(old)) */
            pub fn f() {}
        "#;
        assert!(!in_and_out(only_comment).1);
    }

    #[test]
    fn a_comment_or_a_route_inside_a_literal_is_not_read_as_one() {
        // `//` in a string starts no comment, a `.route(` inside a string
        // is text, and a quote or a bracket in a char literal opens nothing.
        let source = concat!(
            "pub fn routes() -> Router {\n",
            "    let url = \"http://example.invalid/x\"; let quote = '\"'; let open = '(';\n",
            "    let said = \".route(\\\"/v1/said\\\", get(x))\";\n",
            "    let life: &'static str = \"\";\n",
            "    Router::new().route(\"/v1/real\", post(real))\n",
            "}\n",
        );
        assert_eq!(
            read(&[("crates/server/src/api/a.rs", source)], &[API]),
            Ok(pairs(&[("/v1/real", "POST")]))
        );
    }

    /// A raw string, a raw byte string or a raw C string holding `.route(`,
    /// and `"#` inside a `##` one, is text.
    #[test]
    fn a_route_inside_a_raw_string_is_no_route() {
        let source = concat!(
            "pub fn routes() -> Router {\n",
            "    let raw = r##\"a \"# .route(\"/v1/raw\", get(x)) in a raw string\"##;\n",
            "    let bytes = br#\".route(\"/v1/bytes\", get(x))\"#;\n",
            "    Router::new().route(\"/v1/real\", post(real))\n",
            "}\n",
        );
        assert_eq!(
            in_and_out(source),
            (Ok(pairs(&[("/v1/real", "POST")])), true)
        );
        let quiet = "pub fn f() { let raw = r#\".route(\"/v1/raw\", get(x))\"#; }";
        assert!(!in_and_out(quiet).1);
    }

    #[test]
    fn a_route_inside_a_raw_c_string_is_no_route() {
        let source = concat!(
            "pub fn routes() -> Router {\n",
            "    let c = cr#\"\".route(\"/v1/inside\", get(x))\"#;\n",
            "    Router::new().route(\"/v1/i\", get(i))\n",
            "}\n",
        );
        assert_eq!(in_and_out(source), (Ok(pairs(&[("/v1/i", "GET")])), true));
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
        let in_tests = r#"pub fn f() -> Router { Router::new().route("/v1/file", get(x)) }"#;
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

    /// The review's first probe: `#![cfg(test)]` inside a module makes only
    /// that module a test, never the whole file.
    #[test]
    fn a_test_module_s_inner_cfg_test_hides_only_that_module() {
        let source = r#"
            pub fn r() -> Router { Router::new().route("/v1/a", get(a)) }
            mod tests {
                #![cfg(test)]
                fn t() -> Router { Router::new().route("/v1/test", get(t)) }
            }
        "#;
        assert_eq!(in_and_out(source), (Ok(pairs(&[("/v1/a", "GET")])), true));
    }

    /// The review's second probe: a test-only macro item, or a test-only
    /// statement that ends in a block, takes nothing after it.
    #[test]
    fn a_test_only_macro_item_or_block_statement_hides_nothing_after_it() {
        let macro_item = r#"
            #[cfg(test)]
            thread_local! { static X: u8 = 0; }
            pub fn r() -> Router { Router::new().route("/v1/b", get(b)) }
        "#;
        assert_eq!(
            in_and_out(macro_item),
            (Ok(pairs(&[("/v1/b", "GET")])), true)
        );
        let block_statement = r#"
            pub fn r(r: Router) -> Router {
                #[cfg(test)]
                for p in probes() { p.arm(); }
                let r = r.route("/v1/c", get(c));
                r
            }
        "#;
        assert_eq!(
            in_and_out(block_statement),
            (Ok(pairs(&[("/v1/c", "GET")])), true)
        );
    }

    #[test]
    fn a_test_only_impl_hides_nothing_after_it() {
        let source = r#"
            #[cfg(test)]
            impl State {
                fn probe() -> Router { Router::new().route("/v1/probe", get(p)) }
            }
            pub fn r() -> Router { Router::new().route("/v1/after", get(a)) }
        "#;
        assert_eq!(
            in_and_out(source),
            (Ok(pairs(&[("/v1/after", "GET")])), true)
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

    /// A `#[cfg(test)] mod tests;` inside an inline module names that
    /// module's `tests`, never the file's own.
    #[test]
    fn a_nested_test_module_names_its_own_file() {
        let source = r#"
            mod tests;
            mod inner {
                #[cfg(test)]
                mod tests;
            }
        "#;
        let tests = r#"pub fn r() -> Router { Router::new().route("/v1/tests", get(t)) }"#;
        assert_eq!(
            read(
                &[
                    ("crates/server/src/api/mod.rs", source),
                    ("crates/server/src/api/tests.rs", tests),
                    ("crates/server/src/api/inner/tests.rs", ONE),
                ],
                &[API]
            ),
            Ok(pairs(&[("/v1/tests", "GET")]))
        );
    }

    /// A route call inside a macro's body is read; one that cannot be read
    /// is refused, naming its file and enclosing item.
    #[test]
    fn a_route_inside_a_macro_is_read() {
        let source = r#"
            pub fn r() -> Vec<Router> { vec![Router::new().route("/v1/m", get(m))] }
        "#;
        assert_eq!(in_and_out(source), (Ok(pairs(&[("/v1/m", "GET")])), true));
        let unreadable = r#"
            macro_rules! routes { ($p:expr) => { Router::new().route($p, get(x)) } }
            pub fn r() -> Router { Router::new().route("/v1/real", get(real)) }
        "#;
        let error = read(&[("crates/server/src/api/x.rs", unreadable)], &[API])
            .err()
            .unwrap_or_default();
        assert!(
            error.contains("crates/server/src/api/x.rs: macro_rules! routes:"),
            "{error}"
        );
    }

    /// A route-folder `.route(` whose method router calls no route method
    /// is refused, never dropped from the schema.
    #[test]
    fn a_route_folder_route_with_no_method_is_refused() {
        let source = "pub fn r(mr: MethodRouter) -> Router {\n    Router::new()\n        .route(\"/v1/x\", mr)\n}\n";
        let error = read(
            &[
                ("crates/server/src/api/one.rs", ONE),
                ("crates/server/src/api/x.rs", source),
            ],
            &[API],
        )
        .err()
        .unwrap_or_default();
        assert!(
            error.contains("crates/server/src/api/x.rs: fn r:"),
            "{error}"
        );
        assert!(error.contains("no route method"), "{error}");
    }

    #[test]
    fn a_file_that_does_not_parse_is_refused() {
        let error = read(
            &[
                ("crates/server/src/api/one.rs", ONE),
                ("crates/feature/src/broken.rs", "pub fn f( {"),
            ],
            &[API],
        )
        .err()
        .unwrap_or_default();
        assert!(error.contains("crates/feature/src/broken.rs"), "{error}");
    }

    #[test]
    fn the_routes_are_read_from_every_route_folder() {
        let two = r#"pub fn two() -> Router { Router::new().route("/v1/two", delete(two)) }"#;
        assert_eq!(
            read(
                &[
                    ("crates/server/src/api/one.rs", ONE),
                    ("crates/feature/src/api/two.rs", two),
                ],
                &[API, "crates/feature/src/api"]
            ),
            Ok(pairs(&[("/v1/one", "GET"), ("/v1/two", "DELETE")]))
        );
    }

    /// A route place may be one file: it is read, and a route in a file
    /// beside it is still refused.
    #[test]
    fn a_route_file_is_read_and_a_route_beside_it_is_refused() {
        let two = r#"pub fn routes() -> Router { Router::new().route("/v1/two", delete(two)) }"#;
        let place = "crates/feature/src/routes.rs";
        assert_eq!(
            read(
                &[("crates/server/src/api/one.rs", ONE), (place, two)],
                &[API, place]
            ),
            Ok(pairs(&[("/v1/one", "GET"), ("/v1/two", "DELETE")]))
        );
        let error = read(
            &[(place, two), ("crates/feature/src/lib.rs", ONE)],
            &[place],
        )
        .err()
        .unwrap_or_default();
        assert!(
            error.contains(
                "crates/feature/src/lib.rs: fn one: declares a route outside the route folders"
            ),
            "{error}"
        );
    }

    /// A listed route place that does not exist is an error, never an empty
    /// read: its routes would be missing from the wire's schema.
    #[test]
    fn a_route_place_that_does_not_exist_is_refused() {
        let error = read(
            &[("crates/server/src/api/one.rs", ONE)],
            &[
                API,
                "crates/feature/src/routes.rs",
                "crates/gone/src/routes",
            ],
        )
        .err()
        .unwrap_or_default();
        for missing in ["crates/feature/src/routes.rs", "crates/gone/src/routes"] {
            assert!(
                error.contains(&format!("the route place {missing} does not exist")),
                "{error}"
            );
        }
    }

    #[test]
    fn a_folder_inside_a_route_folder_is_refused() {
        let error = read(
            &[
                ("crates/server/src/api/one.rs", ONE),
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
                    ("crates/server/src/api/tests/flows.rs", ONE),
                ],
                &[API]
            ),
            Ok(pairs(&[("/v1/one", "GET")]))
        );
    }

    #[test]
    fn a_route_outside_the_route_folders_is_refused() {
        let moved =
            r#"pub fn routes() -> Router { Router::new().route("/v1/moved", post(moved)) }"#;
        let error = read(
            &[
                ("crates/server/src/api/one.rs", ONE),
                ("crates/feature/src/api.rs", moved),
            ],
            &[API],
        )
        .err()
        .unwrap_or_default();
        assert!(
            error.contains(
                "crates/feature/src/api.rs: fn routes: declares a route outside the route folders"
            ),
            "{error}"
        );
        // A path that is not a string literal is a route too.
        let by_name = "pub fn r() -> Router { Router::new().route(MOVED, get(moved)) }";
        assert!(in_and_out(by_name).1);
        // And so is a route whose path and method router are both named.
        let both_named =
            "pub fn r(path: &str, mr: MethodRouter) -> Router { Router::new().route(path, mr) }";
        assert!(in_and_out(both_named).1);
        let from_a_router = "pub fn r(router: Router) -> Router { router.route(path, mr) }";
        assert!(in_and_out(from_a_router).1);
    }

    /// A method of another type named `route` with no argument or one is
    /// no route, nor is a test's route.
    #[test]
    fn a_method_named_route_or_a_test_s_route_outside_is_no_route() {
        let others = r#"
            fn pick(&self) { self.inner.route(); self.pick.route(action); }
            fn one(&self) { self.shared.route().clone(); remote.route().await; }
            // .route("/v1/commented", get(x))
            #[cfg(test)]
            mod tests {
                fn server() -> Router { Router::new().route("/ok", get(ok)) }
            }
        "#;
        assert!(!in_and_out(others).1);
        assert_eq!(
            read(
                &[
                    ("crates/server/src/api/one.rs", ONE),
                    ("crates/feature/src/relay.rs", others),
                ],
                &[API]
            ),
            Ok(pairs(&[("/v1/one", "GET")]))
        );
    }

    /// Outside the route folders any two-argument `.route(` is a route,
    /// whatever it is called on, but for one in an allowed file and item;
    /// an allowed item that holds no such call is refused too.
    #[test]
    fn a_two_argument_route_outside_is_refused_unless_its_item_is_allowed() {
        let on_a_field = "pub fn r(state: S) -> Router {\n    state.router.route(path, mr)\n}\n";
        assert!(in_and_out(on_a_field).1);
        let feature = r#"
            impl Dispatcher {
                fn other(&self) {}
                fn pick(&self) {
                    if services.feature_routes.route(action, cx) {}
                }
            }
        "#;
        let list = [
            ("crates/server/src/api/one.rs", ONE),
            ("crates/feature/src/pick.rs", feature),
        ];
        let error = read(&list, &[API]).err().unwrap_or_default();
        assert!(
            error
                .contains("crates/feature/src/pick.rs: impl Dispatcher::fn pick: declares a route"),
            "{error}"
        );
        assert_eq!(
            read_allowing(
                &list,
                &[API],
                &[("crates/feature/src/pick.rs", "impl Dispatcher::fn pick")]
            ),
            Ok(pairs(&[("/v1/one", "GET")]))
        );
        let error = read_allowing(
            &list,
            &[API],
            &[("crates/feature/src/pick.rs", "impl Dispatcher::fn other")],
        )
        .err()
        .unwrap_or_default();
        assert!(
            error
                .contains("crates/feature/src/pick.rs: impl Dispatcher::fn pick: declares a route"),
            "{error}"
        );
        assert!(
            error.contains(
                "crates/feature/src/pick.rs: impl Dispatcher::fn other is allowed a two-argument"
            ),
            "{error}"
        );
    }

    /// An allowed item that holds no two-argument `.route(` (it moved, was
    /// renamed or was removed) is refused, even when nothing else is.
    #[test]
    fn an_allowed_item_with_no_two_argument_route_is_refused() {
        let feature = r#"
            impl Dispatcher {
                fn pick(&self) { self.inner.route(); }
            }
        "#;
        let list = [
            ("crates/server/src/api/one.rs", ONE),
            ("crates/feature/src/pick.rs", feature),
        ];
        assert_eq!(read(&list, &[API]), Ok(pairs(&[("/v1/one", "GET")])));
        for stale in [
            ("crates/feature/src/pick.rs", "impl Dispatcher::fn pick"),
            ("crates/feature/src/gone.rs", "fn gone"),
        ] {
            let error = read_allowing(&list, &[API], &[stale])
                .err()
                .unwrap_or_default();
            assert!(
                error.contains(&format!(
                    "{}: {} is allowed a two-argument",
                    stale.0, stale.1
                )),
                "{stale:?}: {error}"
            );
        }
    }

    #[test]
    fn no_route_at_all_is_refused() {
        let error = read(&[("crates/server/src/api/a.rs", "pub fn f() {}")], &[API])
            .err()
            .unwrap_or_default();
        assert!(error.contains("no routes parsed"), "{error}");
    }
}
