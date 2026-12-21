use std::path::{Path, PathBuf};
use std::process::ExitCode;

use themegen::lint::lint_repo;
use themegen::{check, generate, GenError};

const USAGE: &str = "usage: themegen <generate|check|lint> [--root <dir>]";

/// The repository's folder: the nearest folder above `start` that holds
/// both `Cargo.lock` and a `Cargo.toml` with `[workspace]`.
fn repo_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .skip(1)
        .find(|dir| {
            dir.join("Cargo.lock").is_file()
                && std::fs::read_to_string(dir.join("Cargo.toml"))
                    .is_ok_and(|text| text.contains("[workspace]"))
        })
        .map(Path::to_path_buf)
}

fn parse_root(args: &[String]) -> Result<PathBuf, String> {
    match args {
        [] => repo_root(Path::new(env!("CARGO_MANIFEST_DIR")))
            .ok_or_else(|| format!("no Cargo workspace root above {}", env!("CARGO_PKG_NAME"))),
        [flag, dir] if flag == "--root" => Ok(PathBuf::from(dir)),
        _ => Err(USAGE.to_string()),
    }
}

fn report(err: &GenError) -> ExitCode {
    eprintln!("{err}");
    ExitCode::from(1)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if !matches!(cmd.as_str(), "generate" | "check" | "lint") {
        eprintln!("unknown command `{cmd}`\n{USAGE}");
        return ExitCode::from(2);
    }
    let root = match parse_root(rest) {
        Ok(r) => r,
        Err(m) => {
            eprintln!("{m}");
            return ExitCode::from(2);
        }
    };
    let tokens = root.join("design/tokens");
    let out = root.join("design/generated");
    match cmd.as_str() {
        "generate" => match generate(&tokens, &out) {
            Ok(paths) => {
                for p in paths {
                    println!("wrote {}", p.display());
                }
                ExitCode::SUCCESS
            }
            Err(e) => report(&e),
        },
        "check" => match check(&tokens, &out) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => report(&e),
        },
        _ => match lint_repo(&root) {
            Ok(findings) if findings.is_empty() => ExitCode::SUCCESS,
            Ok(findings) => {
                for f in findings {
                    let rel = f.path.strip_prefix(&root).unwrap_or(&f.path);
                    println!("{}:{}: {}", rel.display(), f.line, f.text);
                }
                ExitCode::from(1)
            }
            Err(e) => {
                eprintln!("lint failed: {e}");
                ExitCode::from(1)
            }
        },
    }
}
