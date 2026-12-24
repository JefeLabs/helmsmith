//! The rules of a set of working copies: which repositories a unit of work
//! takes and in what order, each copy's folder name, the branch an intent's
//! copies share, and which starts make a set. Pure: no store, no disk, no
//! git.

pub mod deny;
pub mod refusal;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use helmsmith_protocol::agent::{Agent, Isolation, Repo, BRANCH_SUFFIX_HEX, MAX_SET_COPIES};
use helmsmith_protocol::ids::{IntentId, RepoId};
use helmsmith_protocol::intent::name_text;
use helmsmith_protocol::sandbox::SandboxKind;

pub use refusal::{
    boxed_branch_refused, boxed_unit_refused, branch_checked_out, branch_taken, copy_failed,
    in_the_way, ref_storage_refused, sandbox_copy_name_refused, sandbox_over_host_copies, stopping,
    unusable, worktree_config_refused, SetCode, SetRefusal, UnitKind, Unusable,
};

use helmsmith_kernel::git;
use helmsmith_kernel::paths::repo_folder_name;

/// How many hex digits of its repository's id a copy's name takes when
/// another repository of the set has its name.
const NAME_SUFFIX_HEX: usize = 8;

/// One repository of a set, in its order.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub repo: Repo,
    /// The unit's own repository: the intent's, or the one a session was
    /// made for.
    pub primary: bool,
    /// The runtime's META repository.
    pub meta: bool,
}

/// The members of a set as they are gathered, in order, each repository
/// once: a repository met again keeps its first place.
struct Gathered {
    meta: Option<RepoId>,
    seen: HashSet<RepoId>,
    members: Vec<Member>,
}

impl Gathered {
    fn new(meta: Option<RepoId>) -> Gathered {
        Gathered {
            meta,
            seen: HashSet::new(),
            members: Vec::new(),
        }
    }

    fn push(&mut self, repo: Repo, primary: bool) {
        if self.seen.insert(repo.id) {
            let meta = self.meta == Some(repo.id);
            self.members.push(Member {
                repo,
                primary,
                meta,
            });
        }
    }
}

/// An intent's set: the primary, then `more` in their order, then META, each
/// once. A repository named twice keeps its first place, so META named among
/// `more` stays there, and META as the primary is the primary.
#[must_use]
pub fn intent_members(primary: Repo, more: Vec<Repo>, meta: Option<Repo>) -> Vec<Member> {
    let mut set = Gathered::new(meta.as_ref().map(|m| m.id));
    set.push(primary, true);
    for repo in more {
        set.push(repo, false);
    }
    if let Some(meta) = meta {
        set.push(meta, false);
    }
    set.members
}

/// A session's set from the runtime's usable repositories (with source
/// control, and their folder there) in the order they were added, and how
/// many were left out past [`MAX_SET_COPIES`]: the primary, then the rest in
/// their order, META among them. Past that many, the primary, META, then the
/// first of the rest.
#[must_use]
pub fn session_members(
    primary: Repo,
    usable: Vec<Repo>,
    meta: Option<RepoId>,
) -> (Vec<Member>, usize) {
    let mut set = Gathered::new(meta);
    set.push(primary, true);
    for repo in usable {
        set.push(repo, false);
    }
    let mut members = set.members;
    let left = members.len().saturating_sub(MAX_SET_COPIES);
    if left > 0 {
        // META comes up behind the primary, so those left out are the last
        // of the rest.
        if let Some(at) = members.iter().position(|m| m.meta && !m.primary) {
            let meta = members.remove(at);
            members.insert(1, meta);
        }
        members.truncate(MAX_SET_COPIES);
    }
    (members, left)
}

