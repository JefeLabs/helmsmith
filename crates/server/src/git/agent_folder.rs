use std::collections::HashSet;

use super::*;

/// The names among `names`, entries of `folder`, that git ignores there: `git check-ignore -z
/// --stdin`, run in `folder` with the names NUL-separated on its input, so the rules of the
/// repository `folder` is in apply (a nested repository's own inside it). A tracked entry is
/// never ignored. It takes no lock and writes no index (`GIT_OPTIONAL_LOCKS=0`), so the
/// agent's own git can run in the same folder meanwhile. No git runs for no names.
///
/// # Errors
///
/// `TimedOut` past [`local_timeout`]; `NotInstalled` when git cannot be started; `Failed`
/// when git fails (what it printed is not kept); `Io` when it cannot be run.
pub async fn ignored_names(folder: &Path, names: &[String]) -> Result<HashSet<String>, GitError> {
    if names.is_empty() {
        return Ok(HashSet::new());
    }
    // Each name after `./`, so one that starts with `:` is never read as pathspec magic.
    // `check-ignore` refuses all magic, so every setting that asks for it is taken out:
    // `GIT_LITERAL_PATHSPECS`, and the glob, noglob and icase ones the daemon may inherit.
    // Without literal magic, git first matches each name against the index as a pattern to
    // tell whether it is tracked: a name holding `*`, `?` or `[` can match a tracked path,
    // and an ignored file with such a name is then listed. That only ever shows more.
    let mut input = Vec::new();
    for name in names {
        input.extend_from_slice(b"./");
        input.extend_from_slice(name.as_bytes());
        input.push(0);
    }
    let mut cmd = isolated_command(folder, &["check-ignore", "-z", "--stdin"]);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env_remove("GIT_LITERAL_PATHSPECS")
        .env_remove("GIT_GLOB_PATHSPECS")
        .env_remove("GIT_NOGLOB_PATHSPECS")
        .env_remove("GIT_ICASE_PATHSPECS");
    let ran = run(cmd, local_timeout(), Some(&input), OUTPUT_MAX)
        .await
        .map_err(missing_program)?;
    match ran.status.code() {
        // Each ignored name as it was given, `./` first, ended by NUL.
        Some(0) => Ok(ran
            .stdout
            .split(|b| *b == 0)
            .filter_map(|given| given.strip_prefix(b"./"))
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect()),
        // None of them is ignored.
        Some(1) => Ok(HashSet::new()),
        status => Err(GitError::Failed { status }),
    }
}
