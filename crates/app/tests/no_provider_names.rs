//! The desktop side's host code names no provider: a provider's work lives in its plugin.
//! The daemon side's files are checked by `crates/server/tests/no_provider_names.rs`.

/// The files this test reads, from the repository's folder.
const FILES: &[&str] = &[
    "crates/client/src/api/hosts.rs",
    "crates/app/src/hosts_vm.rs",
    "crates/app/src/link/hosts.rs",
    "crates/app/src/pull_request_vm.rs",
    "crates/app/src/views/hosts_watch.rs",
    "crates/app/src/views/pull_request_form.rs",
    "crates/app/src/views/record_pane/clone.rs",
    "crates/app/tests/common/hosts.rs",
    "crates/app/tests/common/steps.rs",
    "crates/app/tests/hosts_log.rs",
    "crates/app/tests/hosts_vm.rs",
    "crates/app/tests/hosts_watch.rs",
    "crates/app/tests/pull_request_form.rs",
    "crates/app/tests/pull_request_vm.rs",
    "crates/app/tests/record_clone.rs",
    "crates/app/tests/settings_clone.rs",
];

/// The words of `text` that name a provider: split on what is not a letter or a digit,
/// each word in lower case, `gh` or `glab`, or one holding `github`, `gitlab`, `bitbucket`
/// or `gitea`.
fn provider_words(text: &str) -> Vec<String> {
    const NAMES: [&str; 4] = ["github", "gitlab", "bitbucket", "gitea"];
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w == "gh" || w == "glab" || NAMES.iter().any(|n| w.contains(n)))
        .collect()
}

/// The provider words of one file's `text`; a file with nothing in it is a failure, since
/// an emptied file would pass every word check.
fn words_of_file(file: &str, text: &str) -> Vec<String> {
    assert!(!text.trim().is_empty(), "{file} is empty");
    provider_words(text)
}

#[test]
fn the_word_check_finds_what_it_must() {
    assert_eq!(provider_words("runs gh pr create"), ["gh"]);
    assert_eq!(
        provider_words("GitHub.com and api.github.com"),
        ["github", "github"]
    );
    assert_eq!(provider_words("glab mr create"), ["glab"]);
    assert_eq!(
        provider_words("GitLab and Bitbucket"),
        ["gitlab", "bitbucket"]
    );
    assert_eq!(provider_words("a gitea host"), ["gitea"]);
    assert!(provider_words("through enough high ghost").is_empty());
}

#[test]
#[should_panic(expected = "a.rs is empty")]
fn an_empty_file_fails_the_check() {
    words_of_file("a.rs", " \n\t\n");
}

#[test]
fn the_host_code_names_no_provider() {
    let root = smithagents_test_support::repo_root();
    for file in FILES {
        let text =
            std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(words_of_file(file, &text), Vec::<String>::new(), "{file}");
    }
}
