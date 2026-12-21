//! The environment variables the daemon and the app read, renamed from
//! `SMITHAGENTS_*` to `HELMSMITH_*`. A variable a person sets keeps its old
//! name as a fallback for one transition ([`read_renamed`]); the new name
//! wins when both are set. The guards (`HELMSMITH_NO_*`) have no fallback.

use std::ffi::{OsStr, OsString};

/// What [`read_renamed`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renamed {
    /// The new name is set: its value.
    New(OsString),
    /// Only the old name is set: its value. The caller logs the old name
    /// once, never the value ([`old_name_read`]).
    Old(OsString),
    /// Neither is set, or each is empty.
    Unset,
}

/// The variable `new`, else the one it was called before the rename, `old`.
/// The one rule of every renamed variable: an empty value counts as unset,
/// under either name, so an empty `new` reads `old` (and the caller logs
/// the old name), and an empty `old` is no value.
pub fn read_renamed(new: &str, old: &str) -> Renamed {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    match (set(new), set(old)) {
        (Some(value), _) => Renamed::New(value),
        (None, Some(value)) => Renamed::Old(value),
        (None, None) => Renamed::Unset,
    }
}

/// What the caller logs, once and at `info`, when it read the old name
/// `old` because `new` is not set. It names the variables, never a value.
pub fn old_name_read(old: &str, new: &str) -> String {
    format!("the old variable {old} was read; rename it to {new}")
}

/// The value of the guard `name` (a `HELMSMITH_NO_*` variable) in `vars`,
/// an environment read by name. A guard is read under its own name only:
/// its name from before the rename (`SMITHAGENTS_NO_*`) is never read, so
/// an old name left in a shell, even `0`, changes nothing. The guard is on
/// when this value is exactly `1` ([`guard_is_on`]).
pub fn guard_value(name: &str, vars: impl Fn(&str) -> Option<OsString>) -> Option<OsString> {
    vars(name)
}

/// [`guard_value`] in this process's environment.
pub fn read_guard(name: &str) -> Option<OsString> {
    guard_value(name, |name| std::env::var_os(name))
}

/// Whether a guard's value turns it on: exactly `1`. Unset, empty or any
/// other value leaves it off.
pub fn guard_is_on(value: Option<&OsStr>) -> bool {
    value == Some(OsStr::new("1"))
}

/// How a plugin's secret variable begins.
pub const SECRET_PREFIX: &str = "HELMSMITH_SECRET_";
/// How a plugin's secret variable began before the rename; still read.
pub const OLD_SECRET_PREFIX: &str = "SMITHAGENTS_SECRET_";

/// The two names of a plugin's secret variable, the new one first:
/// `HELMSMITH_SECRET_<PLUGIN>__<KEY>` and `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`,
/// each part upper case with `-` as `_`. A plugin id and a secret key never
/// hold `--` nor end in `-`, so the double underscore names one pair only.
pub fn secret_variable(plugin: &str, key: &str) -> (String, String) {
    let upper = |s: &str| s.to_ascii_uppercase().replace('-', "_");
    let rest = format!("{}__{}", upper(plugin), upper(key));
    (
        format!("{SECRET_PREFIX}{rest}"),
        format!("{OLD_SECRET_PREFIX}{rest}"),
    )
}

/// The daemon's home, set by a person or a script: the runtime's home,
/// read alone and never derived from `HELMSMITH_HOME`, which belongs to other
/// tools.
pub const RUNTIME_HOME: &str = "HELMSMITH_RUNTIME_HOME";
/// [`RUNTIME_HOME`]'s name before the rename; still read when it is unset.
pub const OLD_HOME: &str = "SMITHAGENTS_HOME";

