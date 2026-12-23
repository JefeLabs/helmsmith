//! The person's answer to the fetch question, the fetches it starts, a pack
//! repository's tags, and the sweep at the daemon's start.
//!
//! Nothing here writes outside `<home>/skill-packs`: the folder and each
//! pack's folder must be real folders, never links, and a checkout is made in
//! a `.fetch-*` folder of its pack's folder. No line of git's own reaches a
//! sentence or the log, since git quotes addresses and folders; the log gets
//! the pack's name and git's exit code only.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use helmsmith_kernel::git::{self, fetch_pinned, remote_tags, PinnedError, FILES_MAX, TAGS_WITHIN};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::skill_packs::{
    address_host, check_address, is_commit, is_pack_name, FetchAnswer, FetchSkillPacksRequest,
    PackTags, SkillPackPin, SkillPacks,
};

use crate::rows::{SkillPackRow, SkillPackRows};
use crate::{fetched_at_pin, SkillPacksError, SkillPacksService};

/// The start of every name a fetch or a tags read leaves while it runs.
const IN_PROGRESS: &str = ".fetch-";

impl SkillPacksService {
    /// Records the person's answer for the pins the question showed. For
    /// Fetch, each pin not ready is marked fetching and fetched afterwards,
    /// one at a time in the list's order; a pin already being fetched is not
    /// started again. Publishes `skill_packs_updated` and answers at once.
    ///
    /// # Errors
    ///
    /// [`SkillPacksError::NotApproved`] when a pin is not the list's now (its
    /// pack is gone, at another address or commit, or off), and nothing is
    /// recorded;
    /// [`SkillPacksError::Store`] when the answer cannot be stored.
    pub async fn answer(&self, req: FetchSkillPacksRequest) -> Result<SkillPacks, SkillPacksError> {
        let FetchSkillPacksRequest { answer, packs } = req;
        let to_fetch = {
            let _write = self.inner.writes.lock().await;
            let rows = self.known().rows.clone();
            let mut pins = Vec::with_capacity(packs.len());
            for asked in &packs {
                let found = rows.iter().find(|row| {
                    let pin = &row.choice.pin;
                    pin.pack == asked.pack
                        && pin.address == asked.address
                        && pin.commit == asked.commit
                        && row.choice.on
                });
                let Some(row) = found else {
                    return Err(SkillPacksError::NotApproved);
                };
                pins.push(row.choice.pin.clone());
            }
            self.inner.store.answer_skill_packs(&pins, answer).await?;
            let rows = self.inner.store.skill_pack_rows().await?;
            let mut to_fetch = Vec::new();
            if answer == FetchAnswer::Fetch {
                for pin in pins {
                    let fetched = rows
                        .iter()
                        .any(|row| row.choice.pin == pin && fetched_at_pin(row));
                    if !(fetched && self.is_folder(&pin.pack, &pin.commit)) {
                        to_fetch.push(pin);
                    }
                }
            }
            let mut known = self.known();
            known.rows = rows;
            to_fetch.retain(|pin| known.in_flight.insert(in_flight_key(pin)));
            to_fetch
        };
        self.inner.bus.publish(EventKind::SkillPacksUpdated {});
        if !to_fetch.is_empty() {
            let service = self.clone();
            // Carried, so a test's git program reaches the task too.
            self.inner.tasks.spawn(git::carried(async move {
                for pin in to_fetch {
                    service.fetch_and_record(&pin).await;
                }
            }));
        }
        Ok(self.list().await)
    }

    /// Fetches `pin`, then, if the list still holds that very pin, puts the
    /// checkout in place and records how it ended; else drops it.
    async fn fetch_and_record(&self, pin: &SkillPackPin) {
        let fetched = self.fetch_one(pin).await;
        let recorded = {
            let _write = self.inner.writes.lock().await;
            let recorded = self.record(pin, fetched).await;
            if let Ok(rows) = self.inner.store.skill_pack_rows().await {
                self.known().rows = rows;
            }
            recorded
        };
        self.known().in_flight.remove(&in_flight_key(pin));
        if recorded {
            self.inner.bus.publish(EventKind::SkillPacksUpdated {});
        }
    }

