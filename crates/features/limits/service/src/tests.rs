//! The monitor's tests. The machine is a [`ScriptedProbe`], the time a
//! [`FixedClock`], and a sample is taken with [`LimitsMonitor::sample_now`];
//! tokio's clock is never paused (the store's connection runs on its own
//! thread).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use helmsmith_protocol::agent::{AgentProgram, Repo};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::limits::{
    DiskReading, DiskStatus, Hold, Limits, LimitsStatus, MemoryReading, PlanNote, PlanStatus,
    PlanWindow, TurnUsage, GIB,
};
use tempfile::TempDir;

use super::{
    plan_unread, FixedClock, Kick, LimitsMonitor, MachineProbe, RepoFolders, ScriptedProbe,
    StartGate, WallClock,
};
use crate::rows::limits::{LimitRows, RunKind, RunUsageRow};
use helmsmith_contracts::agent::AgyKeyUse;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::store::AGENT_DEFAULTS_KEY;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::test_log::Log;

fn t(rfc3339: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(rfc3339)
        .unwrap()
        .with_timezone(&Utc)
}

/// The design's moment: a Saturday afternoon, five hours behind UTC.
fn now() -> DateTime<Utc> {
    t("2026-11-28T15:04:05Z")
}

fn secs(n: i64) -> TimeDelta {
    TimeDelta::seconds(n)
}

fn gib(free: u64, total: u64) -> MemoryReading {
    MemoryReading {
        available_bytes: free * GIB,
        total_bytes: total * GIB,
    }
}

fn disk_gib(free: u64, total: u64) -> DiskReading {
    DiskReading {
        available_bytes: free * GIB,
        total_bytes: total * GIB,
    }
}

/// The disk timeout of every test's monitor but where a hung read is given
/// up on: no scripted read comes near it, so no result depends on how soon
/// a loaded machine runs a read.
const PATIENT: Duration = Duration::from_secs(120);

/// The disk timeout of a handle that gives a hung read up on.
const QUICK: Duration = Duration::from_millis(50);

/// The repositories the monitor is given, kept in memory, oldest first.
/// While `spoiled`, listing them fails, as with a damaged database.
#[derive(Default)]
struct Repos {
    listed: Mutex<Vec<Repo>>,
    spoiled: AtomicBool,
}

impl Repos {
    fn add(&self, repo: Repo) {
        self.listed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(repo);
    }

    fn spoil(&self, spoiled: bool) {
        self.spoiled.store(spoiled, Ordering::SeqCst);
    }
}

#[async_trait]
impl RepoFolders for Repos {
    async fn readable_repos(&self) -> Result<Vec<Repo>, StoreError> {
        if self.spoiled.load(Ordering::SeqCst) {
            return Err(StoreError::Corrupt("no repositories' table".into()));
        }
        Ok(self
            .listed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }
}

/// A monitor over an in-memory store, the repositories it is given, a
/// machine with plenty free, a clock at [`now`] five hours behind UTC, and
/// a temporary home.
struct Fx {
    m: LimitsMonitor,
    store: Store,
    repos: Arc<Repos>,
    bus: EventBus,
    probe: ScriptedProbe,
    clock: Arc<FixedClock>,
    home: PathBuf,
    tmp: TempDir,
}

async fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let store = Store::open_in_memory().await.unwrap();
    let repos = Arc::new(Repos::default());
    let bus = EventBus::new(256);
    let probe = ScriptedProbe::plenty();
    let clock = Arc::new(FixedClock::new(
        now(),
        FixedOffset::west_opt(5 * 3600).unwrap(),
    ));
    let m = LimitsMonitor::new(
        store.clone(),
        repos.clone(),
        bus.clone(),
        home.clone(),
        Arc::new(probe.clone()),
        clock.clone(),
        None,
    )
    .with_disk_timeout(PATIENT);
    Fx {
        m,
        store,
        repos,
        bus,
        probe,
        clock,
        home,
        tmp,
    }
}

impl Fx {
    /// Another monitor over the same store, repositories, bus, machine and
    /// clock, as after a restart.
    fn monitor(&self) -> LimitsMonitor {
        LimitsMonitor::new(
            self.store.clone(),
            self.repos.clone(),
            self.bus.clone(),
            self.home.clone(),
            Arc::new(self.probe.clone()),
            self.clock.clone(),
            None,
        )
        .with_disk_timeout(PATIENT)
    }

    async fn set_limits(&self, limits: Limits) {
        let defaults = AgentDefaults {
            queue_limit: None,
            limits,
            ..AgentDefaults::default()
        };
        self.store
            .set_setting(AGENT_DEFAULTS_KEY, &defaults)
            .await
            .unwrap();
    }

    /// A plain repository whose folder is `name` in the test's folder.
    async fn repo(&self, name: &str) -> Repo {
        let path = self.tmp.path().join(name);
        std::fs::create_dir(&path).unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path,
            source_control: None,
            created_at: now(),
        };
        self.repos.add(repo.clone());
        repo
    }

    /// A turn's usage, reported at `ended_at`: 120 counted tokens.
    async fn turn_at(&self, ended_at: &str) {
        self.store
            .insert_run_usage(&RunUsageRow {
                program: AgentProgram::ClaudeCode,
                kind: RunKind::Turn,
                agent_id: Some(AgentId::new()),
                intent_id: None,
                ended_at: t(ended_at),
                usage: TurnUsage {
                    input_tokens: 100,
                    output_tokens: 20,
                    cache_creation_tokens: 0,
                    cache_read_tokens: 5_000,
                    cost_usd: Some(0.5),
                },
            })
            .await
            .unwrap();
    }

    /// Every `limits_updated` published so far.
    fn published(&self) -> Vec<LimitsStatus> {
        self.bus
            .subscribe(Some(0))
            .unwrap()
            .backlog
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::LimitsUpdated(status) => Some(status),
                _ => None,
            })
            .collect()
    }
}

