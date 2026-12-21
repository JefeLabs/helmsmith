use std::path::{Path, PathBuf};

/// The repository's folder: the nearest folder above this crate that holds
/// both `Cargo.lock` and a `Cargo.toml` with `[workspace]`.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .skip(1)
        .find(|dir| {
            dir.join("Cargo.lock").is_file()
                && std::fs::read_to_string(dir.join("Cargo.toml"))
                    .is_ok_and(|text| text.contains("[workspace]"))
        })
        .map(Path::to_path_buf)
        .unwrap_or_else(|| panic!("no Cargo workspace root above {}", env!("CARGO_PKG_NAME")))
}

#[test]
fn repo_has_no_literal_colors() {
    let findings = themegen::lint::lint_repo(&repo_root()).unwrap();
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn generated_files_are_current() {
    let r = repo_root();
    themegen::check(&r.join("design/tokens"), &r.join("design/generated")).unwrap();
}
