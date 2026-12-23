//! Routine endpoints.

use chrono::{DateTime, Utc};
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{
    EnabledRequest, Routine, RoutineRun, RoutineRunsPage, RoutineWork, Routines, RunNowAnswer,
    RunNowRequest, RunsSeenRequest, SaveRoutine, ScheduleCheck, ScheduleCheckRequest, ScheduleDays,
    ScheduleRequest, ScheduleSpan,
};

use super::Client;
use crate::error::ClientError;

const ROUTINES: &str = "/v1/routines";

/// A flow type a newer build wrote is read and shown, never sent: the
/// client refuses it before any request.
fn never_newer(save: &SaveRoutine) -> Result<(), ClientError> {
    if save.routine.flow_type.is_newer() {
        return Err(ClientError::Api {
            status: 422,
            code: "bad_routine".into(),
            message: "an unknown flow type is never sent".into(),
        });
    }
    Ok(())
}

impl Client {
    /// Every routine of the runtime, and the flow types it accepts.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 503 `routines_unavailable`, or the
    /// client's own.
    pub async fn routines(&self) -> Result<Routines, ClientError> {
        self.fetch_read(self.http.get(self.url(ROUTINES))).await
    }

    /// Makes a routine.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 422 `bad_routine` or `bad_schedule`
    /// (with the field), 409 `routines_full`, 503 `routines_unavailable`, or
    /// the client's own; a flow type a newer build wrote is refused here,
    /// 422 `bad_routine`, before any request.
    pub async fn create_routine(&self, save: &SaveRoutine) -> Result<Routine, ClientError> {
        never_newer(save)?;
        self.fetch_mutation(self.http.post(self.url(ROUTINES)).json(save))
            .await
    }

    /// Changes a routine, the whole of it.
    ///
    /// # Errors
    /// As [`Client::create_routine`], and 404 `routine_not_found`, 409
    /// `routine_newer`.
    pub async fn update_routine(
        &self,
        id: RoutineId,
        save: &SaveRoutine,
    ) -> Result<Routine, ClientError> {
        never_newer(save)?;
        let url = self.segments_url(ROUTINES, &[&id.to_string()], &[])?;
        self.fetch_mutation(self.http.put(url).json(save)).await
    }

    /// Deletes a routine; its runs are kept for a while.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `routine_not_found`, 503
    /// `routines_unavailable`, or the client's own.
    pub async fn delete_routine(&self, id: RoutineId) -> Result<(), ClientError> {
        let url = self.segments_url(ROUTINES, &[&id.to_string()], &[])?;
        self.send_mutation(self.http.delete(url)).await
    }

    /// Pauses (false) or resumes (true) a routine.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `routine_not_found`, 503
    /// `routines_unavailable`, or the client's own.
    pub async fn set_routine_enabled(
        &self,
        id: RoutineId,
        enabled: bool,
    ) -> Result<Routine, ClientError> {
        let url = self.segments_url(ROUTINES, &[&id.to_string(), "enabled"], &[])?;
        self.fetch_mutation(self.http.post(url).json(&EnabledRequest { enabled }))
            .await
    }

    /// A page of a routine's runs, newest first, older than its run
    /// `before`; `limit` goes up as given.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `routine_not_found` or
    /// `run_not_found`, 503 `routines_unavailable`, or the client's own.
    pub async fn routine_runs(
        &self,
        id: RoutineId,
        before: Option<RoutineRunId>,
        limit: Option<u32>,
    ) -> Result<RoutineRunsPage, ClientError> {
        let before = before.map(|b| b.to_string());
        let limit = limit.map(|l| l.to_string());
        let mut params: Vec<(&str, &str)> = Vec::new();
        if let Some(before) = &before {
            params.push(("before", before));
        }
        if let Some(limit) = &limit {
            params.push(("limit", limit));
        }
        let url = self.segments_url(ROUTINES, &[&id.to_string(), "runs"], &params)?;
        self.fetch_read(self.http.get(url)).await
    }