/// The app's log level (`error` to `trace`).
pub const LOG: &str = "HELMSMITH_LOG";
/// [`LOG`]'s name before the rename; still read.
pub const OLD_LOG: &str = "SMITHAGENTS_LOG";
/// The model of Claude Code's polish pass.
pub const POLISH_MODEL: &str = "HELMSMITH_POLISH_MODEL";
/// [`POLISH_MODEL`]'s name before the rename; still read.
pub const OLD_POLISH_MODEL: &str = "SMITHAGENTS_POLISH_MODEL";
/// Where a debug build of the app loads its chat pages from.
pub const WEB_ORIGIN: &str = "HELMSMITH_WEB_ORIGIN";
/// [`WEB_ORIGIN`]'s name before the rename; still read.
pub const OLD_WEB_ORIGIN: &str = "SMITHAGENTS_WEB_ORIGIN";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_variable_wins_when_both_are_set() {
        std::env::set_var("HELMSMITH_TEST_RENAMED_BOTH", "new value");
        std::env::set_var("SMITHAGENTS_TEST_RENAMED_BOTH", "old value");
        assert_eq!(
            read_renamed(
                "HELMSMITH_TEST_RENAMED_BOTH",
                "SMITHAGENTS_TEST_RENAMED_BOTH"
            ),
            Renamed::New("new value".into())
        );
    }

    #[test]
    fn the_old_variable_is_read_when_only_it_is_set() {
        std::env::remove_var("HELMSMITH_TEST_RENAMED_OLD");
        std::env::set_var("SMITHAGENTS_TEST_RENAMED_OLD", "old value");
        assert_eq!(
            read_renamed("HELMSMITH_TEST_RENAMED_OLD", "SMITHAGENTS_TEST_RENAMED_OLD"),
            Renamed::Old("old value".into())
        );
        std::env::remove_var("HELMSMITH_TEST_RENAMED_NONE");
        std::env::remove_var("SMITHAGENTS_TEST_RENAMED_NONE");
        assert_eq!(
            read_renamed(
                "HELMSMITH_TEST_RENAMED_NONE",
                "SMITHAGENTS_TEST_RENAMED_NONE"
            ),
            Renamed::Unset
        );
    }

    #[test]
    fn an_empty_variable_counts_as_unset() {
        std::env::set_var("HELMSMITH_TEST_RENAMED_EMPTY", "");
        std::env::set_var("SMITHAGENTS_TEST_RENAMED_EMPTY", "old value");
        assert_eq!(
            read_renamed(
                "HELMSMITH_TEST_RENAMED_EMPTY",
                "SMITHAGENTS_TEST_RENAMED_EMPTY"
            ),
            Renamed::Old("old value".into())
        );
        std::env::set_var("HELMSMITH_TEST_RENAMED_BOTH_EMPTY", "");
        std::env::set_var("SMITHAGENTS_TEST_RENAMED_BOTH_EMPTY", "");
        assert_eq!(
            read_renamed(
                "HELMSMITH_TEST_RENAMED_BOTH_EMPTY",
                "SMITHAGENTS_TEST_RENAMED_BOTH_EMPTY"
            ),
            Renamed::Unset
        );
    }

    #[test]
    fn a_guard_is_read_under_its_new_name_only() {
        use std::collections::HashMap;

        let on = |vars: &HashMap<String, &str>, guard: &str| {
            guard_is_on(guard_value(guard, |name| vars.get(name).map(OsString::from)).as_deref())
        };
        for guard in [
            "HELMSMITH_NO_REAL_HOME",
            "HELMSMITH_NO_PROGRAM_LOOKUP",
            "HELMSMITH_NO_MISE_INSTALL",
            "HELMSMITH_NO_ENGINE_LOOKUP",
            "HELMSMITH_NO_SANDBOX_LOOKUP",
        ] {
            let old = guard.replacen("HELMSMITH_", "SMITHAGENTS_", 1);
            let only_old = HashMap::from([(old.clone(), "1")]);
            assert!(!on(&only_old, guard), "{old}=1 alone turned {guard} on");
            let new_on = HashMap::from([(guard.to_owned(), "1"), (old.clone(), "0")]);
            assert!(on(&new_on, guard), "{guard}=1 left it off beside {old}=0");
            let new_off = HashMap::from([(guard.to_owned(), "0"), (old.clone(), "1")]);
            assert!(!on(&new_off, guard), "{old}=1 turned {guard}=0 on");
        }
    }

    #[test]
    fn the_old_name_is_named_and_no_value() {
        assert_eq!(
            old_name_read("SMITHAGENTS_LOG", "HELMSMITH_LOG"),
            "the old variable SMITHAGENTS_LOG was read; rename it to HELMSMITH_LOG"
        );
    }

    #[test]
    fn a_secret_variable_has_a_new_and_an_old_name() {
        assert_eq!(
            secret_variable("my-plug", "api-key"),
            (
                "HELMSMITH_SECRET_MY_PLUG__API_KEY".to_owned(),
                "SMITHAGENTS_SECRET_MY_PLUG__API_KEY".to_owned()
            )
        );
    }
}