/// Lets a hung folder's reads go when dropped, so a failing test does not
/// leave a read blocking the runtime's shutdown.
struct Unhang(ScriptedProbe, PathBuf);

impl Unhang {
    fn hang(probe: &ScriptedProbe, folder: &Path) -> Unhang {
        probe.hang_disk(folder);
        Unhang(probe.clone(), folder.to_path_buf())
    }
}

impl Drop for Unhang {
    fn drop(&mut self) {
        self.0.release_disk(&self.1);
    }
}

/// Waits, at most 10 s, until `done`.
async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test]
async fn the_status_has_the_latest_readings_and_the_usage_of_the_day_and_the_week() {
    let f = fx().await;
    let memory = MemoryReading {
        available_bytes: 6_549_825_126,
        total_bytes: 17_179_869_184,
    };
    let home_disk = DiskReading {
        available_bytes: 128_849_018_880,
        total_bytes: 494_384_795_648,
    };
    let repo_disk = DiskReading {
        available_bytes: 85_899_345_920,
        total_bytes: 1_000_204_886_016,
    };
    f.probe.set_cpu(Some(42.0));
    f.probe.set_memory(Some(memory));
    f.probe.set_disk(&f.home, Some(home_disk));
    let repo = f.repo("plain").await;
    f.probe.set_disk(&repo.path, Some(repo_disk));
    f.turn_at("2026-11-28T12:00:00Z").await;
    f.turn_at("2026-11-24T12:00:00Z").await;

    f.m.sample_now().await;
    let s = f.m.status().await.unwrap();
    assert_eq!(s.at, now());
    assert_eq!(s.machine.cpu_percent, Some(42.0));
    assert_eq!(s.machine.memory, Some(memory));
    assert_eq!(
        s.machine
            .disks
            .iter()
            .map(|d| d.repo_id)
            .collect::<Vec<_>>(),
        [None, Some(repo.id)]
    );
    assert_eq!(
        s.machine.disks,
        [
            DiskStatus {
                repo_id: None,
                available_bytes: Some(home_disk.available_bytes),
                total_bytes: Some(home_disk.total_bytes),
            },
            DiskStatus {
                repo_id: Some(repo.id),
                available_bytes: Some(repo_disk.available_bytes),
                total_bytes: Some(repo_disk.total_bytes),
            },
        ]
    );
    assert_eq!(
        (s.usage.day.from, s.usage.day.to),
        (t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z"))
    );
    assert_eq!(
        (s.usage.week.from, s.usage.week.to),
        (t("2026-11-23T05:00:00Z"), t("2026-11-30T05:00:00Z"))
    );
    assert_eq!((s.usage.day.runs, s.usage.week.runs), (1, 2));
    assert_eq!(
        (s.usage.day.counted_tokens, s.usage.week.counted_tokens),
        (120, 240)
    );
    assert!(s.plan.is_empty() && s.holds.is_empty());
}

#[tokio::test]
async fn the_disks_read_are_those_of_the_repositories_the_monitor_is_given() {
    let f = fx().await;
    let given = Repo {
        id: RepoId::new(),
        path: f.tmp.path().join("given"),
        source_control: None,
        created_at: now(),
    };
    f.repos.add(given.clone());
    f.probe.set_disk(&given.path, Some(disk_gib(5, 1000)));

    f.m.sample_now().await;
    let s = f.m.status().await.unwrap_or_else(|e| panic!("status: {e}"));

    let disks: Vec<_> = s.machine.disks.iter().map(|d| d.repo_id).collect();
    assert_eq!(disks, [None, Some(given.id)], "the store has no repository");
    assert_eq!(s.machine.disks[1].available_bytes, Some(5 * GIB));
}

#[tokio::test]
async fn a_reading_that_cannot_be_taken_is_null_and_holds_nothing() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    f.probe.set_memory(Some(gib(1, 32)));
    f.probe.set_disk(&f.home, Some(disk_gib(5, 1000)));
    let gone = f.repo("gone").await;
    f.probe.set_disk(&gone.path, Some(disk_gib(5, 1000)));
    f.m.sample_now().await;
    assert_eq!(
        f.m.status().await.unwrap().holds,
        [
            Hold::Disk {
                repo_id: None,
                available_bytes: 5 * GIB,
                min_free_gb: 10,
            },
            Hold::Memory {
                available_bytes: GIB,
                min_free_gb: 4,
            },
            Hold::Disk {
                repo_id: Some(gone.id),
                available_bytes: 5 * GIB,
                min_free_gb: 10,
            },
        ]
    );

    f.probe.set_memory(None);
    f.probe.set_disk(&f.home, None);
    // The repository's folder is deleted: the real probe then reads nothing
    // there (its own test).
    std::fs::remove_dir(&gone.path).unwrap();
    f.probe.set_disk(&gone.path, None);
    f.m.sample_now().await;
    let s = f.m.status().await.unwrap();
    assert_eq!(s.machine.memory, None);
    assert_eq!(
        s.machine.disks,
        [
            DiskStatus {
                repo_id: None,
                available_bytes: None,
                total_bytes: None,
            },
            DiskStatus {
                repo_id: Some(gone.id),
                available_bytes: None,
                total_bytes: None,
            },
        ]
    );
    assert!(s.holds.is_empty(), "{:?}", s.holds);
    assert_eq!(f.m.gate().await.unwrap(), StartGate::default());
}

