//! What the app asks the operating system to show as a notification.

/// One notification as the app asks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsNotice {
    pub tag: String,
    pub title: String,
    pub body: String,
}
