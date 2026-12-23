//! The schedule's fields of a routine's form: When (On demand, a preset or
//! Custom) with each preset's own fields, the zone and If a run is missed;
//! and the schedule's check: an edit of When, its fields, the zone or Runs a
//! day marks the check waiting at once, and `CHECK_PAUSE` after the last
//! such edit the check is sent; only the newest round's answer is taken, its
//! problem under its field, its next runs and warnings in place. Save waits
//! for the newest round; a round that fails lets it through and says so.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, ElementId, Entity, Focusable as _, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    Subscription, Task, TestSupportExt as _, Window,
};
use helmsmith_desktop::views::sheet_menu::{captioned, Menu};
use helmsmith_protocol::routine::{
    DayOfWeek, MissedRuns, RoutineField, ScheduleCheck, ScheduleCheckRequest, EVERY_HOURS,
    MONTHLY_LAST_DAY,
};
use helmsmith_routines_model::form_vm::{
    When, CUSTOM_HELP, CUSTOM_LABEL, MISSED_LABEL, MISSED_ONCE_LABEL, MISSED_SKIP_LABEL,
    WHEN_LABEL, ZONE_LABEL,
};
use helmsmith_routines_model::schedule_form::{
    due_text, CheckRound, PresetDraft, PresetKind, ADD_TIME_LABEL, AT_LABEL, CHECK_FAILED_TEXT,
    EVERY_LABEL, FEWEST_TIMES, FROM_LABEL, MOST_TIMES, NEXT_RUNS_LABEL, ON_DAY_LABEL, ON_LABEL,
    ZONE_FALLBACK_TEXT,
};
use helmsmith_routines_model::schedule_words::{day_text, ON_DEMAND_TEXT};

use crate::app_zone::AppZone;
use crate::link::routines::RoutineCommandsOf;
use crate::link::CommandSource as _;
use crate::views::answered;
use crate::views::routine_form::{line, problem_id, RoutineForm};

/// How long after the last edit of the schedule its check is sent.
pub const CHECK_PAUSE: Duration = Duration::from_millis(300);

/// Element ids of the schedule's parts.
pub const WHEN_ID: &str = "routine-form-when";
pub const CUSTOM_ID: &str = "routine-form-custom";
pub const ZONE_ID: &str = "routine-form-zone";
pub const ZONE_FALLBACK_ID: &str = "routine-form-zone-fallback";
pub const MISSED_ID: &str = "routine-form-missed";
pub const AT_ID: &str = "routine-form-at";
pub const DAY_ID: &str = "routine-form-day";
pub const HOURS_ID: &str = "routine-form-hours";
pub const MONTH_DAY_ID: &str = "routine-form-month-day";
pub const ADD_TIME_ID: &str = "routine-form-add-time";
pub const NEXT_RUNS_ID: &str = "routine-form-next-runs";
pub const CHECK_FAILED_ID: &str = "routine-form-check-failed";

/// Several times a day's box `ix`.
pub fn time_id(ix: usize) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-form-time-{ix}")))
}

/// The button that removes Several times a day's time `ix`.
pub fn remove_time_id(ix: usize) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-form-remove-time-{ix}")))
}

/// Next runs' row `ix`.
pub fn due_id(ix: usize) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-form-due-{ix}")))
}

/// The check's warning `ix`.
pub fn warning_id(ix: usize) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-form-warning-{ix}")))
}

/// When's choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenChoice {
    OnDemand,
    Preset(PresetKind),
    Custom,
}

/// The schedule's part of the form.
pub struct ScheduleParts {
    pub(crate) choice: WhenChoice,
    /// Every preset's fields, kept while another choice is shown.
    pub(crate) preset: PresetDraft,
    pub(crate) custom: Entity<TextareaState>,
    pub(crate) zone: Entity<InputState>,
    pub(crate) at: Entity<InputState>,
    pub(crate) times: Vec<Entity<InputState>>,
    pub(crate) zone_fallback: bool,
    pub(crate) round: CheckRound,
    pub(crate) pause: Option<Task<()>>,
    pub(crate) checking: Option<Task<()>>,
    pub(crate) check: Option<ScheduleCheck>,
    pub(crate) failed: bool,
    pub(crate) _edits: Vec<Subscription>,
}