#[tokio::test]
async fn nothing_free_is_a_reading_and_a_floor_holds_on_it() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    // No memory available while some is used (macOS under heavy pressure),
    // and a full disk of a known size: readings, not their absence.
    f.probe.set_memory(Some(gib(0, 32)));
    f.probe.set_disk(&f.home, Some(disk_gib(0, 1000)));
    f.m.sample_now().await;
    let s = f.m.status().await.unwrap();
    assert_eq!(s.machine.memory, Some(gib(0, 32)));
    assert_eq!(s.machine.disks[0].available_bytes, Some(0));
    assert_eq!(
        s.holds,
        [
            Hold::Disk {
                repo_id: None,
                available_bytes: 0,
                min_free_gb: 10,
            },
            Hold::Memory {
                available_bytes: 0,
                min_free_gb: 4,
            },
        ]
    );
}

#[tokio::test]
async fn a_disk_that_does_not_answer_is_given_up_on() {
    let f = fx().await;
    let m = f.m.clone().with_disk_timeout(QUICK);
    f.set_limits(Limits {
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    f.probe.set_disk(&f.home, Some(disk_gib(5, 1000)));
    let _unhang = Unhang::hang(&f.probe, &f.home);

    m.sample_now().await;
    let s = m.status().await.unwrap();
    assert!(s.machine.cpu_percent.is_some() && s.machine.memory.is_some());
    assert_eq!(s.machine.disks[0].available_bytes, None);
    assert!(s.holds.is_empty(), "{:?}", s.holds);
    until("the hung read started", || f.probe.disk_reads(&f.home) == 1).await;
    m.sample_now().await;
    assert_eq!(
        f.probe.disk_reads(&f.home),
        1,
        "no second read while the first hangs"
    );
}

#[tokio::test]
async fn a_folder_whose_read_still_hangs_is_not_read_again_until_it_ends() {
    let f = fx().await;
    let repo = f.repo("on-a-dead-volume").await;
    let unhang = Unhang::hang(&f.probe, &repo.path);

    // Given up on quickly once; the samples after it pass the hung folder
    // by without waiting, so they keep the fixture's patience for the rest.
    f.m.clone().with_disk_timeout(QUICK).sample_now().await;
    until("the hung read started", || {
        f.probe.disk_reads(&repo.path) == 1
    })
    .await;
    until("the home's read of that sample ended", || {
        f.m.disk_reads_running() == 1
    })
    .await;
    for _ in 0..4 {
        f.m.sample_now().await;
        let s = f.m.status().await.unwrap();
        assert_eq!(s.machine.disks[1].available_bytes, None);
        assert_eq!(s.machine.disks[0].available_bytes, Some(500 * GIB));
    }
    assert_eq!(
        f.probe.disk_reads(&repo.path),
        1,
        "one read, never a second"
    );
    assert_eq!(f.probe.disk_reads(&f.home), 5, "the home is read each time");

    drop(unhang);
    until("the released read ended", || f.m.disk_reads_running() == 0).await;
    f.m.sample_now().await;
    assert_eq!(
        f.probe.disk_reads(&repo.path),
        2,
        "read again once it ended"
    );
    let s = f.m.status().await.unwrap();
    assert_eq!(s.machine.disks[1].available_bytes, Some(500 * GIB));
}

#[tokio::test]
async fn the_gate_answers_while_a_sample_waits_on_a_disk() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.m.sample_now().await;
    let unhang = Unhang::hang(&f.probe, &f.home);
    f.probe.set_cpu(Some(42.0));
    // The fixture's monitor waits two minutes on the hung read.
    let sample = tokio::spawn({
        let m = f.m.clone();
        async move { m.sample_now().await }
    });
    until("the sample waits on its disk read", || {
        f.probe.disk_reads(&f.home) == 2
    })
    .await;

    let answer = Duration::from_secs(60);
    let gate = tokio::time::timeout(answer, f.m.gate())
        .await
        .expect("the gate answers")
        .unwrap();
    assert_eq!(gate, StartGate::default());
    let s = tokio::time::timeout(answer, f.m.status())
        .await
        .expect("the status answers")
        .unwrap();
    assert_eq!(
        s.machine.cpu_percent,
        Some(10.0),
        "the last sample's readings, until this one ends"
    );
    tokio::time::timeout(answer, f.m.note_start())
        .await
        .expect("a start is noted");
    assert_eq!(
        f.m.gate().await.unwrap().all,
        [Hold::Spacing {
            until: now() + secs(60)
        }]
    );
    assert!(!sample.is_finished(), "the sample still waits");

    drop(unhang);
    sample.await.unwrap();
    assert_eq!(f.m.status().await.unwrap().machine.cpu_percent, Some(26.0));
}

/// A machine whose every read panics, counting its disk reads.
#[derive(Default)]
struct Panicking {
    disk_reads: AtomicUsize,
}

impl MachineProbe for Panicking {
    fn cpu_percent(&self) -> Option<f32> {
        panic!("the CPU read panicked, for a test")
    }

    fn memory(&self) -> Option<MemoryReading> {
        panic!("the memory read panicked, for a test")
    }

    fn disk(&self, _: &Path) -> Option<DiskReading> {
        self.disk_reads.fetch_add(1, Ordering::SeqCst);
        panic!("the disk read panicked, for a test")
    }
}

#[tokio::test]
async fn a_read_that_panics_is_not_available_and_logged() {
    let f = fx().await;
    let probe = Arc::new(Panicking::default());
    let m = LimitsMonitor::new(
        f.store.clone(),
        f.repos.clone(),
        f.bus.clone(),
        f.home.clone(),
        probe.clone(),
        f.clock.clone(),
        None,
    )
    .with_disk_timeout(PATIENT);
    let (log, _logging) = Log::capture();

    m.sample_now().await;
    let s = m.status().await.unwrap();
    assert_eq!((s.machine.cpu_percent, s.machine.memory), (None, None));
    assert_eq!(s.machine.disks[0].available_bytes, None);
    assert_eq!(
        log.lines("panicked").len(),
        2,
        "CPU and memory, and the disk"
    );
    // The read that panicked has ended: the next sample reads again.
    m.sample_now().await;
    assert_eq!(probe.disk_reads.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_repository_under_its_floor_holds_only_its_intents() {
    let f = fx().await;
    f.set_limits(Limits {
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    let l = f.repo("l").await;
    let m = f.repo("m").await;
    f.probe.set_disk(&l.path, Some(disk_gib(5, 1000)));
    f.probe.set_disk(&m.path, Some(disk_gib(500, 1000)));
    f.probe.set_disk(&f.home, Some(disk_gib(500, 1000)));
    f.m.sample_now().await;

    let g = f.m.gate().await.unwrap();
    assert!(g.all.is_empty(), "{:?}", g.all);
    assert_eq!(g.repos, HashSet::from([l.id]));
}

#[tokio::test]
async fn a_rejected_reading_holds_until_its_reset_also_after_a_restart() {
    let f = fx().await;
    f.set_limits(Limits {
        hold_on_plan_limit: true,
        ..Default::default()
    })
    .await;
    f.store
        .save_plan_window(&PlanWindow {
            program: AgentProgram::ClaudeCode,
            window: "five_hour".into(),
            status: PlanStatus::Rejected,
            utilization: Some(1.0),
            resets_at: Some(t("2026-11-28T17:40:00Z")),
            seen_at: t("2026-11-28T14:52:00Z"),
        })
        .await
        .unwrap();
    // The plan hold is its program's: the gate names the program, and no
    // intent of another program is held by it.
    let held = HashSet::from([AgentProgram::ClaudeCode]);
    let gate = f.m.gate().await.unwrap();
    assert_eq!((gate.all.is_empty(), gate.programs), (true, held.clone()));

    let again = f.monitor();
    assert_eq!(again.gate().await.unwrap().programs, held);
    f.clock.set(t("2026-11-28T17:40:00Z"));
    let gate = again.gate().await.unwrap();
    assert!(gate.all.is_empty() && gate.programs.is_empty());
}

#[tokio::test]
async fn a_plan_hold_names_a_window_the_status_shows() {
    let f = fx().await;
    f.set_limits(Limits {
        hold_on_plan_limit: true,
        ..Default::default()
    })
    .await;
    let seen = t("2026-11-28T15:00:00Z");
    // A reset at the reading, and one 30 days ahead: neither believed.
    for (window, reset) in [
        ("five_hour", seen),
        ("seven_day", seen + TimeDelta::days(30)),
    ] {
        f.clock.set(now());
        f.store
            .save_plan_window(&PlanWindow {
                program: AgentProgram::ClaudeCode,
                window: window.into(),
                status: PlanStatus::Rejected,
                utilization: None,
                resets_at: Some(reset),
                seen_at: seen,
            })
            .await
            .unwrap();
        let s = f.m.status().await.unwrap();
        assert_eq!(
            s.holds,
            [Hold::Plan {
                program: AgentProgram::ClaudeCode,
                window: window.into(),
                resets_at: None,
                until: seen + TimeDelta::minutes(30),
            }]
        );
        assert!(
            s.plan.iter().any(|w| w.window == window),
            "{window} is shown while it holds"
        );
        // Not shown for 30 days either: 8 at most.
        f.clock.set(seen + TimeDelta::days(8));
        let s = f.m.status().await.unwrap();
        assert!(!s.plan.iter().any(|w| w.window == window), "{window}");
    }
}

#[tokio::test]
async fn a_start_spaces_the_next_one_while_a_machine_limit_is_on() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.m.sample_now().await;
    assert!(f.m.gate().await.unwrap().all.is_empty());
    f.m.note_start().await;
    assert_eq!(
        f.m.gate().await.unwrap().all,
        [Hold::Spacing {
            until: now() + secs(60)
        }]
    );
    f.clock.advance(secs(59));
    assert!(!f.m.gate().await.unwrap().all.is_empty());
    f.clock.advance(secs(1));
    assert!(f.m.gate().await.unwrap().all.is_empty());

    // A token budget alone spaces nothing.
    f.set_limits(Limits {
        tokens_per_day: Some(5_000_000),
        ..Default::default()
    })
    .await;
    f.m.note_start().await;
    assert_eq!(f.m.gate().await.unwrap(), StartGate::default());

    // With a CPU limit, nothing starts in a new monitor's first minute.
    f.set_limits(Limits {
        cpu_max_percent: Some(85),
        ..Default::default()
    })
    .await;
    let started = f.clock.now();
    let fresh = f.monitor();
    assert_eq!(
        fresh.gate().await.unwrap().all,
        [Hold::Spacing {
            until: started + secs(60)
        }]
    );
    f.clock.advance(secs(60));
    assert!(fresh.gate().await.unwrap().all.is_empty());
}

#[tokio::test]
async fn a_clock_that_steps_back_spaces_starts_a_minute_at_most() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.m.note_start().await;
    let back = now() - TimeDelta::hours(1);
    f.clock.set(back);
    assert_eq!(
        f.m.gate().await.unwrap().all,
        [Hold::Spacing {
            until: back + secs(60)
        }]
    );
    f.clock.advance(secs(60));
    assert!(f.m.gate().await.unwrap().all.is_empty());

    // The monitor's own start, under a CPU limit, the same.
    f.set_limits(Limits {
        cpu_max_percent: Some(85),
        ..Default::default()
    })
    .await;
    f.clock.set(now());
    let fresh = f.monitor();
    f.clock.set(back);
    assert_eq!(
        fresh.gate().await.unwrap().all,
        [Hold::Spacing {
            until: back + secs(60)
        }]
    );
    f.clock.advance(secs(60));
    assert!(fresh.gate().await.unwrap().all.is_empty());
}

#[tokio::test]
async fn a_busy_minute_before_the_clock_steps_back_does_not_hold_after_it() {
    let f = fx().await;
    f.set_limits(Limits {
        cpu_max_percent: Some(85),
        ..Default::default()
    })
    .await;
    f.probe.set_cpu(Some(100.0));
    for i in 0..12 {
        f.clock.set(now() + secs(5 * i));
        f.m.sample_now().await;
    }
    let s = f.m.status().await.unwrap();
    assert!(
        s.holds.iter().any(|h| matches!(h, Hold::Cpu { .. })),
        "{:?}",
        s.holds
    );

    let back = now() - TimeDelta::hours(1);
    f.clock.set(back);
    f.probe.set_cpu(Some(10.0));
    f.m.sample_now().await;
    let s = f.m.status().await.unwrap();
    assert_eq!(s.machine.cpu_percent, Some(10.0));
    // Only the minute of spacing a step back brings (see above).
    assert_eq!(
        s.holds,
        [Hold::Spacing {
            until: back + secs(60)
        }]
    );
}

#[tokio::test]
async fn numbers_that_only_move_publish_nothing() {
    let f = fx().await;
    // Limits that hold nothing on this machine, and a run from before the
    // start, as after a restart: the first status is kept to compare with,
    // not published.
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        disk_min_free_gb: Some(10),
        ..Default::default()
    })
    .await;
    f.turn_at("2026-11-28T12:00:00Z").await;
    // Three minutes and more of samples, every number moving each time.
    for i in 0..40u8 {
        let step = u64::from(i);
        f.probe.set_cpu(Some(f32::from(i) * 2.0));
        f.probe.set_memory(Some(gib(8 + step / 4, 32)));
        f.probe.set_disk(&f.home, Some(disk_gib(400 + step, 1000)));
        f.m.sample_now().await;
        f.clock.advance(secs(5));
    }
    assert_eq!(f.published().len(), 0, "no event for numbers alone");
}

#[tokio::test]
async fn each_real_change_publishes_the_status_once() {
    let f = fx().await;
    let published = || f.published().len();
    f.m.sample_now().await;
    assert_eq!(published(), 0, "the first status is kept, not published");

    f.turn_at("2026-11-28T15:04:00Z").await;
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(published(), 1, "a run was recorded: the usage changed");

    f.store
        .save_plan_window(&PlanWindow {
            program: AgentProgram::ClaudeCode,
            window: "five_hour".into(),
            status: PlanStatus::AllowedWarning,
            utilization: Some(0.8),
            resets_at: Some(now() + TimeDelta::hours(2)),
            seen_at: now(),
        })
        .await
        .unwrap();
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(published(), 2, "the plan's reading changed");

    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.m.refresh().await;
    f.m.sample_now().await;
    assert_eq!(published(), 3, "the limits changed");

    f.probe.set_memory(Some(gib(1, 32)));
    f.m.sample_now().await;
    f.probe.set_memory(Some(gib(2, 32)));
    f.m.sample_now().await;
    assert_eq!(published(), 4, "a hold began");
    f.probe.set_memory(Some(gib(8, 32)));
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(published(), 5, "the hold ended");

    f.m.note_start().await;
    f.m.sample_now().await;
    let at_start = f.published();
    assert_eq!(at_start.len(), 6, "a start, with the spacing it brings");
    assert_eq!(
        at_start[5].holds,
        [Hold::Spacing {
            until: now() + secs(60)
        }]
    );
    f.clock.advance(secs(60));
    f.m.sample_now().await;
    f.m.sample_now().await;
    let published = f.published();
    assert_eq!(published.len(), 7, "the spacing ended");
    assert_eq!(published[6], f.m.status().await.unwrap());
}

#[tokio::test]
async fn numbers_that_move_inside_a_hold_are_only_numbers() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.probe.set_memory(Some(gib(1, 32)));
    f.m.sample_now().await;
    assert_eq!(f.published().len(), 0, "the first status, held, is kept");
    f.probe.set_memory(Some(gib(2, 32)));
    f.m.sample_now().await;
    assert_eq!(f.published().len(), 0, "the same hold, another number");
    f.probe.set_memory(Some(gib(8, 32)));
    f.m.sample_now().await;
    let published = f.published();
    assert_eq!(published.len(), 1, "the hold ended");
    assert!(published[0].holds.is_empty());
}

