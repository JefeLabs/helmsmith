//! `helmsmithd move-home`: the app's way to move homes
//! ([`helmsmith_runtime::move_home`]). Every path is an argument: the
//! subcommand never resolves a default home, and refuses without
//! `--from` and `--to`.
//!
//! ```text
//! helmsmithd move-home (--check | --run | --list-new-homes | --go-back | --forget-old)
//!     --from <old> --to <new> [--home-pair <old>=<new>]... [--leave <folder>]...
//! ```
//!
//! `--leave` names a folder under `--from` the move leaves where it is (one
//! the app will never open again, with open agents): it is never read,
//! copied or marked, and the report lists it.
//!
//! `--check` prints each blocker as a JSON line; `--run` prints the report
//! as JSON; `--list-new-homes` prints each home in the new folder, the plan's
//! and any other found by what it holds, as a JSON line `{"home": …}`, for
//! the app to stop each one's daemon before `--go-back`; `--go-back` and
//! `--forget-old` print nothing. A failure is one
//! line on standard error that names no path. A `--run` whose switch was
//! made but a step after it failed exits 0: its report says `steps_left`,
//! and standard error says so in one line.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use helmsmith_runtime::move_home::{self, MoveError, MovePlan};

const NAME: &str = "move-home";
const EXIT_USAGE: u8 = 2;
/// What a call with no mode, or two, is told.
const MODES: &str = "give one of --check, --run, --list-new-homes, --go-back and --forget-old";
/// What `--run` says when the switch was made and a step after it failed:
/// the move is done (exit 0, `steps_left` in the report).
const STEPS_LEFT: &str = "moved, with steps left: the next start finishes them";

/// What `move-home` was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Check,
    Run,
    ListNewHomes,
    GoBack,
    ForgetOld,
}

/// Runs `move-home` when it is the first argument; `None` otherwise.
pub fn try_dispatch(args: &[OsString]) -> Option<ExitCode> {
    if args.first().and_then(|first| first.to_str()) != Some(NAME) {
        return None;
    }
    Some(match parse(&args[1..]) {
        Ok((mode, plan)) => run(mode, &plan),
        Err(usage) => {
            eprintln!("helmsmithd {NAME}: {usage}");
            ExitCode::from(EXIT_USAGE)
        }
    })
}

/// The mode and the plan of `args`.
fn parse(args: &[OsString]) -> Result<(Mode, MovePlan), String> {
    let mut mode = None;
    let (mut from, mut to, mut pairs, mut left) = (None, None, Vec::new(), Vec::new());
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let word = arg.to_str().ok_or("an argument is not text")?;
        let mut value = || {
            rest.next()
                .map(PathBuf::from)
                .ok_or(format!("{word} needs a value"))
        };
        match word {
            "--check" | "--run" | "--list-new-homes" | "--go-back" | "--forget-old"
                if mode.is_some() =>
            {
                return Err(MODES.into());
            }
            "--check" => mode = Some(Mode::Check),
            "--run" => mode = Some(Mode::Run),
            "--list-new-homes" => mode = Some(Mode::ListNewHomes),
            "--go-back" => mode = Some(Mode::GoBack),
            "--forget-old" => mode = Some(Mode::ForgetOld),
            "--from" => from = Some(value()?),
            "--to" => to = Some(value()?),
            "--home-pair" => {
                let pair = value()?;
                let text = pair.to_str().ok_or("a --home-pair is not text")?;
                let (old, new) = text.split_once('=').ok_or("--home-pair is <old>=<new>")?;
                pairs.push((PathBuf::from(old), PathBuf::from(new)));
            }
            "--leave" => left.push(value()?),
            // Never repeated: it may be a path.
            _ => return Err("an unknown argument was given".into()),
        }
    }
    let mode = mode.ok_or(MODES)?;
    let (Some(from), Some(to)) = (from, to) else {
        return Err("needs --from and --to: it never moves a default home".into());
    };
    let plan = MovePlan::new(from, to, pairs, chrono::Utc::now())
        .and_then(|plan| plan.with_left(left))
        .map_err(|e| e.to_string())?;
    Ok((mode, plan))
}

/// Runs `mode` on `plan`, printing what it says.
fn run(mode: Mode, plan: &MovePlan) -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => return failed(&MoveError::Io(e)),
    };
    let done: Result<Vec<String>, MoveError> = runtime.block_on(async {
        match mode {
            Mode::Check => Ok(move_home::blockers(plan)
                .await?
                .iter()
                .map(|blocker| serde_json::to_string(blocker).unwrap_or_default())
                .collect()),
            Mode::Run => {
                let report = move_home::move_homes(plan).await?;
                if report.steps_left {
                    eprintln!("helmsmithd {NAME}: {STEPS_LEFT}");
                }
                Ok(vec![serde_json::to_string(&report).unwrap_or_default()])
            }
            Mode::ListNewHomes => Ok(move_home::new_homes(plan)?
                .iter()
                .map(|home| serde_json::json!({ "home": home }).to_string())
                .collect()),
            Mode::GoBack => move_home::go_back(plan).map(|()| Vec::new()),
            Mode::ForgetOld => move_home::forget_old(plan).map(|()| Vec::new()),
        }
    });
    match done {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => failed(&e),
    }
}

fn failed(e: &MoveError) -> ExitCode {
    eprintln!("helmsmithd {NAME}: {e}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn move_home_needs_its_paths_and_one_mode() {
        let usage = |words: &[&str]| parse(&args(words)).unwrap_err();
        assert!(usage(&["--check"]).contains("needs --from and --to"));
        assert!(usage(&["--run", "--from", "/a/old"]).contains("needs --from and --to"));
        assert!(usage(&["--from", "/a/old", "--to", "/a/new"]).contains("give one of"));
        assert!(usage(&["--check", "--run", "--from", "/a", "--to", "/b"]).contains("give one of"));
        assert!(usage(&[
            "--run",
            "--from",
            "/a/o",
            "--to",
            "/b/n",
            "--home-pair",
            "x"
        ])
        .contains("<old>=<new>"));
        let (mode, plan) = parse(&args(&[
            "--run",
            "--from",
            "/a/old",
            "--to",
            "/b/new",
            "--home-pair",
            "/a/old/nested/w=/b/new/nested/w",
        ]))
        .unwrap();
        assert_eq!(mode, Mode::Run);
        assert_eq!(plan.homes.len(), 2);
        let (_, plan) = parse(&args(&[
            "--run",
            "--from",
            "/a/old",
            "--to",
            "/b/new",
            "--leave",
            "/a/old/nested/gone",
        ]))
        .unwrap();
        assert_eq!(plan.left, [PathBuf::from("/a/old/nested/gone")]);
        assert!(
            usage(&["--run", "--from", "/a/o", "--to", "/b/n", "--leave", "/c"])
                .contains("not usable")
        );
        assert!(try_dispatch(&args(&["start"])).is_none());
        let (mode, _) = parse(&args(&[
            "--list-new-homes",
            "--from",
            "/a/old",
            "--to",
            "/b/new",
        ]))
        .unwrap();
        assert_eq!(mode, Mode::ListNewHomes);
    }

    /// An argument it does not know may be a path: it is never repeated.
    #[test]
    fn an_unknown_argument_is_not_repeated() {
        let said = parse(&args(&["--check", "/path/to/somewhere"])).unwrap_err();
        assert!(said.contains("unknown argument"), "{said}");
        assert!(!said.contains("/path/to/somewhere"), "{said}");
    }
}