    /// Fetches `pin` into a new `.fetch-*` folder of its pack's folder and
    /// checks it: answers that folder, or the failure's sentence with the
    /// folder removed.
    async fn fetch_one(&self, pin: &SkillPackPin) -> Result<PathBuf, String> {
        let pack = &pin.pack;
        let dir = self.inner.paths.skill_packs_dir();
        let pack_dir = dir.join(pack);
        if real_folder(&dir, true).await.is_err() || real_folder(&pack_dir, false).await.is_err() {
            tracing::warn!(pack = %pack, "a skill pack's folder could not be made");
            return Err(not_kept(pack));
        }
        let checkout = pack_dir.join(format!("{IN_PROGRESS}{}", uuid::Uuid::new_v4()));
        let within = self.inner.fetch_within;
        let max_bytes = self.inner.max_bytes;
        if let Err(e) = fetch_pinned(
            &checkout,
            &pin.address,
            &pin.commit,
            self.inner.rule,
            within,
            max_bytes,
        )
        .await
        {
            let code = match &e {
                PinnedError::Git { code } => *code,
                _ => None,
            };
            tracing::warn!(pack = %pack, code, "a skill pack's fetch failed");
            return Err(fetch_failure(pin, &e, within, max_bytes));
        }
        let checked = {
            let checkout = checkout.clone();
            let pack = pack.clone();
            tokio::task::spawn_blocking(move || check_checkout(&checkout, &pack, max_bytes))
                .await
                .unwrap_or_else(|_| Err(not_kept(&pin.pack)))
        };
        match checked {
            Ok(()) => Ok(checkout),
            Err(sentence) => {
                remove_tree(&checkout).await;
                Err(sentence)
            }
        }
    }

    /// Under the writes' lock: drops `fetched` when the list no longer holds
    /// `pin` (its pack, commit and address), else renames a checkout into
    /// `<pack>/<commit>` and records the end. A copy already there is moved
    /// aside first, and removed only once the store has taken the end; when
    /// the store refuses it, the new copy goes and the old one is put back,
    /// so a turn using it keeps it. Answers whether it recorded.
    async fn record(&self, pin: &SkillPackPin, fetched: Result<PathBuf, String>) -> bool {
        let rows = self.inner.store.skill_pack_rows().await.unwrap_or_default();
        let still = rows.iter().any(|row| {
            let now = &row.choice.pin;
            now.pack == pin.pack && now.commit == pin.commit && now.address == pin.address
        });
        if !still {
            if let Ok(checkout) = &fetched {
                remove_tree(checkout).await;
            }
            return false;
        }
        let folder = self.folder(&pin.pack, &pin.commit);
        let mut aside = None;
        let end = match fetched {
            Ok(checkout) => match put_in_place(&checkout, &folder).await {
                Ok(old) => {
                    aside = old;
                    Ok(Utc::now())
                }
                Err(()) => {
                    remove_tree(&checkout).await;
                    Err(not_kept(&pin.pack))
                }
            },
            Err(sentence) => Err(sentence),
        };
        let fetched = end.is_ok();
        let taken = matches!(
            self.inner.store.end_skill_pack_fetch(pin, end).await,
            Ok(true)
        );
        if fetched && !taken {
            remove_entry(&folder).await;
            if let Some(old) = &aside {
                if tokio::fs::rename(old, &folder).await.is_err() {
                    tracing::warn!(pack = %pin.pack, "a skill pack's earlier copy could not be put back");
                }
            }
        }
        if let Some(old) = &aside {
            // Gone already when it was put back.
            remove_entry(old).await;
        }
        taken
    }