#[tokio::test]
async fn a_status_that_cannot_be_built_is_logged_once_and_published_when_it_can() {
    let f = fx().await;
    f.m.sample_now().await;
    let (log, _logging) = Log::capture();
    // The stored agent defaults cannot be read.
    f.store
        .set_setting(AGENT_DEFAULTS_KEY, &"not a record")
        .await
        .unwrap();
    // The limits changed: the status owed at once cannot be built, nor at
    // the samples after it.
    f.m.refresh().await;
    for _ in 0..3 {
        f.m.sample_now().await;
    }
    assert_eq!(log.lines("cannot be built").len(), 1, "logged once");
    assert_eq!(f.published().len(), 0);

    f.set_limits(Limits::default()).await;
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(log.lines("can be built again").len(), 1);
    assert_eq!(f.published().len(), 1, "the status the change owed");
}

#[tokio::test]
async fn repositories_that_cannot_be_listed_are_logged_once_and_once_when_they_can() {
    let f = fx().await;
    let (log, _logging) = Log::capture();
    let not_read = || log.lines("the repositories' disks are not read").len();
    let read_again = || log.lines("the repositories' disks are read again").len();
    f.repos.spoil(true);
    for _ in 0..3 {
        f.m.sample_now().await;
    }
    assert_eq!((not_read(), read_again()), (1, 0), "logged once");

    f.repos.spoil(false);
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!((not_read(), read_again()), (1, 1));
}