impl ScheduleParts {
    /// The parts of `when` in `zone`.
    pub fn new(
        when: &When,
        zone: &str,
        zone_fallback: bool,
        window: &mut Window,
        cx: &mut Context<RoutineForm>,
    ) -> Self {
        let (choice, preset, custom_text) = match when {
            When::OnDemand => (
                WhenChoice::OnDemand,
                PresetDraft::new(PresetKind::Daily),
                String::new(),
            ),
            When::Custom(text) => (
                WhenChoice::Custom,
                PresetDraft::new(PresetKind::Daily),
                text.clone(),
            ),
            When::Preset(draft) => (WhenChoice::Preset(draft.kind), draft.clone(), String::new()),
        };
        let custom = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .default_value(custom_text)
        });
        let zone = cx.new(|cx| InputState::new(window, cx).default_value(zone.to_owned()));
        let at = cx.new(|cx| InputState::new(window, cx).default_value(preset.at.clone()));
        let times: Vec<Entity<InputState>> = preset
            .times
            .iter()
            .map(|time| cx.new(|cx| InputState::new(window, cx).default_value(time.clone())))
            .collect();
        let mut edits = vec![
            cx.subscribe(&custom, |form, _, event: &InputEvent, cx| {
                form.on_box(event, cx)
            }),
            cx.subscribe(&zone, |form, _, event: &InputEvent, cx| {
                form.on_box(event, cx)
            }),
            cx.subscribe(&at, |form, _, event: &InputEvent, cx| {
                form.on_box(event, cx)
            }),
        ];
        edits.extend(times.iter().map(|time| {
            cx.subscribe(time, |form, _, event: &InputEvent, cx| {
                form.on_box(event, cx)
            })
        }));
        Self {
            choice,
            preset,
            custom,
            zone,
            at,
            times,
            zone_fallback,
            round: CheckRound::default(),
            pause: None,
            checking: None,
            check: None,
            failed: false,
            _edits: edits,
        }
    }

    /// The When the parts hold, with the boxes as typed.
    pub fn when(&self, cx: &App) -> When {
        match self.choice {
            WhenChoice::OnDemand => When::OnDemand,
            WhenChoice::Custom => When::Custom(self.custom.read(cx).value().to_string()),
            WhenChoice::Preset(kind) => When::Preset(PresetDraft {
                kind,
                at: self.at.read(cx).value().to_string(),
                times: self
                    .times
                    .iter()
                    .map(|time| time.read(cx).value().to_string())
                    .collect(),
                ..self.preset.clone()
            }),
        }
    }

    /// The zone as typed.
    pub fn zone_text(&self, cx: &App) -> String {
        self.zone.read(cx).value().to_string()
    }

    /// Save waits: the newest round is out or waits for its pause, or its
    /// answer found a problem.
    pub fn holds_save(&self) -> bool {
        self.choice != WhenChoice::OnDemand
            && (self.round.waiting()
                || self
                    .check
                    .as_ref()
                    .is_some_and(|check| check.problem.is_some()))
    }
}