    /// The tags at `address` a pin can take, newest version first. git runs
    /// in a scratch folder of its own under `<home>/skill-packs`, removed
    /// afterwards.
    ///
    /// # Errors
    ///
    /// [`SkillPacksError::Invalid`] for a refused address, before git runs;
    /// [`SkillPacksError::TagsFailed`] with a sentence that names the host
    /// only when git fails or does not end in time.
    pub async fn tags(&self, address: &str) -> Result<PackTags, SkillPacksError> {
        check_address(address, self.inner.rule)
            .map_err(|refused| SkillPacksError::Invalid(refused.to_owned()))?;
        let host = host_of(address);
        let could_not = |why: &str| {
            SkillPacksError::TagsFailed(format!("Could not read the tags at {host} ({why})."))
        };
        let dir = self.inner.paths.skill_packs_dir();
        let scratch = dir.join(format!("{IN_PROGRESS}{}-tags", uuid::Uuid::new_v4()));
        if real_folder(&dir, true).await.is_err() || tokio::fs::create_dir(&scratch).await.is_err()
        {
            return Err(could_not("its folder could not be made"));
        }
        let read = remote_tags(&scratch, address, self.inner.rule, TAGS_WITHIN).await;
        remove_tree(&scratch).await;
        match read {
            Ok(tags) => Ok(PackTags { tags }),
            Err(PinnedError::Git { code: Some(code) }) => {
                Err(could_not(&format!("git exited with {code}")))
            }
            Err(PinnedError::TimedOut) => Err(SkillPacksError::TagsFailed(format!(
                "Reading the tags at {host} did not end within {}.",
                spoken(TAGS_WITHIN)
            ))),
            Err(_) => Err(could_not("git could not run")),
        }
    }
}

/// A pin as the fetches in flight are known by: its pack, commit and address.
pub(crate) fn in_flight_key(pin: &SkillPackPin) -> (String, String, String) {
    (pin.pack.clone(), pin.commit.clone(), pin.address.clone())
}

/// The host a sentence names for `address`: `this computer` for a
/// `file://` address.
fn host_of(address: &str) -> &str {
    address_host(address).unwrap_or("this computer")
}

/// The sentence of a fetch that failed.
fn fetch_failure(pin: &SkillPackPin, e: &PinnedError, within: Duration, max_bytes: u64) -> String {
    let pack = &pin.pack;
    let host = host_of(&pin.address);
    match e {
        PinnedError::Git { code: Some(code) } => {
            format!("Could not fetch {pack} from {host} (git exited with {code}).")
        }
        PinnedError::Git { code: None } | PinnedError::NotInstalled => {
            format!("Could not fetch {pack} from {host} (git could not run).")
        }
        PinnedError::TimedOut => {
            format!("Fetching {pack} did not end within {}.", spoken(within))
        }
        PinnedError::NotThatCommit => {
            let short = pin.commit.get(..12).unwrap_or(&pin.commit);
            format!("{pack} at {short} is not the commit asked for.")
        }
        PinnedError::HoldsLink => holds_link(pack),
        PinnedError::TooLarge => too_large(pack, max_bytes),
        PinnedError::TooManyFiles => {
            format!("{pack} holds more than {FILES_MAX} files and folders.")
        }
        PinnedError::PathTooLong => format!("{pack} holds a path too deep or too long."),
        PinnedError::Refused(_) => format!("Could not fetch {pack}: its pin was refused."),
    }
}

fn holds_link(pack: &str) -> String {
    format!("{pack} holds a link, which a skill pack may not.")
}

fn too_large(pack: &str, max_bytes: u64) -> String {
    format!("{pack} is larger than {}.", spoken_bytes(max_bytes))
}

fn not_kept(pack: &str) -> String {
    format!("Could not keep the fetched copy of {pack}.")
}