#[tokio::test]
async fn a_reading_is_logged_once_when_it_goes_and_once_when_it_comes_back() {
    let f = fx().await;
    let (log, _logging) = Log::capture();
    let cpu_went = || log.lines("CPU use cannot be read").len();
    let cpu_back = || log.lines("CPU use can be read again").len();

    // The daemon's first sample comes right after the probe is made, when
    // it has no CPU figure yet: CPU starts not available, without a word,
    // and its first figure is no return.
    f.probe.set_cpu(None);
    f.m.sample_now().await;
    f.probe.set_cpu(Some(10.0));
    f.m.sample_now().await;
    assert_eq!((cpu_went(), cpu_back()), (0, 0));

    f.probe.set_cpu(None);
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!((cpu_went(), cpu_back()), (1, 0));
    f.probe.set_cpu(Some(10.0));
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!((cpu_went(), cpu_back()), (1, 1));

    // Memory and the disks are logged from their first sample.
    f.probe.set_memory(None);
    let repo = f.repo("plain").await;
    f.probe.set_disk(&repo.path, None);
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(log.lines("free memory cannot be read").len(), 1);
    let repo_went = log.lines("cannot be read");
    let repo_went: Vec<_> = repo_went
        .iter()
        .filter(|line| line.contains(&repo.id.to_string()))
        .collect();
    assert_eq!(repo_went.len(), 1, "{repo_went:?}");
    f.probe.set_memory(Some(gib(16, 32)));
    f.m.sample_now().await;
    assert_eq!(log.lines("free memory can be read again").len(), 1);
    assert!(
        log.lines("daemon's home").is_empty(),
        "the home was always read"
    );
}

