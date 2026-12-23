//! What can go wrong on the way to a remote daemon.
//!
//! The app's sentences (with the runtime's name and the destination) are
//! made from these by the app; the `Display` texts here are for logs. No
//! variant carries the daemon's token, a fingerprint, or what `ssh` printed
//! on its standard output.

use super::contract::RemoteError;

/// Classification of an OpenSSH stderr line for non-retryable failure detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SshFailureKind {
    HostKey,
    AuthRefused,
    Other,
}

/// How the last line of `ssh` begins when the remote's host key is not the
/// one in the owner's known hosts, or is not known at all. OpenSSH prints
/// `Host key verification failed.` as its last line in both cases; the
/// banner `@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @`
/// comes before it, and is the last line only of an output cut short.
const HOST_KEY_FAILURES: [&str; 2] = [
    "Host key verification failed",
    "REMOTE HOST IDENTIFICATION HAS CHANGED",
];

/// How the last line of `ssh` begins when no key or method was accepted:
/// `<user>@<host>: Permission denied (publickey).` (an older OpenSSH leaves
/// out `<user>@<host>: `). The methods in parentheses tell it from a remote
/// command's own `<path>: Permission denied`.
const PERMISSION_FAILURE: &str = "Permission denied (";

/// Classify one cleaned OpenSSH stderr line.
pub(super) fn classify_ssh_line(line: &str) -> SshFailureKind {
    let msg = message(line);
    if HOST_KEY_FAILURES.iter().any(|text| msg.starts_with(text)) {
        SshFailureKind::HostKey
    } else if msg.starts_with(PERMISSION_FAILURE) {
        SshFailureKind::AuthRefused
    } else {
        SshFailureKind::Other
    }
}

/// What a [`RemoteError`] says of `ssh`'s line, and whether the link tries
/// again after it.
pub trait SshFailure {
    /// Whether the link tries again with backoff: a transient failure of SSH,
    /// of the forward, or of the answer may pass; host-key, auth-refusal,
    /// lock-busy, and owner-action failures stop immediately.
    fn retried(&self) -> bool;

    /// An [`RemoteError::SshFailed`] or [`RemoteError::ForwardFailed`]
    /// whose line begins, after any `<word>: ` lead, with one of
    /// [`HOST_KEY_FAILURES`].
    fn host_key_failure(&self) -> bool;

    /// An [`RemoteError::SshFailed`] or [`RemoteError::ForwardFailed`]
    /// whose line begins, after any `<word>: ` lead, with
    /// [`PERMISSION_FAILURE`].
    fn permission_failure(&self) -> bool;
}

impl SshFailure for RemoteError {
    fn retried(&self) -> bool {
        if self.host_key_failure() || self.permission_failure() {
            return false;
        }
        matches!(
            self,
            Self::SshFailed { .. }
                | Self::SshTimedOut
                | Self::NotAnswering { .. }
                | Self::ForwardFailed { .. }
                | Self::BadAnswer(_)
        )
    }

    fn host_key_failure(&self) -> bool {
        ssh_raw_line(self).is_some_and(|line| classify_ssh_line(line) == SshFailureKind::HostKey)
    }

    fn permission_failure(&self) -> bool {
        ssh_raw_line(self)
            .is_some_and(|line| classify_ssh_line(line) == SshFailureKind::AuthRefused)
    }
}

/// The raw error line `ssh` printed: of a call, or of the
/// port-forward, which signs in on a connection of its own.
fn ssh_raw_line(error: &RemoteError) -> Option<&str> {
    match error {
        RemoteError::SshFailed { last_line } | RemoteError::ForwardFailed { last_line } => {
            Some(last_line)
        }
        _ => None,
    }
}