impl RoutineForm {
    /// A box of the schedule changed: the check waits from now.
    fn on_box(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) {
            self.schedule_edited(cx);
        }
    }

    /// An edit of When, its fields, the zone or Runs a day: the check waits
    /// from now, and is sent `CHECK_PAUSE` after the last such edit. On
    /// demand sends none and shows no next runs.
    pub(crate) fn schedule_edited(&mut self, cx: &mut Context<Self>) {
        if self.schedule.choice == WhenChoice::OnDemand {
            self.schedule.round = CheckRound::default();
            self.schedule.pause = None;
            self.schedule.checking = None;
            self.schedule.check = None;
            self.schedule.failed = false;
            cx.notify();
            return;
        }
        self.schedule.round.edited();
        let timer = cx.background_executor().timer(CHECK_PAUSE);
        self.schedule.pause = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.schedule.pause = None;
                this.send_check(cx);
            });
        }));
        cx.notify();
    }

    /// Sends the newest round's check. A schedule the app cannot write
    /// sends none: Save then shows the app's own problem.
    pub(crate) fn send_check(&mut self, cx: &mut Context<Self>) {
        let number = self.schedule.round.start();
        let when = self.schedule.when(cx);
        let zone = self.schedule.zone_text(cx);
        let schedule =
            helmsmith_routines_model::schedule_form::schedule_of(&when, &zone, self.draft.missed)
                .ok()
                .flatten();
        let Some(schedule) = schedule else {
            self.schedule.round.take(number);
            self.schedule.check = None;
            cx.notify();
            return;
        };
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            let app_zone = conn
                .given()
                .get::<Rc<dyn AppZone>>()
                .and_then(|zone| zone.name());
            let req = ScheduleCheckRequest {
                schedule,
                runs_a_day: self.draft.runs_a_day.clone(),
                app_zone,
                routine: self.draft.edit_of,
            };
            (
                conn.routine_commands()
                    .map(|commands| commands.check_routine_schedule(req)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.schedule.round.take(number);
            self.schedule.failed = true;
            return;
        };
        tracing::debug!(round = number, "schedule check sent");
        let timer = cx.background_executor().timer(timeout);
        self.schedule.checking = Some(cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| this.check_answered(number, answer, cx));
        }));
    }

    /// Round `number`'s answer: taken only when it is the newest.
    fn check_answered(
        &mut self,
        number: u64,
        answer: Option<Result<ScheduleCheck, crate::link::LinkError>>,
        cx: &mut Context<Self>,
    ) {
        if !self.schedule.round.take(number) {
            return;
        }
        let check = kept_check(number, answer);
        tracing::debug!(
            round = number,
            answered = check.is_some(),
            "schedule check taken"
        );
        self.schedule.failed = check.is_none();
        self.schedule.check = check;
        cx.notify();
    }

    fn set_choice(&mut self, choice: WhenChoice, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedule.choice == choice {
            return;
        }
        self.schedule.choice = choice;
        if choice == WhenChoice::Custom {
            let focus = self.schedule.custom.read(cx).focus_handle(cx);
            focus.focus(window, cx);
        }
        self.schedule_edited(cx);
    }

    fn set_day(&mut self, day: DayOfWeek, _: &mut Window, cx: &mut Context<Self>) {
        self.schedule.preset.day = day;
        self.schedule_edited(cx);
    }

    fn set_hours(&mut self, hours: u8, _: &mut Window, cx: &mut Context<Self>) {
        self.schedule.preset.hours = hours;
        self.schedule_edited(cx);
    }

    fn set_month_day(&mut self, day: u8, _: &mut Window, cx: &mut Context<Self>) {
        self.schedule.preset.month_day = day;
        self.schedule_edited(cx);
    }

    fn set_missed(&mut self, missed: MissedRuns, _: &mut Window, cx: &mut Context<Self>) {
        self.draft.missed = missed;
        cx.notify();
    }

    fn add_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedule.times.len() >= MOST_TIMES {
            return;
        }
        let time = cx.new(|cx| InputState::new(window, cx).default_value("12:00"));
        self.schedule
            ._edits
            .push(cx.subscribe(&time, |form, _, event: &InputEvent, cx| {
                form.on_box(event, cx)
            }));
        self.schedule.times.push(time);
        self.schedule_edited(cx);
    }

    fn remove_time(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.schedule.times.len() > FEWEST_TIMES && ix < self.schedule.times.len() {
            self.schedule.times.remove(ix);
            self.schedule_edited(cx);
        }
    }

    fn when_menu(&self, off: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut items = vec![(WhenChoice::OnDemand, ON_DEMAND_TEXT.to_owned())];
        items.extend(
            PresetKind::ALL
                .into_iter()
                .map(|kind| (WhenChoice::Preset(kind), kind.label().to_owned())),
        );
        items.push((WhenChoice::Custom, CUSTOM_LABEL.to_owned()));
        Menu::choice(
            WHEN_ID,
            items,
            self.schedule.choice,
            |form: &mut Self, choice, window, cx| {
                form.set_choice(choice, window, cx);
            },
        )
        .button(off, cx.entity().downgrade())
        .into_any_element()
    }

    /// The preset's own fields.
    fn preset_fields(
        &self,
        kind: PresetKind,
        off: bool,
        muted: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weak = cx.entity().downgrade();
        let at = |caption| {
            captioned(
                caption,
                div()
                    .id(AT_ID)
                    .test_support()
                    .child(Input::new(&self.schedule.at).disabled(off)),
                muted,
            )
        };
        let row = h_flex().gap_3().items_end();
        match kind {
            PresetKind::Daily | PresetKind::Weekdays => row.child(at(AT_LABEL)).into_any_element(),
            PresetKind::Weekly => row
                .child(captioned(
                    ON_LABEL,
                    Menu::choice(
                        DAY_ID,
                        DayOfWeek::ALL
                            .into_iter()
                            .map(|day| (day, day_text(day).to_owned()))
                            .collect(),
                        self.schedule.preset.day,
                        |form: &mut Self, day, window, cx| form.set_day(day, window, cx),
                    )
                    .button(off, weak),
                    muted,
                ))
                .child(at(AT_LABEL))
                .into_any_element(),
            PresetKind::EveryHours => row
                .child(captioned(
                    EVERY_LABEL,
                    Menu::choice(
                        HOURS_ID,
                        EVERY_HOURS
                            .into_iter()
                            .map(|n| (n, n.to_string()))
                            .collect(),
                        self.schedule.preset.hours,
                        |form: &mut Self, hours, window, cx| form.set_hours(hours, window, cx),
                    )
                    .button(off, weak),
                    muted,
                ))
                .child(at(FROM_LABEL))
                .into_any_element(),
            PresetKind::Monthly => row
                .child(captioned(
                    ON_DAY_LABEL,
                    Menu::choice(
                        MONTH_DAY_ID,
                        (1..=MONTHLY_LAST_DAY).map(|d| (d, d.to_string())).collect(),
                        self.schedule.preset.month_day,
                        |form: &mut Self, day, window, cx| form.set_month_day(day, window, cx),
                    )
                    .button(off, weak),
                    muted,
                ))
                .child(at(AT_LABEL))
                .into_any_element(),
            PresetKind::TimesOfDay => self.times_fields(off, cx),
        }
    }

    fn times_fields(&self, off: bool, cx: &mut Context<Self>) -> AnyElement {
        let removable = self.schedule.times.len() > FEWEST_TIMES;
        let rows = self.schedule.times.iter().enumerate().map(|(ix, time)| {
            let weak = cx.entity().downgrade();
            h_flex()
                .gap_2()
                .child(
                    div()
                        .id(time_id(ix))
                        .test_support()
                        .child(Input::new(time).disabled(off)),
                )
                .when(removable, |this| {
                    this.child(
                        Button::new(remove_time_id(ix))
                            .xsmall()
                            .ghost()
                            .label("×")
                            .disabled(off)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |form, cx| form.remove_time(ix, cx));
                            }),
                    )
                })
        });
        let weak = cx.entity().downgrade();
        v_flex()
            .gap_1()
            .children(rows)
            .when(self.schedule.times.len() < MOST_TIMES, |this| {
                this.child(
                    Button::new(ADD_TIME_ID)
                        .xsmall()
                        .label(ADD_TIME_LABEL)
                        .disabled(off)
                        .on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |form, cx| form.add_time(window, cx));
                        }),
                )
            })
            .into_any_element()
    }

    fn missed_menu(&self, off: bool, cx: &mut Context<Self>) -> AnyElement {
        Menu::choice(
            MISSED_ID,
            vec![
                (MissedRuns::Once, MISSED_ONCE_LABEL.to_owned()),
                (MissedRuns::Skip, MISSED_SKIP_LABEL.to_owned()),
            ],
            self.draft.missed,
            |form: &mut Self, missed, window, cx| form.set_missed(missed, window, cx),
        )
        .button(off, cx.entity().downgrade())
        .into_any_element()
    }

    /// The daemon's problem under `field`, when the newest check found one
    /// and the app's own found none there.
    fn check_problem(&self, field: RoutineField, cx: &App) -> Option<AnyElement> {
        if self.problems.iter().any(|problem| problem.field == field) {
            return None;
        }
        let problem = self.schedule.check.as_ref()?.problem.as_ref()?;
        (problem.field == field).then(|| {
            line(
                problem_id(field),
                problem.message.clone(),
                self.paint(cx).danger,
            )
        })
    }

    /// Next runs, the warnings, and a check that failed.
    fn next_runs(&self, muted: Hsla, cx: &App) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        if let Some(check) = &self.schedule.check {
            if !check.next.is_empty() {
                parts.push(
                    v_flex()
                        .id(NEXT_RUNS_ID)
                        .test_support()
                        .gap_0p5()
                        .child(Label::new(NEXT_RUNS_LABEL).text_xs().text_color(muted))
                        .children(check.next.iter().enumerate().map(|(ix, due)| {
                            line(due_id(ix), due_text(due), self.paint(cx).foreground)
                        }))
                        .into_any_element(),
                );
            }
            parts.extend(check.warnings.iter().enumerate().map(|(ix, warning)| {
                line(
                    warning_id(ix),
                    warning.message.clone(),
                    self.paint(cx).warning,
                )
            }));
        }
        if self.schedule.failed {
            parts.push(line(CHECK_FAILED_ID, CHECK_FAILED_TEXT, muted));
        }
        parts
    }

    /// When, its fields, the zone, If a run is missed, and the check's lines.
    pub(crate) fn schedule_fields(
        &self,
        off: bool,
        muted: Hsla,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts =
            vec![captioned(WHEN_LABEL, self.when_menu(off, cx), muted).into_any_element()];
        match self.schedule.choice {
            WhenChoice::OnDemand => return parts,
            WhenChoice::Preset(kind) => parts.push(self.preset_fields(kind, off, muted, cx)),
            WhenChoice::Custom => parts.push(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .id(CUSTOM_ID)
                            .test_support()
                            .child(Textarea::new(&self.schedule.custom).disabled(off)),
                    )
                    .child(Label::new(CUSTOM_HELP).text_xs().text_color(muted))
                    .into_any_element(),
            ),
        }
        parts.extend(self.problem(RoutineField::Times, cx));
        parts.extend(self.check_problem(RoutineField::Times, cx));
        parts.push(
            captioned(
                ZONE_LABEL,
                div()
                    .id(ZONE_ID)
                    .test_support()
                    .child(Input::new(&self.schedule.zone).disabled(off)),
                muted,
            )
            .into_any_element(),
        );
        if self.schedule.zone_fallback {
            parts.push(line(ZONE_FALLBACK_ID, ZONE_FALLBACK_TEXT, muted));
        }
        parts.extend(self.problem(RoutineField::Zone, cx));
        parts.extend(self.check_problem(RoutineField::Zone, cx));
        parts.push(captioned(MISSED_LABEL, self.missed_menu(off, cx), muted).into_any_element());
        parts.extend(self.next_runs(muted, cx));
        parts
    }
}

/// A check's answer, or none when it was refused or did not come; a failure
/// is logged by its class.
fn kept_check(
    number: u64,
    answer: Option<Result<ScheduleCheck, crate::link::LinkError>>,
) -> Option<ScheduleCheck> {
    match answer {
        Some(Ok(check)) => Some(check),
        Some(Err(error)) => {
            tracing::warn!(round = number, error = %error.logged(), "schedule check refused");
            None
        }
        None => {
            tracing::warn!(round = number, "schedule check: no answer in time");
            None
        }
    }
}