#[tokio::test]
async fn a_cpu_that_never_answers_is_logged_once_after_the_first_sample() {
    let f = fx().await;
    let (log, _logging) = Log::capture();
    f.probe.set_cpu(None);
    f.m.sample_now().await;
    assert!(log.lines("CPU use").is_empty());
    for _ in 0..3 {
        f.m.sample_now().await;
    }
    assert_eq!(log.lines("CPU use cannot be read").len(), 1);
}

#[tokio::test]
async fn a_change_of_the_holds_is_logged_once() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    let (log, _logging) = Log::capture();
    f.probe.set_memory(Some(gib(1, 32)));
    f.m.sample_now().await;
    f.probe.set_memory(Some(gib(2, 32)));
    f.m.sample_now().await;
    assert_eq!(log.lines("limits hold the queue: memory").len(), 1);
    f.probe.set_memory(Some(gib(8, 32)));
    f.m.sample_now().await;
    f.m.sample_now().await;
    assert_eq!(log.lines("no limit holds the queue").len(), 1);
}

#[tokio::test]
async fn dropping_the_sampler_stops_it() {
    let f = fx().await;
    let sampler = f.m.spawn_sampler();
    let task = sampler.task();
    assert!(!task.is_finished(), "it samples until it is stopped");
    drop(sampler);
    until("the dropped sampler's task ended", || task.is_finished()).await;

    let other = f.m.spawn_sampler();
    let task = other.task();
    tokio::time::timeout(Duration::from_secs(10), other.shutdown())
        .await
        .expect("shutdown returns");
    assert!(task.is_finished());
}

#[tokio::test]
async fn with_every_limit_off_the_start_waits_for_no_sample() {
    let f = fx().await;
    // The fixture's monitor would wait two minutes on this read.
    let _unhang = Unhang::hang(&f.probe, &f.home);
    tokio::time::timeout(Duration::from_secs(60), f.m.sample_at_start())
        .await
        .expect("nothing is decided on a sample with every limit off");
    assert_eq!(f.probe.disk_reads(&f.home), 0, "no sample was taken");

    // The sampler takes the first at once, in the background.
    let sampler = f.m.spawn_sampler();
    until("the sampler's first sample reads the disks", || {
        f.probe.disk_reads(&f.home) == 1
    })
    .await;
    drop(sampler);
}

#[tokio::test]
async fn with_a_limit_on_the_start_waits_for_its_sample() {
    let f = fx().await;
    f.set_limits(Limits {
        memory_min_free_gb: Some(4),
        ..Default::default()
    })
    .await;
    f.probe.set_memory(Some(gib(1, 32)));
    // The start waits for the sample, and the sample for this disk until
    // its read is given up on.
    let _unhang = Unhang::hang(&f.probe, &f.home);
    let m = f.m.clone().with_disk_timeout(QUICK);
    m.sample_at_start().await;
    assert_eq!(
        m.gate().await.unwrap().all,
        [Hold::Memory {
            available_bytes: GIB,
            min_free_gb: 4,
        }],
        "the first pass is judged on the sample"
    );
}

#[tokio::test]
async fn the_sampler_shuts_down_while_a_disk_read_hangs() {
    let f = fx().await;
    // The fixture's monitor waits two minutes on the hung read.
    let _unhang = Unhang::hang(&f.probe, &f.home);
    // No sample yet, so the sampler takes its first at once.
    let sampler = f.m.spawn_sampler();
    until("a sample waits on the hung read", || {
        f.probe.disk_reads(&f.home) == 1
    })
    .await;
    let task = sampler.task();
    tokio::time::timeout(Duration::from_secs(10), sampler.shutdown())
        .await
        .expect("shutdown does not wait for the read");
    assert!(task.is_finished());
}

/// One of agy's Gemini models, given as the runtime's agy model.
const GEMINI_MODEL: &str = "gemini-3.8-flash-medium";
/// One of agy's Claude models.
const CLAUDE_MODEL: &str = "claude-opus-5-5-high";

/// agy's `/usage` text: four windows.
const AGY_USAGE: &str = include_str!("../../../../daemons/runtime/tests/fixtures/agy_usage.txt");
/// agy's `/usage` text: three of those windows and a `disabled` one.
const AGY_USAGE_DISABLED: &str =
    include_str!("../../../../daemons/runtime/tests/fixtures/agy_usage_disabled.txt");

