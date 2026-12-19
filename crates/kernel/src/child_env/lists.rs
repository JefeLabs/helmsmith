//! The environment lists the plugin host and the daemon both give the
//! programs they start: the platform's variables forwarded when present, and
//! the pair that keeps mise from installing.

/// Platform desktop, keyring, and SSH agent IPC variables forwarded when present.
#[cfg(target_os = "macos")]
pub const PLATFORM_ENV_ALLOWLIST: &[&str] = &[
    "SSH_AUTH_SOCK",
    "__CF_USER_TEXT_ENCODING",
    "SECURITYSESSIONID",
];

/// Platform desktop, keyring, and SSH agent IPC variables forwarded when present.
#[cfg(all(unix, not(target_os = "macos")))]
pub const PLATFORM_ENV_ALLOWLIST: &[&str] = &[
    "DBUS_SESSION_BUS_ADDRESS",
    "GNOME_KEYRING_CONTROL",
    "SSH_AUTH_SOCK",
    "DISPLAY",
    "WAYLAND_DISPLAY",
];

/// Platform desktop, keyring, and SSH agent IPC variables forwarded when present.
#[cfg(not(unix))]
pub const PLATFORM_ENV_ALLOWLIST: &[&str] = &[];

/// What every program the host runs is given last, over every layer
/// (`set_command_env`), but an install's own `mise use`. A command found
/// through mise's shims is mise itself, and a shim whose pinned version is
/// not installed begins to install it whenever it is run, unless this
/// variable is `false`: so mise installs nothing but what a person asked
/// for.
pub const NO_AUTO_INSTALL: (&str, &str) = ("MISE_NOT_FOUND_AUTO_INSTALL", "false");