/// `within` as a sentence says it: whole minutes, else seconds (at least 1).
fn spoken(within: Duration) -> String {
    let secs = within.as_secs();
    let plural = |n: u64, unit: &str| {
        if n == 1 {
            format!("1 {unit}")
        } else {
            format!("{n} {unit}s")
        }
    };
    if secs >= 60 && secs.is_multiple_of(60) {
        plural(secs / 60, "minute")
    } else {
        plural(secs.max(1), "second")
    }
}

/// A size limit as a sentence says it: in MiB when it is whole MiB, else in
/// KiB.
fn spoken_bytes(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MiB", bytes / MIB)
    } else {
        format!("{} KiB", bytes.div_ceil(1024))
    }
}

/// The most of a plugin manifest that is read; a longer one is not a
/// manifest a pack may have.
const MANIFEST_MAX: u64 = 64 * 1024;

/// Checks a checkout before it is put in place, in this order: no link
/// anywhere in it (no link is followed), at most `max_bytes` with its `.git`,
/// and then a plugin manifest at its top, read up to [`MANIFEST_MAX`], that
/// names `pack`. Then removes its `.git`.
fn check_checkout(checkout: &Path, pack: &str, max_bytes: u64) -> Result<(), String> {
    let mut bytes = 0_u64;
    if !walk(checkout, &mut bytes) {
        return Err(holds_link(pack));
    }
    if bytes > max_bytes {
        return Err(too_large(pack, max_bytes));
    }
    let manifest = checkout.join(".claude-plugin").join("plugin.json");
    let named = read_at_most(&manifest, MANIFEST_MAX)
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .is_some_and(|value| value.get("name").and_then(|n| n.as_str()) == Some(pack));
    if !named {
        return Err(format!(
            "No plugin named {pack} at the top of its repository."
        ));
    }
    std::fs::remove_dir_all(checkout.join(".git")).map_err(|_| not_kept(pack))
}

/// Whether the fetched pack at `folder` declares an MCP or an LSP server: a
/// `.mcp.json` or `.lsp.json` at its top, or `mcpServers` or `lspServers` in
/// its manifest. A manifest that cannot be read, or is not an object,
/// counts as declaring one.
pub(crate) fn declares_servers(folder: &Path) -> bool {
    let beside = [".mcp.json", ".lsp.json"]
        .iter()
        .any(|name| std::fs::symlink_metadata(folder.join(name)).is_ok());
    if beside {
        return true;
    }
    let manifest = folder.join(".claude-plugin").join("plugin.json");
    match read_at_most(&manifest, MANIFEST_MAX)
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
    {
        Some(serde_json::Value::Object(fields)) => {
            fields.contains_key("mcpServers") || fields.contains_key("lspServers")
        }
        _ => true,
    }
}

/// The whole of `file` when it holds at most `max` bytes; `None` when it is
/// longer or cannot be read.
pub(crate) fn read_at_most(file: &Path, max: u64) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut text = Vec::new();
    std::fs::File::open(file)
        .ok()?
        .take(max + 1)
        .read_to_end(&mut text)
        .ok()?;
    (text.len() as u64 <= max).then_some(text)
}

/// Adds the size of every file under `folder` to `bytes`; false at the first
/// link (or an entry that cannot be read), which is never followed.
fn walk(folder: &Path, bytes: &mut u64) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            return false;
        };
        if meta.is_symlink() {
            return false;
        }
        if meta.is_dir() {
            if !walk(&entry.path(), bytes) {
                return false;
            }
        } else {
            *bytes = bytes.saturating_add(meta.len());
        }
    }
    true
}