impl Fx {
    /// The plan hold on, and agy's stored model `model`, written as it is
    /// (not checked as the route checks it).
    async fn set_agy_model(&self, model: Option<&str>) {
        let mut defaults = AgentDefaults {
            queue_limit: None,
            limits: Limits {
                hold_on_plan_limit: true,
                ..Default::default()
            },
            ..AgentDefaults::default()
        };
        defaults.programs.agy.model = model.map(str::to_owned);
        self.store
            .set_setting(AGENT_DEFAULTS_KEY, &defaults)
            .await
            .unwrap_or_else(|e| panic!("could not write the defaults: {e}"));
    }

    /// agy's Gemini five-hour window, spent for another hour, read a minute ago.
    async fn gemini_spent(&self) {
        self.store
            .save_plan_window(&PlanWindow {
                program: AgentProgram::Agy,
                window: "gemini_models.five_hour".into(),
                status: PlanStatus::Rejected,
                utilization: Some(1.0),
                resets_at: Some(now() + TimeDelta::hours(1)),
                seen_at: now() - secs(60),
            })
            .await
            .unwrap_or_else(|e| panic!("could not save the reading: {e}"));
    }

    /// The stored windows of `program`.
    async fn windows_of(&self, program: AgentProgram) -> Vec<PlanWindow> {
        let all = self
            .store
            .plan_windows()
            .await
            .unwrap_or_else(|e| panic!("could not read the windows: {e}"));
        all.into_iter().filter(|w| w.program == program).collect()
    }
}

