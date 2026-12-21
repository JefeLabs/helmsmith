//! The address of a remote daemon's HTTPS listener, checked when it is
//! made. Where `ssh` goes and the daemon's home there are checked with the
//! contract's own values ([`Destination`](super::Destination),
//! [`RemoteHome`](super::RemoteHome)): a destination and its host part
//! never start with `-`; a home has no single quote, no backslash, no
//! exclamation mark and no line break.

use super::contract::{check_host, destination_char, InvalidRemote};

/// A host name or an IP address, where this computer connects for HTTPS:
/// 1 to 255 of a destination's characters but `@`, not starting with `-`.
/// Square brackets are permitted only around a valid IPv6 literal (with an
/// optional non-empty `%zone`).
pub fn parse_address(text: &str) -> Result<String, InvalidRemote> {
    check_host(text, |c| c != '@' && destination_char(c), 255)?;
    if text.contains('[') || text.contains(']') {
        let inner = text
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or(InvalidRemote::Characters)?;
        if inner.contains(['[', ']']) {
            return Err(InvalidRemote::Characters);
        }
        let (addr, scope) = match inner.split_once('%') {
            Some((a, s)) => (a, Some(s)),
            None => (inner, None),
        };
        addr.parse::<std::net::Ipv6Addr>()
            .map_err(|_| InvalidRemote::Characters)?;
        if let Some(s) = scope {
            if s.is_empty() || s.contains('%') {
                return Err(InvalidRemote::Characters);
            }
        }
    }
    Ok(text.to_owned())
}