/// Each member's copy name, in order. A name a row of the unit already gives
/// the repository (`stored`) is kept, and never changes. Else the repository
/// folder's last name ("repo" when its path has none) as a prompt can write
/// it ([`written_folder`]), with `-<first 8 hex of its id>` when a member
/// added earlier (by `created_at`, then by id) has that name, or a stored name
/// is it, or it is `.artifacts` or `.references` (the unit's own folders),
/// compared without case: two such folders are one on a disk that ignores
/// case.
#[must_use]
pub fn copy_names(members: &[Member], stored: &HashMap<RepoId, String>) -> Vec<String> {
    // The unit's own folders beside the copies are never a copy's name.
    let reserved = [crate::ARTIFACTS_FOLDER, crate::REFERENCES_FOLDER].map(str::to_lowercase);
    let taken: HashSet<String> = stored
        .values()
        .map(|name| name.to_lowercase())
        .chain(reserved)
        .collect();
    let folders: Vec<String> = members.iter().map(|m| written_folder(&m.repo)).collect();
    members
        .iter()
        .zip(&folders)
        .map(|(member, folder)| {
            if let Some(name) = stored.get(&member.repo.id) {
                return name.clone();
            }
            let alike = folder.to_lowercase();
            let earlier_has_it = members.iter().zip(&folders).any(|(other, name)| {
                added_before(&other.repo, &member.repo) && name.to_lowercase() == alike
            });
            if earlier_has_it || taken.contains(&alike) {
                format!("{folder}-{}", id_hex(member.repo.id))
            } else {
                folder.clone()
            }
        })
        .collect()
}

/// `repo`'s folder name as a copy is named: its last name, or `repo-<first 8
/// hex of its id>` when a prompt would write that name otherwise
/// ([`name_text`]: a hidden character, white space
/// other than one plain space between words, a backtick, a name past the
/// length a prompt writes), so the folder an agent is told of is the folder
/// on disk.
fn written_folder(repo: &Repo) -> String {
    let folder = repo_folder_name(&repo.path);
    if name_text(&folder) == folder {
        folder
    } else {
        format!("repo-{}", id_hex(repo.id))
    }
}

/// The first [`NAME_SUFFIX_HEX`] hex digits of `id`.
fn id_hex(id: RepoId) -> String {
    let hex = id.0.simple().to_string();
    hex[..NAME_SUFFIX_HEX].to_owned()
}

/// Whether `a` was added before `b`: by `created_at`, then by id.
fn added_before(a: &Repo, b: &Repo) -> bool {
    (a.created_at, a.id) < (b.created_at, b.id)
}

/// The branch an intent's copies share: `intent/<slug>`, or
/// `intent/<slug>-<first 6 hex of the intent's id>` when `taken` (a
/// repository of the set has the first, or an agent of one of them holds
/// it).
#[must_use]
pub fn unit_branch(slug: &str, id: IntentId, taken: bool) -> String {
    let branch = git::branch_name_for_intent(slug);
    if !taken {
        return branch;
    }
    let hex = id.0.simple().to_string();
    format!("{branch}-{}", &hex[..BRANCH_SUFFIX_HEX])
}

/// Whether a start of this kind makes a set: a primary with source control,
/// in a worktree, with no sandbox or in Strands Box (the set on this computer,
/// the box's project its folder) or in Docker Sandboxes (the set cloned in its
/// sandbox). Any other start makes none.
#[must_use]
pub fn gets_set(
    primary_has_source_control: bool,
    isolation: Isolation,
    sandbox: Option<SandboxKind>,
) -> bool {
    primary_has_source_control
        && isolation == Isolation::Worktree
        && matches!(
            sandbox,
            None | Some(SandboxKind::DockerSandboxes | SandboxKind::StrandsBox)
        )
}

/// The branch of an intent's unit whose agent is a Strands Box one, so its tool can be given
/// the branch's own folder: [`unit_branch`]'s `intent/<slug>` with the first 8 hex digits
/// of the intent's id as the folder after `intent/`: `intent/<8 hex>/<slug>`.
#[must_use]
pub fn boxed_unit_branch(slug: &str, id: IntentId) -> String {
    let hex = id.0.simple().to_string();
    format!("intent/{}/{slug}", &hex[..8])
}