/// The programs `m`'s plan holds name now.
async fn plan_held(m: &LimitsMonitor) -> Vec<AgentProgram> {
    let status = m.status().await;
    let holds = status.unwrap_or_else(|e| panic!("no status: {e}")).holds;
    holds
        .iter()
        .filter_map(|hold| match hold {
            Hold::Plan { program, .. } => Some(*program),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_monitor_holds_agy_by_its_stored_model_else_the_default() {
    let f = fx().await;
    f.gemini_spent().await;
    let m = f
        .monitor()
        .with_agy_default_model(Some(GEMINI_MODEL.to_owned()));
    f.set_agy_model(None).await;
    assert_eq!(
        plan_held(&m).await,
        [AgentProgram::Agy],
        "the default's group"
    );
    f.set_agy_model(Some(CLAUDE_MODEL)).await;
    assert_eq!(plan_held(&m).await, [], "the stored model's group");
}

#[tokio::test]
async fn a_stored_model_that_is_not_a_name_holds_as_the_default() {
    let f = fx().await;
    f.gemini_spent().await;
    f.set_agy_model(Some("-p rm")).await;
    // Read as the default: held while the default's group is spent, and not
    // while another group's is.
    let gemini = f
        .monitor()
        .with_agy_default_model(Some(GEMINI_MODEL.to_owned()));
    assert_eq!(plan_held(&gemini).await, [AgentProgram::Agy]);
    let claude = f
        .monitor()
        .with_agy_default_model(Some(CLAUDE_MODEL.to_owned()));
    assert_eq!(plan_held(&claude).await, []);
}

#[tokio::test]
async fn plan_readings_are_saved_with_one_seen_at_and_published() {
    let f = fx().await;
    let readings = helmsmith_agent_agy::agy_usage::read_usage(AGY_USAGE);
    assert_eq!(readings.len(), 4);
    let before = f.published().len();
    // Not the monitor's clock: the run's end, as its caller gives it.
    let seen = now() - secs(5);
    f.m.record_plan_readings(AgentProgram::Agy, &readings, seen)
        .await
        .unwrap();
    let rows = f.windows_of(AgentProgram::Agy).await;
    let names: Vec<&str> = rows.iter().map(|w| w.window.as_str()).collect();
    let read: Vec<&str> = readings.iter().map(|r| r.window.as_str()).collect();
    assert_eq!(names, read);
    assert!(rows.iter().all(|w| w.seen_at == seen), "{rows:?}");
    let published = f.published();
    assert_eq!(published.len(), before + 1, "one limits_updated");
    let shown = published.last().map(|status| {
        let agy = status
            .plan
            .iter()
            .filter(|w| w.program == AgentProgram::Agy);
        agy.count()
    });
    assert_eq!(shown, Some(4), "it shows the new readings");
}

#[tokio::test]
async fn a_window_no_longer_listed_is_removed() {
    let f = fx().await;
    let claude = PlanWindow {
        program: AgentProgram::ClaudeCode,
        window: "five_hour".into(),
        status: PlanStatus::Allowed,
        utilization: Some(0.2),
        resets_at: None,
        seen_at: now() - secs(60),
    };
    f.store.save_plan_window(&claude).await.unwrap();
    let read = helmsmith_agent_agy::agy_usage::read_usage;
    f.m.record_plan_readings(AgentProgram::Agy, &read(AGY_USAGE), now() - secs(30))
        .await
        .unwrap();
    assert_eq!(f.windows_of(AgentProgram::Agy).await.len(), 4);
    f.m.record_plan_readings(AgentProgram::Agy, &read(AGY_USAGE_DISABLED), now())
        .await
        .unwrap();
    let names: Vec<String> = f
        .windows_of(AgentProgram::Agy)
        .await
        .into_iter()
        .map(|w| w.window)
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(
        !names.iter().any(|n| n == "claude_and_gpt_models.five_hour"),
        "{names:?}"
    );
    assert_eq!(f.windows_of(AgentProgram::ClaudeCode).await, [claude]);
}

#[tokio::test]
async fn an_empty_read_removes_every_agy_window() {
    let f = fx().await;
    f.set_agy_model(None).await;
    f.gemini_spent().await;
    let m = f
        .monitor()
        .with_agy_default_model(Some(GEMINI_MODEL.to_owned()));
    assert_eq!(plan_held(&m).await, [AgentProgram::Agy]);
    m.record_plan_readings(AgentProgram::Agy, &[], now())
        .await
        .unwrap();
    assert_eq!(f.windows_of(AgentProgram::Agy).await, []);
    assert_eq!(plan_held(&m).await, []);
}

#[tokio::test]
async fn recheck_holds_publishes_and_wakes_the_queue() {
    let f = fx().await;
    // The kick the runtime gives at start, here counting its calls.
    let kicks = Arc::new(AtomicUsize::new(0));
    let kick: Kick = {
        let kicks = kicks.clone();
        Arc::new(move || {
            kicks.fetch_add(1, Ordering::SeqCst);
        })
    };
    let m = LimitsMonitor::new(
        f.store.clone(),
        f.repos.clone(),
        f.bus.clone(),
        f.home.clone(),
        Arc::new(f.probe.clone()),
        f.clock.clone(),
        Some(kick),
    )
    .with_disk_timeout(PATIENT);
    let before = f.published().len();
    m.recheck_holds().await;
    assert_eq!(f.published().len(), before + 1, "one limits_updated");
    assert_eq!(kicks.load(Ordering::SeqCst), 1, "the queue was not woken");
}

#[tokio::test]
async fn a_plan_note_is_listed_until_cleared() {
    let f = fx().await;
    // Set on a clone, as the program service's; read on the original.
    let service = f.m.clone();
    let agy = AgentProgram::Agy;
    let note = PlanNote {
        program: agy,
        message: "agy's plan limits could not be read. Check again to try again.".into(),
    };
    let before = f.published().len();
    service.set_plan_note(agy, Some(plan_unread(agy))).await;
    assert_eq!(f.m.status().await.unwrap().plan_notes, vec![note.clone()]);
    assert_eq!(f.published().len(), before + 1, "one limits_updated");
    assert_eq!(last_notes(&f), Some(vec![note.clone()]));

    service.set_plan_note(agy, Some(plan_unread(agy))).await;
    assert_eq!(f.published().len(), before + 1, "the same note again");

    service.set_plan_note(agy, None).await;
    assert_eq!(f.m.status().await.unwrap().plan_notes, []);
    assert_eq!(f.published().len(), before + 2, "cleared: published again");
    assert_eq!(last_notes(&f), Some(vec![]));

    // Every start and Check again clears the notes of programs with no plan
    // run: clearing a note that is not there publishes nothing.
    for program in AgentProgram::ALL {
        service.set_plan_note(program, None).await;
    }
    assert_eq!(f.published().len(), before + 2, "no note to clear");
}

/// agy's plan note, as the program service sets it.
fn agy_note() -> PlanNote {
    PlanNote {
        program: AgentProgram::Agy,
        message: "agy's plan limits could not be read. Check again to try again.".into(),
    }
}

/// `f`'s monitor given a key-use note of its own, and agy's plan note set.
async fn noted(f: &Fx) -> (LimitsMonitor, AgyKeyUse) {
    let key = AgyKeyUse::default();
    let m = f.m.clone().with_agy_key_use(key.clone());
    m.set_plan_note(AgentProgram::Agy, Some(plan_unread(AgentProgram::Agy)))
        .await;
    (m, key)
}

/// The plan notes of the last `limits_updated`.
fn last_notes(f: &Fx) -> Option<Vec<PlanNote>> {
    f.published().last().map(|status| status.plan_notes.clone())
}

#[tokio::test]
async fn a_plan_note_is_withheld_once_agy_runs_on_a_key() {
    let f = fx().await;
    let (m, key) = noted(&f).await;
    let before = f.published().len();
    // A turn given a key writes it, and publishes nothing; the next sample
    // publishes the status without the note.
    key.record(true);
    m.sample_now().await;
    assert_eq!(m.status().await.unwrap().plan_notes, []);
    assert_eq!(f.published().len(), before + 1, "an update is published");
    assert_eq!(last_notes(&f), Some(vec![]));
}

#[tokio::test]
async fn the_plan_note_shows_again_when_agy_leaves_its_key() {
    let f = fx().await;
    let (m, key) = noted(&f).await;
    key.record(true);
    m.recheck_holds().await;
    assert_eq!(m.status().await.unwrap().plan_notes, [], "withheld");
    let before = f.published().len();
    key.record(false);
    m.sample_now().await;
    assert_eq!(m.status().await.unwrap().plan_notes, [agy_note()]);
    assert_eq!(f.published().len(), before + 1, "an update is published");
    assert_eq!(last_notes(&f), Some(vec![agy_note()]));
}

/// Pins present behaviour: not known counts as no key.
#[tokio::test]
async fn with_key_use_not_known_the_plan_note_shows() {
    let f = fx().await;
    let (m, key) = noted(&f).await;
    assert_eq!(key.on_key(), None);
    assert_eq!(m.status().await.unwrap().plan_notes, [agy_note()]);
    assert_eq!(last_notes(&f), Some(vec![agy_note()]));
}

/// While agy runs on a key its note is not shown, so setting or clearing it
/// changes nothing a client sees and publishes nothing; it shows at the
/// sample after key use turns false.
#[tokio::test]
async fn a_withheld_note_set_or_cleared_publishes_nothing() {
    let f = fx().await;
    let key = AgyKeyUse::default();
    let m = f.m.clone().with_agy_key_use(key.clone());
    key.record(true);
    m.recheck_holds().await;
    let before = f.published().len();
    let agy = AgentProgram::Agy;
    m.set_plan_note(agy, Some(plan_unread(agy))).await;
    assert_eq!(f.published().len(), before, "a withheld note set");
    m.set_plan_note(agy, None).await;
    assert_eq!(f.published().len(), before, "a withheld note cleared");
    m.set_plan_note(agy, Some(plan_unread(agy))).await;
    assert_eq!(m.status().await.unwrap().plan_notes, [], "withheld");

    key.record(false);
    m.sample_now().await;
    assert_eq!(f.published().len(), before + 1, "shown at the next sample");
    assert_eq!(last_notes(&f), Some(vec![agy_note()]));
}