/// Makes `folder` when it is not there (with its parents when `with_parents`)
/// and checks that it is a real folder, not a link.
async fn real_folder(folder: &Path, with_parents: bool) -> std::io::Result<()> {
    match tokio::fs::symlink_metadata(folder).await {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(std::io::Error::other("not a folder")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if with_parents {
                tokio::fs::create_dir_all(folder).await?;
            } else {
                tokio::fs::create_dir(folder).await?;
            }
            match tokio::fs::symlink_metadata(folder).await {
                Ok(meta) if meta.is_dir() => Ok(()),
                _ => Err(std::io::Error::other("not a folder")),
            }
        }
        Err(e) => Err(e),
    }
}

/// Renames `checkout` to `folder`, first moving what is at `folder` aside
/// to a `.fetch-*-old` name beside it; answers that name, if anything was
/// moved. On a failure, what was moved is put back.
async fn put_in_place(checkout: &Path, folder: &Path) -> Result<Option<PathBuf>, ()> {
    let Some(pack_dir) = folder.parent() else {
        return Err(());
    };
    let aside = if tokio::fs::symlink_metadata(folder).await.is_ok() {
        let old = pack_dir.join(format!("{IN_PROGRESS}{}-old", uuid::Uuid::new_v4()));
        tokio::fs::rename(folder, &old).await.map_err(|_| ())?;
        Some(old)
    } else {
        None
    };
    if tokio::fs::rename(checkout, folder).await.is_err() {
        if let Some(old) = &aside {
            let _ = tokio::fs::rename(old, folder).await;
        }
        return Err(());
    }
    Ok(aside)
}

/// Removes a folder the service made, with what is in it. A link in it is
/// removed as a link.
async fn remove_tree(folder: &Path) {
    if let Err(e) = tokio::fs::remove_dir_all(folder).await {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!("a skill pack's leftover folder could not be removed");
        }
    }
}

/// Removes whatever is at `path`: a link or a file as itself, a folder with
/// what is in it.
async fn remove_entry(path: &Path) {
    match tokio::fs::symlink_metadata(path).await {
        Ok(meta) if meta.is_dir() => remove_tree(path).await,
        Ok(_) => {
            let _ = tokio::fs::remove_file(path).await;
        }
        Err(_) => {}
    }
}

/// [`remove_entry`] at the daemon's start.
fn remove_entry_now(path: &Path) {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            if std::fs::remove_dir_all(path).is_err() {
                tracing::warn!("a skill pack's leftover folder could not be removed");
            }
        }
        Ok(_) => {
            let _ = std::fs::remove_file(path);
        }
        Err(_) => {}
    }
}

/// At the daemon's start, in `dir` (`<home>/skill-packs`): removes every
/// `.fetch-*` entry, every `<pack>/<commit>` folder no row names, and every
/// pack folder left empty. It touches only names that are pack names, commit
/// ids or `.fetch-*`, reads with `symlink_metadata` only, and removes a link
/// as a link, never reading what is behind it.
pub(crate) fn sweep(dir: &Path, rows: &[SkillPackRow]) {
    if !std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(IN_PROGRESS) {
            remove_entry_now(&entry.path());
        } else if is_pack_name(name) {
            sweep_pack(&entry.path(), name, rows);
        }
    }
}

/// [`sweep`] inside one pack's folder.
fn sweep_pack(folder: &Path, pack: &str, rows: &[SkillPackRow]) {
    let Ok(meta) = std::fs::symlink_metadata(folder) else {
        return;
    };
    if meta.is_symlink() {
        let _ = std::fs::remove_file(folder);
        return;
    }
    if !meta.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let named = rows
            .iter()
            .any(|row| row.choice.pin.pack == pack && row.choice.pin.commit == name);
        let is_link = std::fs::symlink_metadata(entry.path()).is_ok_and(|m| m.is_symlink());
        if name.starts_with(IN_PROGRESS) || (is_commit(name) && (is_link || !named)) {
            remove_entry_now(&entry.path());
        }
    }
    if std::fs::read_dir(folder).is_ok_and(|mut left| left.next().is_none()) {
        let _ = std::fs::remove_dir(folder);
    }
}

#[cfg(test)]
mod tests;
