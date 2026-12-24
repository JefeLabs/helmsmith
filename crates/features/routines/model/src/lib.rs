//! The routines feature's GPUI-free model: the routines the app holds of the
//! shown runtime, driven by the feature's actions and the daemon's events
//! ([`routines`]), and what the app says of them: the list
//! ([`list_vm`]), its cards ([`card_vm`]), a schedule in words
//! ([`schedule_words`]) and the calendar ([`calendar`]).

pub mod calendar;
pub mod calendar_month_vm;
pub mod calendar_vm;
pub mod card_vm;
pub mod form_vm;
pub mod history_vm;
pub mod list_vm;
pub mod mention;
pub mod notice_vm;
pub mod preview_vm;
pub mod routines;
pub mod schedule_form;
pub mod schedule_words;
pub mod work_vm;