/// The message of one of `ssh`'s lines: without the `@` and spaces of a
/// banner around it, and without one lead such as `ssh: `,
/// `dev@build.example: ` or `WARNING: ` (a word, then a colon and a space).
fn message(line: &str) -> &str {
    let line = line.trim_matches(|c: char| c == '@' || c.is_whitespace());
    match line.split_once(": ") {
        Some((lead, rest)) if !lead.is_empty() && !lead.contains(char::is_whitespace) => {
            rest.trim_start()
        }
        _ => line,
    }
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::daemon::DaemonVersion;

    use super::*;

    fn failed(line: &str) -> RemoteError {
        RemoteError::SshFailed {
            last_line: line.into(),
        }
    }

    // The lines below are the texts OpenSSH prints, quoted from its sources
    // and documentation, not from a run of ssh.

    #[test]
    fn a_host_key_failure_is_known_by_its_line() {
        for line in [
            "Host key verification failed.",
            "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @",
        ] {
            let e = failed(line);
            assert!(e.host_key_failure() && !e.permission_failure(), "{line}");
        }
    }

    #[test]
    fn a_permission_failure_is_known_by_its_line() {
        for line in [
            "dev@build.example: Permission denied (publickey).",
            "dev@build.example: Permission denied (publickey,password,keyboard-interactive).",
            "dev@[2001:db8::1]: Permission denied (publickey).",
            "Permission denied (publickey).",
        ] {
            let e = failed(line);
            assert!(e.permission_failure() && !e.host_key_failure(), "{line}");
        }
    }

    #[test]
    fn other_lines_are_neither() {
        for line in [
            "ssh: connect to host build.example port 22: Connection refused",
            "ssh: connect to host build.example port 22: Operation timed out",
            "ssh: Could not resolve hostname build.example: nodename nor servname provided, or not known",
            "Connection closed by 192.0.2.1 port 22",
            "kex_exchange_identification: read: Connection reset by peer",
            "/path/to/home/.smithagents/run: Permission denied",
            "sh: line 1: Permission denied (publickey): command not found",
            "the words Host key verification failed later in a line",
            "",
        ] {
            let e = failed(line);
            assert!(!e.host_key_failure() && !e.permission_failure(), "{line}");
        }
    }

    /// The port-forward signs in on a connection of its own: a key refused
    /// there, or a host key not known, is read as on any other SSH call. Its
    /// own failures are neither.
    #[test]
    fn a_refused_port_forward_is_read_as_a_refused_call() {
        let forward = |line: &str| RemoteError::ForwardFailed {
            last_line: line.into(),
        };
        assert!(forward("dev@build.example: Permission denied (publickey).").permission_failure());
        assert!(forward("Host key verification failed.").host_key_failure());
        for line in [
            "Could not request local forwarding.",
            "the port-forward's socket was answered by another user's program",
            "the temporary folder cannot be trusted: another user owns it or can write in it",
        ] {
            assert!(
                !forward(line).permission_failure() && !forward(line).host_key_failure(),
                "{line}"
            );
        }
    }

    #[test]
    fn transient_failures_are_retried_and_the_owners_are_not() {
        let v = DaemonVersion {
            version: "0.1.0".into(),
            protocol: 4,
            schema_hash: None,
        };
        for e in [
            failed("x"),
            RemoteError::SshTimedOut,
            RemoteError::NotAnswering { in_a_row: 3 },
            RemoteError::ForwardFailed {
                last_line: "x".into(),
            },
            RemoteError::BadAnswer("x".into()),
        ] {
            assert!(e.retried(), "{e:?}");
        }
        for e in [
            RemoteError::SshMissing,
            RemoteError::NoCheck,
            RemoteError::NotInstalled,
            RemoteError::Unusable,
            RemoteError::Older {
                running: v.clone(),
                needed: v.clone(),
            },
            RemoteError::Newer {
                running: v.clone(),
                needed: v,
            },
            RemoteError::DidNotStart {
                exit: Some(1),
                log: vec![],
            },
            RemoteError::PortInUse { port: 7443 },
            RemoteError::CopyFailed {
                last_line: "x".into(),
            },
            RemoteError::WrongBundle {
                folder: "/path/to/daemons/linux-x86_64".into(),
                got: None,
                needed: DaemonVersion::this_build(),
            },
            RemoteError::DidNotStop,
            RemoteError::NoTar,
            RemoteError::NoBundle {
                os: "linux".into(),
                arch: "x86_64".into(),
                folder: None,
            },
            RemoteError::BadBundle {
                path: "/path/to/daemons/linux-x86_64".into(),
                reason: "plugins/x: is a link or a special file".into(),
            },
            RemoteError::NotWritable,
            RemoteError::NoRoom {
                free: 120_000_000,
                needed: 148_000_000,
            },
            RemoteError::ForeignBin,
            RemoteError::StrayInBin {
                names: vec![".DS_Store".into()],
                count: 1,
            },
            RemoteError::CannotTellMounts,
            RemoteError::RunsWithoutProgram,
            RemoteError::DidNotAnswer,
            RemoteError::NoLocalRelay,
            RemoteError::RunsThere,
            RemoteError::OperationInProgress,
            RemoteError::NotRunning,
            failed("Host key verification failed."),
            failed("@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @"),
            failed("dev@build.example: Permission denied (publickey)."),
            RemoteError::ForwardFailed {
                last_line: "Host key verification failed.".into(),
            },
            RemoteError::ForwardFailed {
                last_line: "Permission denied (publickey).".into(),
            },
        ] {
            assert!(!e.retried(), "{e:?}");
        }
    }

    /// What a copy says can name a folder there or here: its `Display`, the
    /// text for logs, names none.
    #[test]
    fn a_copy_failure_logs_no_path() {
        for e in [
            RemoteError::CopyFailed {
                last_line: "mkdir: /path/to/home/.smithagents: Permission denied".into(),
            },
            RemoteError::WrongBundle {
                folder: "/path/to/daemons/linux-x86_64".into(),
                got: Some("/path/to/home: not a version".into()),
                needed: DaemonVersion::this_build(),
            },
        ] {
            let text = e.to_string();
            assert!(!text.contains("/path"), "{text}");
        }
    }

    /// What stops an install names, for logs, no folder of either machine
    /// and none of the other machine's words for its kind.
    #[test]
    fn what_stops_an_install_logs_no_path_and_no_kind_of_machine() {
        for e in [
            RemoteError::NoTar,
            RemoteError::NoBundle {
                os: "linux".into(),
                arch: "x86_64".into(),
                folder: Some("/path/to/daemons/linux-x86_64".into()),
            },
            RemoteError::BadBundle {
                path: "/path/to/daemons/linux-x86_64".into(),
                reason: "plugins/x: is a link or a special file".into(),
            },
            RemoteError::NotWritable,
            RemoteError::NoRoom {
                free: 120_000_000,
                needed: 148_000_000,
            },
            RemoteError::ForeignBin,
            RemoteError::StrayInBin {
                names: vec!["logged-entry".into()],
                count: 1,
            },
            RemoteError::CannotTellMounts,
            RemoteError::RunsWithoutProgram,
            RemoteError::DidNotAnswer,
            RemoteError::NoLocalRelay,
            RemoteError::RunsThere,
            RemoteError::OperationInProgress,
            RemoteError::NotRunning,
            failed("Host key verification failed."),
            failed("@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @"),
            failed("dev@build.example: Permission denied (publickey)."),
            RemoteError::ForwardFailed {
                last_line: "Host key verification failed.".into(),
            },
            RemoteError::ForwardFailed {
                last_line: "Permission denied (publickey).".into(),
            },
        ] {
            let text = e.to_string();
            for word in ["/path", "plugins", "linux", "x86_64", "logged-entry"] {
                assert!(!text.contains(word), "{word} in {text}");
            }
        }
    }
}