    /// Which of routine `id`'s runs have work not yet pushed or merged.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `routine_not_found`, 503
    /// `routines_unavailable`, or the client's own.
    pub async fn routine_work(&self, id: RoutineId) -> Result<RoutineWork, ClientError> {
        let url = self.segments_url(ROUTINES, &[&id.to_string(), "work"], &[])?;
        self.fetch_read(self.http.get(url)).await
    }

    /// History was opened: runs up to `until` no longer need the person.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 503 `routines_unavailable`, or the
    /// client's own.
    pub async fn routine_runs_seen(&self, until: DateTime<Utc>) -> Result<(), ClientError> {
        let url = self.segments_url(ROUTINES, &["runs-seen"], &[])?;
        self.send_mutation(self.http.post(url).json(&RunsSeenRequest { until }))
            .await
    }

    /// A person opened the routine.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `routine_not_found`, 503
    /// `routines_unavailable`, or the client's own.
    pub async fn routine_seen(&self, id: RoutineId) -> Result<(), ClientError> {
        let url = self.segments_url(ROUTINES, &[&id.to_string(), "seen"], &[])?;
        self.send_mutation(self.http.post(url).json(&serde_json::json!({})))
            .await
    }

    /// A schedule's check, as a save would make it: its problem is in the
    /// answer, never an error.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 503 `routines_unavailable`, or the
    /// client's own.
    pub async fn check_routine_schedule(
        &self,
        req: &ScheduleCheckRequest,
    ) -> Result<ScheduleCheck, ClientError> {
        let url = self.segments_url(ROUTINES, &["check-schedule"], &[])?;
        self.fetch_mutation(self.http.post(url).json(req)).await
    }

    /// A week of the app's day starts: each routine's due times, the runs
    /// and missed times shown, and each day's facts. The starts go as JSON.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 400 `bad_request`, 503
    /// `routines_unavailable`, or the client's own.
    pub async fn routine_schedule(
        &self,
        starts: &[DateTime<Utc>],
    ) -> Result<ScheduleSpan, ClientError> {
        let url = self.segments_url(ROUTINES, &["schedule"], &[])?;
        let body = ScheduleRequest {
            starts: starts.to_vec(),
        };
        self.fetch_read(self.http.post(url).json(&body)).await
    }

    /// A month of the app's day starts: each day's facts only.
    ///
    /// # Errors
    /// As [`Client::routine_schedule`].
    pub async fn routine_schedule_days(
        &self,
        starts: &[DateTime<Utc>],
    ) -> Result<ScheduleDays, ClientError> {
        let url = self.segments_url(ROUTINES, &["schedule", "days"], &[])?;
        let body = ScheduleRequest {
            starts: starts.to_vec(),
        };
        self.fetch_read(self.http.post(url).json(&body)).await
    }

    /// Runs a routine now, for a person, or with `preview`, says what a run
    /// would be given and starts nothing.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `routine_not_found`, 409
    /// `routine_newer`, `routine_working` or `routine_cap` (with the field
    /// `runs_a_day` for the routine's own cap), 422 `bad_routine`, 503
    /// `routines_unavailable`, or the client's own.
    pub async fn run_routine(
        &self,
        id: RoutineId,
        preview: bool,
    ) -> Result<RunNowAnswer, ClientError> {
        let url = self.segments_url(ROUTINES, &[&id.to_string(), "run"], &[])?;
        self.fetch_mutation(self.http.post(url).json(&RunNowRequest { preview }))
            .await
    }

    /// Cancels a run waiting to start: held, or with its intent queued.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `routine_not_found` or
    /// `run_not_found`, 409 `run_not_held`, 503 `routines_unavailable`, or
    /// the client's own.
    pub async fn cancel_routine_run(
        &self,
        id: RoutineId,
        run: RoutineRunId,
    ) -> Result<RoutineRun, ClientError> {
        let url = self.segments_url(
            ROUTINES,
            &[&id.to_string(), "runs", &run.to_string(), "cancel"],
            &[],
        )?;
        self.fetch_mutation(self.http.post(url).json(&serde_json::json!({})))
            .await
    }
}
