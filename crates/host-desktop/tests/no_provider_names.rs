//! The whole-app tests of the desktop side's host code name no provider: a
//! provider's work lives in its plugin. The app's own files are checked by
//! `host_code_names_no_provider.rs`, beside it.

/// The files this test reads, from the repository's folder.
const FILES: &[&str] = &[
    "crates/host-desktop/tests/common/hosts.rs",
    "crates/host-desktop/tests/common/steps.rs",
    "crates/host-desktop/tests/hosts_log.rs",
    "crates/host-desktop/tests/hosts_vm.rs",
    "crates/host-desktop/tests/hosts_watch.rs",
    "crates/host-desktop/tests/pull_request_form.rs",
    "crates/host-desktop/tests/pull_request_vm.rs",
    "crates/host-desktop/tests/record_clone.rs",
    "crates/host-desktop/tests/settings_clone.rs",
];

#[test]
fn the_host_code_names_no_provider() {
    helmsmith_test_support::no_provider_named_in(FILES);
}