/// Where a host turn of `agent` runs, and the folders it is given beside it: with
/// `start_copy`, `worktree_path/<start_copy>` and every other folder of `copy_folders()` in
/// the set's order; without, `worktree_path` and none.
#[must_use]
pub fn turn_folders(agent: &Agent, start_copy: Option<&str>) -> (PathBuf, Vec<PathBuf>) {
    let Some(start_copy) = start_copy else {
        return (agent.worktree_path.clone(), Vec::new());
    };
    let start = agent.worktree_path.join(start_copy);
    let others = agent
        .copy_folders()
        .into_iter()
        .filter(|folder| *folder != start)
        .collect();
    (start, others)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use chrono::{DateTime, TimeDelta, TimeZone, Utc};
    use helmsmith_protocol::agent::SourceControl;
    use uuid::Uuid;

    use super::*;
    use helmsmith_kernel::paths::UnitKey;

    /// A repository with source control at the made-up `path`, added
    /// `minute` minutes into the day.
    fn repo(path: &str, minute: i64) -> Repo {
        repo_with(RepoId::new(), path, added(minute))
    }

    fn repo_with(id: RepoId, path: &str, created_at: DateTime<Utc>) -> Repo {
        Repo {
            id,
            path: PathBuf::from(path),
            source_control: Some(SourceControl::Git {
                default_branch: "main".to_owned(),
            }),
            created_at,
        }
    }

    fn added(minute: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 14, 9, 0, 0).unwrap() + TimeDelta::minutes(minute)
    }

    /// `n` repositories, added in this order.
    fn repos(n: i64) -> Vec<Repo> {
        (0..n)
            .map(|i| repo(&format!("/path/to/repo-{i}"), i))
            .collect()
    }

    fn shop() -> (Repo, Repo, Repo) {
        (
            repo("/path/to/shop-web", 0),
            repo("/path/to/shop-api", 1),
            repo("/path/to/shop-meta", 2),
        )
    }

    fn ids(m: &[Member]) -> Vec<RepoId> {
        m.iter().map(|m| m.repo.id).collect()
    }

    fn hex8(id: RepoId) -> String {
        id.0.simple().to_string()[..8].to_owned()
    }

    #[test]
    fn an_intent_s_set_is_the_primary_then_its_choice_then_meta_each_once() {
        let (web, api, meta) = shop();
        let m = intent_members(
            web.clone(),
            vec![api.clone(), meta.clone(), api.clone()],
            Some(meta.clone()),
        );
        assert_eq!(ids(&m), [web.id, api.id, meta.id]);
        assert!(m[0].primary && m[2].meta);
        assert!(!m[1].primary && !m[1].meta && !m[2].primary && !m[0].meta);
    }

    #[test]
    fn meta_as_the_primary_is_there_once_and_is_the_primary() {
        let (web, _, meta) = shop();
        let m = intent_members(meta.clone(), vec![web.clone()], Some(meta.clone()));
        assert_eq!(ids(&m), [meta.id, web.id]);
        assert!(m[0].primary && m[0].meta && !m[1].meta);
    }

    #[test]
    fn meta_named_in_the_intent_s_list_keeps_its_place_there() {
        let (web, api, meta) = shop();
        let m = intent_members(
            web.clone(),
            vec![meta.clone(), api.clone()],
            Some(meta.clone()),
        );
        assert_eq!(ids(&m), [web.id, meta.id, api.id]);
        assert!(m[1].meta && !m[2].meta);
    }

    #[test]
    fn an_intent_with_no_meta_has_none() {
        let (web, api, _) = shop();
        let m = intent_members(web.clone(), vec![api.clone()], None);
        assert_eq!(ids(&m), [web.id, api.id]);
        assert!(m.iter().all(|m| !m.meta));
    }

    #[test]
    fn a_session_takes_every_usable_repository_in_the_order_added() {
        let (web, api, meta) = shop();
        let (m, left) = session_members(
            api.clone(),
            vec![web.clone(), api.clone(), meta.clone()],
            Some(meta.id),
        );
        assert_eq!(ids(&m), [api.id, web.id, meta.id]);
        assert_eq!(left, 0);
        assert!(m[0].primary && !m[1].primary && m[2].meta);
    }

    #[test]
    fn a_session_past_32_keeps_the_primary_and_meta_first_and_says_how_many_were_left() {
        let r = repos(40); // made-up paths, added in this order; META is r[39]
        let (m, left) = session_members(r[5].clone(), r.clone(), Some(r[39].id));
        assert_eq!(m.len(), 32);
        assert_eq!((m[0].repo.id, m[1].repo.id), (r[5].id, r[39].id));
        assert_eq!(left, 8);
        assert!(m[0].primary && m[1].meta);
        // Then the first of the rest, in the order they were added.
        let rest: Vec<RepoId> = r[..31]
            .iter()
            .map(|r| r.id)
            .filter(|id| *id != r[5].id)
            .collect();
        assert_eq!(ids(&m[2..]), rest);
    }

    #[test]
    fn a_session_of_32_keeps_the_order_added() {
        // META is the last of the 32, so it would move were the rule to move it at 32.
        let r = repos(32);
        let (m, left) = session_members(r[5].clone(), r.clone(), Some(r[31].id));
        let mut expected = vec![r[5].id];
        expected.extend(r.iter().map(|r| r.id).filter(|id| *id != r[5].id));
        assert_eq!(ids(&m), expected);
        assert_eq!(left, 0);
        assert!(m[31].meta);
    }

    #[test]
    fn a_session_s_meta_is_there_once_and_only_when_usable() {
        let (web, api, meta) = shop();
        let (m, left) =
            session_members(meta.clone(), vec![web.clone(), meta.clone()], Some(meta.id));
        assert_eq!((ids(&m), left), (vec![meta.id, web.id], 0));
        assert!(m[0].primary && m[0].meta && !m[1].meta);
        // META's folder is gone, so it is not among the usable ones.
        let (m, left) = session_members(api.clone(), vec![web.clone(), api.clone()], Some(meta.id));
        assert_eq!((ids(&m), left), (vec![api.id, web.id], 0));
        assert!(m.iter().all(|m| !m.meta));
    }

    #[test]
    fn two_folders_named_alike_without_case_keep_the_earlier_bare() {
        // "/path/to/a/Shop-Web" added first, "/path/to/b/shop-web" later.
        let earlier = repo("/path/to/a/Shop-Web", 0);
        let later = repo("/path/to/b/shop-web", 1);
        let m = intent_members(earlier.clone(), vec![later.clone()], None);
        assert_eq!(
            copy_names(&m, &HashMap::new()),
            [
                "Shop-Web".to_owned(),
                format!("shop-web-{}", hex8(later.id))
            ]
        );
        // The later one takes the suffix where it is the primary too.
        let m = intent_members(later.clone(), vec![earlier.clone()], None);
        assert_eq!(
            copy_names(&m, &HashMap::new()),
            [
                format!("shop-web-{}", hex8(later.id)),
                "Shop-Web".to_owned()
            ]
        );
    }

    #[test]
    fn a_folder_named_like_a_reserved_folder_gets_a_suffix() {
        let refs = repo("/path/to/a/.References", 0);
        let arts = repo("/path/to/b/.artifacts", 1);
        let web = repo("/path/to/c/shop-web", 2);
        let m = intent_members(web.clone(), vec![refs.clone(), arts.clone()], None);
        assert_eq!(
            copy_names(&m, &HashMap::new()),
            [
                "shop-web".to_owned(),
                format!(".References-{}", hex8(refs.id)),
                format!(".artifacts-{}", hex8(arts.id)),
            ]
        );
    }

    #[test]
    fn two_added_at_once_are_told_apart_by_id() {
        let at = added(0);
        let first = repo_with(RepoId(Uuid::from_u128(1)), "/path/to/a/shop-web", at);
        let second = repo_with(RepoId(Uuid::from_u128(2)), "/path/to/b/shop-web", at);
        let m = intent_members(second.clone(), vec![first.clone()], None);
        assert_eq!(
            copy_names(&m, &HashMap::new()),
            [
                format!("shop-web-{}", hex8(second.id)),
                "shop-web".to_owned()
            ]
        );
    }

    #[test]
    fn a_stored_name_is_kept_and_a_new_name_passes_it() {
        // "/path/to/a/shop-web" added first, "/path/to/b/shop-web" later; the
        // unit already has a copy of the later one named "shop-web".
        let earlier = repo("/path/to/a/shop-web", 0);
        let later = repo("/path/to/b/shop-web", 1);
        let stored = HashMap::from([(later.id, "shop-web".to_string())]);
        let m = intent_members(earlier.clone(), vec![later.clone()], None);
        assert_eq!(
            copy_names(&m, &stored),
            [
                format!("shop-web-{}", hex8(earlier.id)),
                "shop-web".to_string()
            ]
        );
    }

    #[test]
    fn a_name_a_copy_outside_the_set_holds_is_passed() {
        // The unit keeps a copy of a repository the set no longer names.
        let (web, api, _) = shop();
        let outside = repo("/path/to/old/Shop-Web", 3);
        let stored = HashMap::from([(outside.id, "Shop-Web".to_string())]);
        let m = intent_members(web.clone(), vec![api.clone()], None);
        assert_eq!(
            copy_names(&m, &stored),
            [format!("shop-web-{}", hex8(web.id)), "shop-api".to_string()]
        );
    }

    #[test]
    fn a_folder_name_a_prompt_would_write_otherwise_takes_a_plain_name() {
        // Each changed by `name_text`: a backtick, a tab, a joiner, a variation selector, a
        // no-break space, a second line, and a name past the length a prompt writes.
        let long = "a".repeat(121);
        let odd = [
            "shop`web",
            "shop\tweb",
            "shop\u{200c}web",
            "shop\u{200d}web",
            "shop\u{fe0f}web",
            "shop\u{a0}web",
            "shop\nweb",
            long.as_str(),
        ];
        for (minute, folder) in (0_i64..).zip(odd) {
            let primary = repo(&format!("/path/to/{folder}"), minute);
            let m = intent_members(primary.clone(), Vec::new(), None);
            assert_eq!(
                copy_names(&m, &HashMap::new()),
                [format!("repo-{}", hex8(primary.id))],
                "{folder:?}"
            );
        }
        // An ordinary name is kept as it is.
        let (web, _, _) = shop();
        let m = intent_members(web, Vec::new(), None);
        assert_eq!(copy_names(&m, &HashMap::new()), ["shop-web"]);
    }

    #[test]
    fn clashes_are_found_on_the_names_as_written() {
        // A folder whose plain name is another folder's name as it is written.
        let odd = repo("/path/to/shop`web", 1);
        let plain = format!("repo-{}", hex8(odd.id));
        let earlier = repo(&format!("/path/to/a/{}", plain.to_uppercase()), 0);
        let m = intent_members(odd.clone(), vec![earlier.clone()], None);
        assert_eq!(
            copy_names(&m, &HashMap::new()),
            [format!("{plain}-{}", hex8(odd.id)), plain.to_uppercase()]
        );
        // A stored name is kept as it was written, whatever the folder's name is now.
        let stored = HashMap::from([(odd.id, "shop'web".to_owned())]);
        let m = intent_members(odd.clone(), Vec::new(), None);
        assert_eq!(copy_names(&m, &stored), ["shop'web"]);
    }

    #[test]
    fn a_path_with_no_last_name_is_repo() {
        assert_eq!(repo_folder_name(Path::new("/")), "repo");
    }

    #[test]
    fn the_unit_branch_takes_six_hex_of_the_intent_when_taken() {
        let id = IntentId::new();
        assert_eq!(unit_branch("fix-login", id, false), "intent/fix-login");
        assert_eq!(
            unit_branch("fix-login", id, true),
            format!("intent/fix-login-{}", &id.0.simple().to_string()[..6])
        );
        assert!(!unit_branch("fix-login", id, true).contains("--"));
    }

    #[test]
    fn a_docker_sandboxes_worktree_start_gets_a_set() {
        assert!(gets_set(true, Isolation::Worktree, None));
        assert!(!gets_set(false, Isolation::Worktree, None));
        assert!(!gets_set(true, Isolation::Folder, None));
        assert!(gets_set(
            true,
            Isolation::Worktree,
            Some(SandboxKind::DockerSandboxes)
        ));
        assert!(gets_set(
            true,
            Isolation::Worktree,
            Some(SandboxKind::StrandsBox)
        ));
        assert!(!gets_set(true, Isolation::Container, None));
        assert!(!gets_set(
            true,
            Isolation::Folder,
            Some(SandboxKind::DockerSandboxes)
        ));
        assert!(!gets_set(
            false,
            Isolation::Worktree,
            Some(SandboxKind::DockerSandboxes)
        ));
    }

    #[test]
    fn the_refusals_say_the_design_s_sentences() {
        let id = IntentId::new();
        let api = |kind, why| unusable(kind, Some("shop-api"), why).sentence;
        assert_eq!(
            api(UnitKind::Intent, Unusable::FolderGone),
            "shop-api cannot be used for this intent: its folder is gone."
        );
        assert_eq!(
            api(UnitKind::Intent, Unusable::NoSourceControl),
            "shop-api cannot be used for this intent: it has no source control."
        );
        assert_eq!(
            api(UnitKind::Intent, Unusable::NotOnThisRuntime),
            "shop-api cannot be used for this intent: it is not on this runtime."
        );
        assert_eq!(
            unusable(UnitKind::Intent, None, Unusable::NotOnThisRuntime).sentence,
            "One of the repositories this intent names cannot be used: it is not on this runtime."
        );
        // A chat agent's: the same reasons, with no intent to name.
        assert_eq!(
            api(UnitKind::Session, Unusable::FolderGone),
            "shop-api cannot be used: its folder is gone."
        );
        assert_eq!(
            api(UnitKind::Session, Unusable::NoSourceControl),
            "shop-api cannot be used: it has no source control."
        );
        assert_eq!(
            api(UnitKind::Session, Unusable::NotOnThisRuntime),
            "shop-api cannot be used: it is not on this runtime."
        );
        assert_eq!(
            in_the_way("shop-api", &UnitKey::Intent(id), "shop-api").sentence,
            format!("shop-api cannot be set up: worktrees/intent-{id}/worktree/shop-api is in the way. Move or delete that folder, then start again.")
        );
        assert_eq!(
            branch_taken("shop-api", "intent/fix-login").sentence,
            "shop-api cannot be set up: its branch intent/fix-login is already there for other work. Make a new intent to work on another branch."
        );
        assert_eq!(
            copy_failed("shop-api").sentence,
            "shop-api cannot be set up: git could not make its working copy."
        );
    }

    #[test]
    fn a_repository_this_runtime_does_not_know_has_one_sentence_whatever_the_reason() {
        for why in [
            Unusable::FolderGone,
            Unusable::NoSourceControl,
            Unusable::NotOnThisRuntime,
        ] {
            let refused = unusable(UnitKind::Intent, None, why);
            assert_eq!(refused.code, SetCode::RepositoryUnusable);
            assert_eq!(
                refused.sentence,
                "One of the repositories this intent names cannot be used: it is not on this runtime.",
                "{why:?}"
            );
        }
    }

    #[test]
    fn a_refusal_prints_its_code_only() {
        let refused = branch_taken("shop-api", "intent/fix-login");
        assert_eq!(format!("{refused:?}"), "SetRefusal(\"branch_exists\")");
    }

    /// An agent with a set in `folder`, with one copy of each of `names` in that order.
    fn set_agent(folder: &str, names: &[&str]) -> Agent {
        use helmsmith_protocol::agent::{AgentCopy, AgentProgram, AgentState};
        use helmsmith_protocol::ids::AgentId;
        use helmsmith_protocol::palette::AgentColor;

        Agent {
            id: AgentId::new(),
            name: "Mercury".into(),
            color: AgentColor {
                l: 0.5,
                c: 0.25,
                h: 180.0,
            },
            repo_id: RepoId::new(),
            isolation: Isolation::Worktree,
            worktree_path: PathBuf::from(folder),
            branch: Some("agent/mercury-1a2b3c4d".into()),
            harness_session_id: None,
            state: AgentState::Idle,
            created_at: added(0),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            delivery: None,
            sandbox: None,
            model: None,
            effort: None,
            work_session_id: None,
            working_copies: names
                .iter()
                .map(|name| AgentCopy {
                    repo_id: RepoId::new(),
                    name: (*name).to_owned(),
                    branch: Some("agent/mercury-1a2b3c4d".into()),
                    base: Some("main".into()),
                })
                .collect(),
            has_set: true,
            in_cli: None,
            role: None,
        }
    }

    #[test]
    fn a_turn_starts_in_its_start_copy_and_is_given_the_others_in_order() {
        let agent = set_agent(
            "/h/worktrees/session-x/worktree",
            &["shop-web", "shop-api", "shop-meta"],
        );
        let (cwd, others) = turn_folders(&agent, Some("shop-web"));
        assert_eq!(cwd, Path::new("/h/worktrees/session-x/worktree/shop-web"));
        assert_eq!(
            others,
            [
                Path::new("/h/worktrees/session-x/worktree/shop-api"),
                Path::new("/h/worktrees/session-x/worktree/shop-meta")
            ]
        );
    }

    #[test]
    fn with_no_start_copy_a_turn_runs_in_its_folder_with_nothing_beside_it() {
        let agent = set_agent("/h/worktrees/session-x/worktree", &["shop-web", "shop-api"]);
        assert_eq!(
            turn_folders(&agent, None),
            (PathBuf::from("/h/worktrees/session-x/worktree"), vec![])
        );
    }
}
