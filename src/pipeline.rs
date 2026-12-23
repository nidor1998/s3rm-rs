//! Deletion pipeline orchestrator.
//!
//! Adapted from s3sync's `pipeline/mod.rs`. This is the core orchestrator that
//! creates and connects all pipeline stages: List → Filter → Delete → Terminate.
//!
//! The pipeline uses streaming architecture with bounded async channels between
//! stages to minimize memory usage. Multiple ObjectDeleter workers run concurrently
//! using an MPMC (multi-producer, multi-consumer) channel pattern.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_channel::Receiver;
use tokio::task::{AbortHandle, JoinError, JoinHandle};
use tracing::{debug, error, info, warn};

use crate::config::Config;
use crate::deleter::{ObjectDeleter, ReportingActivity};
use crate::filters::user_defined::UserDefinedFilter;
use crate::filters::{
    DeleteMarkerOnlyFilter, ExcludeRegexFilter, IncludeRegexFilter, KeepLatestOnlyFilter,
    LargerSizeFilter, MtimeAfterFilter, MtimeBeforeFilter, ObjectFilter, SmallerSizeFilter,
};
use crate::lister::ObjectLister;
use crate::safety::SafetyChecker;
use crate::stage::Stage;
use crate::storage::{self, Storage};
use crate::terminator::Terminator;
use crate::types::event_callback::{EventData, EventType};
use crate::types::token::PipelineCancellationToken;
use crate::types::{DeletionStatistics, DeletionStats, DeletionStatsReport, S3Object};

/// How long `run()` keeps waiting for the pipeline to wind down after it has
/// been cancelled, and then how long it waits for the stages it aborts to stop.
///
/// Stages that observe the cancellation token stop almost immediately, and a
/// stage that fails cancels the token just before its error is recorded, so
/// the first wait only has to cover that hand-off. A stage still running after
/// it is busy in something that does not observe the token and is aborted. An
/// aborted stage stops at its next await point, which the second wait covers;
/// only a stage that does not yield at all (a callback blocking its thread)
/// outlasts both.
///
/// A delete worker that is reporting the results of a deletion it has already
/// carried out is the exception to the first wait: it is given this long for
/// each result, not for all of them, and is not stopped in the middle (see
/// `wait_for_shutdown_grace_period`).
const STAGE_SHUTDOWN_GRACE_PERIOD: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_millis(200)
} else {
    std::time::Duration::from_secs(3)
};

/// A pipeline stage's own task together with the task that supervises it.
struct StageSupervisor {
    /// Waits for the stage task and records its result. Resolves to `true`
    /// when the stage task was aborted, so it had no result to record.
    supervisor: JoinHandle<bool>,
    /// Aborts the stage task. The supervisor is left running, so the result
    /// of a stage that had already finished is still recorded, and the
    /// supervisor only finishes once the stage task has really stopped.
    stage: AbortHandle,
}

/// Whether every stage had stopped by the time `execute_pipeline` returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StagesOutcome {
    /// Every stage finished or was stopped.
    Stopped,
    /// At least one aborted stage had not reached an await point by the stop
    /// deadline and is still running (a callback that blocks its thread).
    StillRunning,
}

/// The core deletion pipeline orchestrator.
///
/// Adapted from s3sync's Pipeline struct, simplified for deletion-only operations:
/// - Single target storage (no source needed)
/// - Safety checks (confirmation prompts, dry-run) before execution
/// - ObjectDeleter workers instead of ObjectSyncer workers
///
/// ## Pipeline stages
///
/// ```text
/// ObjectLister → [Filters] → ObjectDeleter Workers (MPMC) → Terminator
/// ```
///
/// ## Usage
///
/// ```no_run
/// # // Example (will not actually run without AWS credentials)
/// # async fn example() {
/// # use s3rm_rs::{Config, DeletionPipeline, create_pipeline_cancellation_token};
/// # let config: Config = todo!();
/// let cancellation_token = create_pipeline_cancellation_token();
/// let mut pipeline = DeletionPipeline::new(config, cancellation_token).await;
/// pipeline.close_stats_sender();
/// pipeline.run().await;
/// if pipeline.has_error() {
///     eprintln!("{:?}", pipeline.get_errors_and_consume().unwrap()[0]);
/// }
/// # }
/// ```
pub struct DeletionPipeline {
    config: Config,
    target: Storage,
    cancellation_token: PipelineCancellationToken,
    stats_receiver: Receiver<DeletionStatistics>,
    has_error: Arc<AtomicBool>,
    has_panic: Arc<AtomicBool>,
    has_warning: Arc<AtomicBool>,
    errors: Arc<Mutex<VecDeque<anyhow::Error>>>,
    ready: bool,
    prerequisites_checked: bool,
    deletion_stats_report: Arc<DeletionStatsReport>,
    /// Handles of the tasks that supervise the lister, filter and deleter
    /// stages and record their errors. Awaited before the pipeline reports
    /// its result, so that no stage failure is recorded after `run()` returns.
    stage_supervisors: Mutex<Vec<StageSupervisor>>,
    /// Shared with the delete workers, which mark in it when they are
    /// reporting the results of a deletion. A worker doing so is not aborted
    /// after a cancellation as long as it keeps making progress.
    reporting_activity: Arc<ReportingActivity>,
}

impl DeletionPipeline {
    /// Create a new DeletionPipeline.
    ///
    /// Initializes the S3 storage, stats channel, and error tracking.
    /// The pipeline is ready to run after creation.
    pub async fn new(config: Config, cancellation_token: PipelineCancellationToken) -> Self {
        let has_warning = Arc::new(AtomicBool::new(false));

        // Create unbounded stats channel (same as s3sync)
        let (stats_sender, stats_receiver) = async_channel::unbounded();

        // Create target storage
        let target = storage::create_storage(
            config.clone(),
            cancellation_token.clone(),
            stats_sender,
            has_warning.clone(),
        )
        .await;

        Self {
            config,
            target,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        }
    }

    /// Run the deletion pipeline.
    ///
    /// 1. Fire PIPELINE_START event
    /// 2. Check prerequisites (safety confirmation)
    /// 3. Execute pipeline stages (list → filter → delete → terminate)
    /// 4. Shutdown and fire PIPELINE_END / PIPELINE_ERROR events
    pub async fn run(&mut self) {
        assert!(self.ready, "DeletionPipeline::run() called more than once");
        self.ready = false;

        // Fire PIPELINE_START event
        self.config
            .event_manager
            .trigger_event(EventData::new(EventType::PIPELINE_START))
            .await;

        // Check prerequisites (confirmation prompt, safety checks, versioning)
        // Skip if already checked via explicit check_prerequisites() call.
        if !self.prerequisites_checked {
            if let Err(e) = self.check_prerequisites().await {
                self.record_error(e);
                self.shutdown();
                self.fire_completion_events().await;
                return;
            }
        }

        // Run the pipeline stages
        let stages = self.execute_pipeline().await;

        // Shutdown
        self.shutdown();

        // Fire completion events. A stage that could not be stopped is most
        // likely inside the event callback and still holds its lock, which
        // the completion events need as well: do not wait for it indefinitely.
        if stages == StagesOutcome::StillRunning {
            let fired =
                tokio::time::timeout(STAGE_SHUTDOWN_GRACE_PERIOD, self.fire_completion_events())
                    .await;
            if fired.is_err() {
                warn!(
                    "the pipeline completion events could not be delivered within {:?},                      because a stage that could not be stopped is still using the event                      callback; the remaining events are dropped.",
                    STAGE_SHUTDOWN_GRACE_PERIOD
                );
            }
        } else {
            self.fire_completion_events().await;
        }
    }

    /// Check if any error occurred during the pipeline execution.
    pub fn has_error(&self) -> bool {
        self.has_error.load(Ordering::SeqCst)
    }

    /// Check if any spawned task panicked during the pipeline execution.
    pub fn has_panic(&self) -> bool {
        self.has_panic.load(Ordering::SeqCst)
    }

    /// Check if any warning occurred during the pipeline execution.
    pub fn has_warning(&self) -> bool {
        self.has_warning.load(Ordering::SeqCst)
    }

    /// Consume and return all accumulated errors.
    ///
    /// Returns `None` if no errors occurred.
    pub fn get_errors_and_consume(&self) -> Option<Vec<anyhow::Error>> {
        if !self.has_error() {
            return None;
        }
        let mut error_list = self
            .errors
            .lock()
            .expect("error list mutex poisoned: a pipeline task panicked while holding the lock");
        let mut errors = Vec::with_capacity(error_list.len());
        while let Some(e) = error_list.pop_front() {
            errors.push(e);
        }
        Some(errors)
    }

    /// Get error messages without consuming them.
    ///
    /// Returns `None` if no errors occurred.
    pub fn get_error_messages(&self) -> Option<Vec<String>> {
        if !self.has_error() {
            return None;
        }
        let error_list = self
            .errors
            .lock()
            .expect("error list mutex poisoned: a pipeline task panicked while holding the lock");
        Some(error_list.iter().map(|e| e.to_string()).collect())
    }

    /// Get the stats receiver for progress reporting.
    ///
    /// The progress reporter reads from this channel to display
    /// real-time deletion progress.
    pub fn get_stats_receiver(&self) -> Receiver<DeletionStatistics> {
        self.stats_receiver.clone()
    }

    /// Get a snapshot of the current deletion statistics.
    pub fn get_deletion_stats(&self) -> DeletionStats {
        self.deletion_stats_report.snapshot()
    }

    /// Close the stats sender to signal the progress reporter to finish.
    ///
    /// Call this before `run()` if you don't need progress reporting,
    /// to free the stats channel resources.
    pub fn close_stats_sender(&self) {
        self.target.get_stats_sender().close();
    }

    // -----------------------------------------------------------------------
    // Internal methods
    // -----------------------------------------------------------------------

    /// Check safety prerequisites before running the pipeline.
    ///
    /// This includes the confirmation prompt, dry-run check, force flag,
    /// and versioning validation. Call this before `run()` if you need
    /// to perform actions (e.g., starting a progress indicator) between
    /// the confirmation prompt and pipeline execution.
    ///
    /// If not called explicitly, `run()` will call it automatically.
    pub async fn check_prerequisites(&mut self) -> Result<()> {
        // Config files that would be ignored could lead to another storage. Check them before
        // the prompt, so that the user does not confirm a deletion with wrong settings.
        if let Some(client_config) = &self.config.target_client_config {
            client_config.check_profile_files().await?;
        }

        // Safety checks (confirmation prompt, dry-run, force flag)
        let checker = SafetyChecker::new(&self.config);
        checker.check_before_deletion()?;

        // --keep-latest-only requires --delete-all-versions. The CLI enforces
        // this via clap's `requires`, but the library API can construct Config
        // directly, so validate at runtime to prevent a silent no-op.
        if self.config.filter_config.keep_latest_only && !self.config.delete_all_versions {
            return Err(anyhow::anyhow!(
                "--keep-latest-only requires --delete-all-versions."
            ));
        }

        // --filter-delete-marker-only requires --delete-all-versions. The CLI
        // enforces this via clap's `requires`, but the library API can construct
        // Config directly, so validate at runtime to prevent a silent no-op.
        if self.config.filter_config.delete_marker_only && !self.config.delete_all_versions {
            return Err(anyhow::anyhow!(
                "--filter-delete-marker-only requires --delete-all-versions."
            ));
        }

        // --if-match is incompatible with --delete-all-versions. S3 does not
        // support If-Match conditional headers when deleting by version_id
        // (returns NotImplemented). The CLI enforces this via clap's
        // `conflicts_with`, but validate at runtime for library API users.
        if self.config.if_match && self.config.delete_all_versions {
            return Err(anyhow::anyhow!(
                "--if-match cannot be used with --delete-all-versions. \
                 S3 does not support If-Match conditional headers when deleting by version ID."
            ));
        }

        // If delete_all_versions is set but the bucket is not versioned:
        //   - With --keep-latest-only: error out (versioning required).
        //   - Otherwise: silently clear the flag and proceed with normal deletion
        //     (Requirement 5.6).
        if self.config.delete_all_versions {
            let versioning_enabled = self.target.is_versioning_enabled().await?;
            if !versioning_enabled {
                // --keep-latest-only cannot be used on a non-versioned bucket.
                if self.config.filter_config.keep_latest_only {
                    return Err(anyhow::anyhow!(
                        "--keep-latest-only cannot be used on a non-versioned bucket."
                    ));
                }
                // --filter-delete-marker-only cannot be used on a non-versioned
                // bucket. Error out rather than silently clearing
                // delete_all_versions, which would turn this into a confusing
                // no-op.
                if self.config.filter_config.delete_marker_only {
                    return Err(anyhow::anyhow!(
                        "--filter-delete-marker-only cannot be used on a non-versioned bucket."
                    ));
                }
                self.config.delete_all_versions = false;
            }
        }

        self.prerequisites_checked = true;
        Ok(())
    }

    /// Wait until the stages still running after a cancellation are to be aborted.
    ///
    /// That is `STAGE_SHUTDOWN_GRACE_PERIOD` after the cancellation, with one
    /// exception. A delete worker that already holds the outcome of a deletion
    /// reports it object by object (log, statistics, event callback) without
    /// observing the token, which can take longer than the grace period for a
    /// large batch and a slow callback. Aborting it would leave objects that
    /// really were deleted out of the statistics and the event stream.
    ///
    /// So when the grace period is over the delete workers are not aborted but
    /// asked to stop, which each of them does by itself, and only while it is
    /// not reporting (see `ReportingActivity`). This returns once they have
    /// all stopped, which is at once unless one of them is reporting. The
    /// workers still running by then are waited for only as long as there is
    /// progress:
    ///
    /// - reporting workers, until no result has been reported for a whole
    ///   grace period (a blocked callback);
    /// - a worker that is not reporting and has not stopped either (it has not
    ///   reached an await point since it was asked to), until a whole grace
    ///   period after it was asked to stop. It may be about to report results.
    async fn wait_for_shutdown_grace_period(&self) {
        self.cancellation_token.cancelled().await;

        let activity = &self.reporting_activity;
        let poll_interval = STAGE_SHUTDOWN_GRACE_PERIOD / 20;
        let earliest_abort = tokio::time::Instant::now() + STAGE_SHUTDOWN_GRACE_PERIOD;
        let mut last_progress = activity.progress();
        let mut last_progress_at = tokio::time::Instant::now();
        let mut stop_requested_at = None;

        loop {
            // The order matters: see `ReportingActivity::progress`.
            let reporting = activity.reporting();
            let running = activity.running();
            let progress = activity.progress();
            let now = tokio::time::Instant::now();

            if progress != last_progress {
                last_progress = progress;
                last_progress_at = now;
            }

            if now >= earliest_abort {
                let stop_requested_at = *stop_requested_at.get_or_insert_with(|| {
                    activity.request_stop();
                    now
                });

                // A worker that is not reporting is given the grace period
                // from the stop request, as it cannot have acted on it before.
                let waiting_since = if running > reporting {
                    last_progress_at.max(stop_requested_at)
                } else {
                    last_progress_at
                };
                if running == 0 || now.duration_since(waiting_since) >= STAGE_SHUTDOWN_GRACE_PERIOD
                {
                    return;
                }
            }

            tokio::time::sleep(poll_interval).await;
        }
    }

    /// Execute the pipeline stages: list → filter → delete → terminate.
    async fn execute_pipeline(&self) -> StagesOutcome {
        // Stage 1: List objects
        let listed_objects = self.list_target();

        // Stage 2: Chain filter stages
        let filtered_objects = self.filter_objects(listed_objects);

        // Stage 3: Spawn deletion workers
        let deleted_objects = self.delete_objects(filtered_objects);

        // Stage 4: Terminate (drain final output)
        let terminator_handle = self.terminate(deleted_objects);

        let supervisors = std::mem::take(
            &mut *self
                .stage_supervisors
                .lock()
                .expect("stage supervisor list mutex poisoned"),
        );
        let stage_tasks: Vec<AbortHandle> = supervisors.iter().map(|s| s.stage.clone()).collect();

        // The waits below are unbounded only while the pipeline is running
        // normally. Once it is cancelled, a stage that does not observe the
        // token while busy (a blocked callback, a stalled S3 request) would
        // keep `run()` from ever returning, so after a grace period every stage
        // still running is aborted. Aborting a stage that has already finished
        // does nothing, so its result is still recorded by its supervisor.
        let grace_period = self.wait_for_shutdown_grace_period();
        tokio::pin!(grace_period);
        let abort_stages = || {
            for stage_task in &stage_tasks {
                stage_task.abort();
            }
            tokio::time::Instant::now() + STAGE_SHUTDOWN_GRACE_PERIOD
        };
        // Set once the stages have been aborted: until when to wait for them.
        let mut stop_deadline = None;

        // Wait for the terminator to finish (all upstream stages complete)
        let mut terminator_handle = terminator_handle;
        let terminator_result = tokio::select! {
            biased;
            join_result = &mut terminator_handle => join_result,
            _ = &mut grace_period => {
                stop_deadline = Some(abort_stages());
                // The terminator only ever waits on its channel, so the abort
                // takes effect immediately.
                terminator_handle.abort();
                terminator_handle.await
            }
        };
        if let Err(e) = terminator_result
            && !e.is_cancelled()
        {
            self.has_panic.store(true, Ordering::SeqCst);
            error!("terminator task panicked: {}", e);
            self.record_error(anyhow::anyhow!("terminator task panicked: {}", e));
        }

        // Wait for every stage supervisor. A stage's output channel closes (which
        // is what lets the terminator finish) before its supervisor has recorded
        // the stage's error, so without this wait a failure could be recorded
        // only after `run()` had already reported success.
        let mut aborted = 0usize;
        let mut unresponsive = 0usize;

        for StageSupervisor { mut supervisor, .. } in supervisors {
            let finished_in_time = if stop_deadline.is_some() {
                None
            } else {
                tokio::select! {
                    biased;
                    join_result = &mut supervisor => Some(join_result),
                    _ = &mut grace_period => {
                        stop_deadline = Some(abort_stages());
                        None
                    }
                }
            };

            // The stages have been aborted. A supervisor finishes as soon as its
            // stage task has stopped, having recorded the result of a stage that
            // finished on its own, so waiting for it means that the stage neither
            // runs nor records anything once `run()` has returned. The exception
            // is a stage that does not reach an await point before the deadline:
            // its supervisor is aborted, so nothing is added to the error list
            // later, but the stage itself runs on until it next yields.
            let join_result = match (finished_in_time, stop_deadline) {
                (Some(join_result), _) => join_result,
                (None, Some(deadline)) => {
                    match tokio::time::timeout_at(deadline, &mut supervisor).await {
                        Ok(join_result) => join_result,
                        Err(_) => {
                            supervisor.abort();
                            supervisor.await
                        }
                    }
                }
                (None, None) => {
                    unreachable!("the stop deadline is set when the grace period expires")
                }
            };

            match join_result {
                Ok(false) => {}
                Ok(true) => aborted += 1,
                Err(e) if e.is_cancelled() => unresponsive += 1,
                Err(e) => {
                    self.cancellation_token.cancel();
                    self.has_panic.store(true, Ordering::SeqCst);
                    error!("pipeline stage supervisor task panicked: {}", e);
                    self.record_error(anyhow::anyhow!(
                        "pipeline stage supervisor task panicked: {}",
                        e
                    ));
                }
            }
        }

        if aborted + unresponsive > 0 {
            // Whatever the aborted stages were doing is not reflected in the
            // statistics or the events (a DeleteObjects request that was in
            // flight may still be carried out by S3), so the run must not look
            // clean to a caller that only checks the flags.
            self.has_warning.store(true, Ordering::SeqCst);
            warn!(
                "{} pipeline stage(s) did not stop within {:?} after the pipeline was \
                 cancelled and were aborted; their results are discarded, so the \
                 statistics may be incomplete.",
                aborted + unresponsive,
                STAGE_SHUTDOWN_GRACE_PERIOD
            );
        }
        if unresponsive > 0 {
            warn!(
                "{} of the aborted stage(s) had still not stopped {:?} later (for example \
                 a callback that blocks its thread) and may run on until they next yield.",
                unresponsive, STAGE_SHUTDOWN_GRACE_PERIOD
            );
        }

        // Promote warnings to errors if configured (checked once after all workers complete)
        if self.config.warn_as_error && self.has_warning.load(Ordering::SeqCst) {
            self.record_error(anyhow::anyhow!(
                "warnings promoted to errors (--warn-as-error)"
            ));
        }

        if unresponsive > 0 {
            StagesOutcome::StillRunning
        } else {
            StagesOutcome::Stopped
        }
    }

    /// Record an error and set the error flag.
    fn record_error(&self, error: anyhow::Error) {
        self.has_error.store(true, Ordering::SeqCst);
        self.errors
            .lock()
            .expect("error list mutex poisoned: a pipeline task panicked while holding the lock")
            .push_back(error);
    }

    /// Shutdown: close stats sender.
    fn shutdown(&self) {
        self.close_stats_sender();
    }

    /// Fire PIPELINE_END or PIPELINE_ERROR events.
    async fn fire_completion_events(&self) {
        if self.has_error() {
            let unknown = "Unknown error".to_string();
            let mut event_data = EventData::new(EventType::PIPELINE_ERROR);
            event_data.message = Some(
                self.get_error_messages()
                    .unwrap_or_default()
                    .first()
                    .unwrap_or(&unknown)
                    .to_string(),
            );
            self.config.event_manager.trigger_event(event_data).await;
        }

        if self.cancellation_token.is_cancelled() {
            let mut event_data = EventData::new(EventType::DELETE_CANCEL);
            event_data.message = Some("Pipeline was cancelled".to_string());
            self.config.event_manager.trigger_event(event_data).await;
        }

        self.config
            .event_manager
            .trigger_event(EventData::new(EventType::PIPELINE_END))
            .await;
    }

    // -----------------------------------------------------------------------
    // Stage creation helpers (adapted from s3sync)
    // -----------------------------------------------------------------------

    /// Create an SPSC (single-producer, single-consumer) stage.
    ///
    /// Returns the Stage and the next stage's receiver.
    /// Used for filter stages where one task reads and one task writes.
    fn create_spsc_stage(
        &self,
        previous_stage_receiver: Option<Receiver<S3Object>>,
        has_warning: Arc<AtomicBool>,
    ) -> (Stage, Receiver<S3Object>) {
        let (sender, next_stage_receiver) =
            async_channel::bounded::<S3Object>(self.config.object_listing_queue_size as usize);

        let stage = Stage::new(
            self.config.clone(),
            dyn_clone::clone_box(&*self.target),
            previous_stage_receiver,
            Some(sender),
            self.cancellation_token.clone(),
            has_warning,
        );

        (stage, next_stage_receiver)
    }

    /// Create an MPMC (multi-producer, multi-consumer) stage.
    ///
    /// Takes shared sender and receiver channels. Used for ObjectDeleter workers
    /// where multiple workers share the same input and output channels.
    fn create_mpmc_stage(
        &self,
        sender: async_channel::Sender<S3Object>,
        receiver: Receiver<S3Object>,
        has_warning: Arc<AtomicBool>,
    ) -> Stage {
        Stage::new(
            self.config.clone(),
            dyn_clone::clone_box(&*self.target),
            Some(receiver),
            Some(sender),
            self.cancellation_token.clone(),
            has_warning,
        )
    }

    /// Spawn a filter stage task with error handling.
    ///
    /// Uses the double-spawn pattern from s3sync to catch panics.
    fn spawn_filter(&self, filter: Box<dyn ObjectFilter + Send + Sync>) {
        let has_error = self.has_error.clone();
        let has_panic = self.has_panic.clone();
        let error_list = self.errors.clone();
        let cancellation_token = self.cancellation_token.clone();

        self.supervise_stage(async move { filter.filter().await }, move |join_result| {
            match join_result {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    cancellation_token.cancel();
                    has_error.store(true, Ordering::SeqCst);
                    error!("filter stage failed: {}", e);
                    error_list
                        .lock()
                        .expect("error list mutex poisoned")
                        .push_back(e);
                }
                Err(e) => {
                    cancellation_token.cancel();
                    has_error.store(true, Ordering::SeqCst);
                    has_panic.store(true, Ordering::SeqCst);
                    error!("filter task panicked: {}", e);
                    error_list
                        .lock()
                        .expect("error list mutex poisoned")
                        .push_back(anyhow::anyhow!("filter task panicked: {}", e));
                }
            }
        });
    }

    /// Spawn a stage on its own task, plus a supervisor task that hands the
    /// stage's result to `record_result`, and remember both so that
    /// `execute_pipeline` can wait for the stage and abort it if it has to.
    ///
    /// The stage runs on a task of its own so that a panic in it is caught.
    /// `record_result` is not called for a stage that was aborted.
    fn supervise_stage<F, R>(&self, stage: F, record_result: R)
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
        R: FnOnce(Result<F::Output, JoinError>) + Send + 'static,
    {
        self.supervise_stoppable_stage(async move { Some(stage.await) }, record_result);
    }

    /// Like `supervise_stage`, for a stage that can also stop by itself when
    /// asked to, without a result: it then resolves to `None`, and is treated
    /// exactly like a stage that was aborted.
    fn supervise_stoppable_stage<F, T, R>(&self, stage: F, record_result: R)
    where
        F: Future<Output = Option<T>> + Send + 'static,
        T: Send + 'static,
        R: FnOnce(Result<T, JoinError>) + Send + 'static,
    {
        let stage_task = tokio::spawn(stage);
        let stage = stage_task.abort_handle();
        let supervisor = tokio::spawn(async move {
            match stage_task.await {
                Ok(None) => true,
                Err(e) if e.is_cancelled() => true,
                Ok(Some(output)) => {
                    record_result(Ok(output));
                    false
                }
                Err(e) => {
                    record_result(Err(e));
                    false
                }
            }
        });
        self.stage_supervisors
            .lock()
            .expect("stage supervisor list mutex poisoned")
            .push(StageSupervisor { supervisor, stage });
    }

    // -----------------------------------------------------------------------
    // Pipeline stages
    // -----------------------------------------------------------------------

    /// Stage 1: Spawn the ObjectLister to list target objects.
    fn list_target(&self) -> Receiver<S3Object> {
        let (stage, receiver) = self.create_spsc_stage(None, self.has_warning.clone());

        let max_keys = self.config.max_keys;
        let has_error = self.has_error.clone();
        let has_panic = self.has_panic.clone();
        let error_list = self.errors.clone();
        let cancellation_token = self.cancellation_token.clone();

        let lister = ObjectLister::new(stage);
        self.supervise_stage(
            async move { lister.list_target(max_keys).await },
            move |join_result| match join_result {
                Ok(Ok(())) => {
                    debug!("object lister completed successfully.");
                }
                Ok(Err(e)) => {
                    cancellation_token.cancel();
                    has_error.store(true, Ordering::SeqCst);
                    error!("object lister failed: {}", e);
                    error_list
                        .lock()
                        .expect("error list mutex poisoned")
                        .push_back(e);
                }
                Err(e) => {
                    cancellation_token.cancel();
                    has_error.store(true, Ordering::SeqCst);
                    has_panic.store(true, Ordering::SeqCst);
                    error!("object lister task panicked: {}", e);
                    error_list
                        .lock()
                        .expect("error list mutex poisoned")
                        .push_back(anyhow::anyhow!("object lister task panicked: {}", e));
                }
            },
        );

        receiver
    }

    /// Stage 2: Chain filter stages based on configuration.
    ///
    /// Each filter is conditionally inserted only if its corresponding
    /// configuration is set. Filters are chained in this order:
    /// 1. MtimeBeforeFilter
    /// 2. MtimeAfterFilter
    /// 1. DeleteMarkerOnlyFilter
    /// 2. MtimeBeforeFilter
    /// 3. MtimeAfterFilter
    /// 4. SmallerSizeFilter
    /// 5. LargerSizeFilter
    /// 6. IncludeRegexFilter
    /// 7. ExcludeRegexFilter
    /// 8. KeepLatestOnlyFilter
    /// 9. UserDefinedFilter (Lua/Rust callback)
    fn filter_objects(&self, objects_list: Receiver<S3Object>) -> Receiver<S3Object> {
        let mut previous_stage_receiver = objects_list;

        // DeleteMarkerOnlyFilter (first — eliminates non-markers early)
        if self.config.filter_config.delete_marker_only {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());
            self.spawn_filter(Box::new(DeleteMarkerOnlyFilter::new(stage)));
            previous_stage_receiver = new_receiver;
        }

        // MtimeBeforeFilter
        if self.config.filter_config.before_time.is_some() {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());
            self.spawn_filter(Box::new(MtimeBeforeFilter::new(stage)));
            previous_stage_receiver = new_receiver;
        }

        // MtimeAfterFilter
        if self.config.filter_config.after_time.is_some() {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());
            self.spawn_filter(Box::new(MtimeAfterFilter::new(stage)));
            previous_stage_receiver = new_receiver;
        }

        // SmallerSizeFilter
        if self.config.filter_config.smaller_size.is_some() {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());
            self.spawn_filter(Box::new(SmallerSizeFilter::new(stage)));
            previous_stage_receiver = new_receiver;
        }

        // LargerSizeFilter
        if self.config.filter_config.larger_size.is_some() {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());
            self.spawn_filter(Box::new(LargerSizeFilter::new(stage)));
            previous_stage_receiver = new_receiver;
        }

        // IncludeRegexFilter
        if self.config.filter_config.include_regex.is_some() {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());
            self.spawn_filter(Box::new(IncludeRegexFilter::new(stage)));
            previous_stage_receiver = new_receiver;
        }

        // ExcludeRegexFilter
        if self.config.filter_config.exclude_regex.is_some() {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());
            self.spawn_filter(Box::new(ExcludeRegexFilter::new(stage)));
            previous_stage_receiver = new_receiver;
        }

        // KeepLatestOnlyFilter
        if self.config.filter_config.keep_latest_only {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());
            self.spawn_filter(Box::new(KeepLatestOnlyFilter::new(stage)));
            previous_stage_receiver = new_receiver;
        }

        // UserDefinedFilter (Lua/Rust callback)
        // Only insert this stage when a filter callback is registered.
        // UserDefinedFilter has its own filter() method (not ObjectFilter trait),
        // so we spawn it directly instead of via spawn_filter().
        if self.config.filter_manager.is_callback_registered() {
            let (stage, new_receiver) =
                self.create_spsc_stage(Some(previous_stage_receiver), self.has_warning.clone());

            let has_error = self.has_error.clone();
            let has_panic = self.has_panic.clone();
            let error_list = self.errors.clone();
            let cancellation_token = self.cancellation_token.clone();

            let filter = UserDefinedFilter::new(stage);
            self.supervise_stage(async move { filter.filter().await }, move |join_result| {
                match join_result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        cancellation_token.cancel();
                        has_error.store(true, Ordering::SeqCst);
                        error!("user defined filter failed: {}", e);
                        error_list
                            .lock()
                            .expect("error list mutex poisoned")
                            .push_back(e);
                    }
                    Err(e) => {
                        cancellation_token.cancel();
                        has_error.store(true, Ordering::SeqCst);
                        has_panic.store(true, Ordering::SeqCst);
                        error!("user defined filter task panicked: {}", e);
                        error_list
                            .lock()
                            .unwrap()
                            .push_back(anyhow::anyhow!("user defined filter panicked: {}", e));
                    }
                }
            });

            previous_stage_receiver = new_receiver;
        }

        previous_stage_receiver
    }

    /// Stage 3: Spawn ObjectDeleter workers using MPMC pattern.
    ///
    /// Creates a shared input channel and spawns `worker_size` concurrent
    /// ObjectDeleter workers, each reading from the same channel.
    fn delete_objects(&self, objects_to_be_deleted: Receiver<S3Object>) -> Receiver<S3Object> {
        let (sender, next_stage_receiver) =
            async_channel::bounded::<S3Object>(self.config.object_listing_queue_size as usize);
        let delete_counter = Arc::new(AtomicU64::new(0));

        for worker_index in 0..self.config.worker_size {
            let stage = self.create_mpmc_stage(
                sender.clone(),
                objects_to_be_deleted.clone(),
                self.has_warning.clone(),
            );

            let worker_activity = self.reporting_activity.worker();
            let mut object_deleter = ObjectDeleter::new(
                stage,
                worker_index,
                self.deletion_stats_report.clone(),
                delete_counter.clone(),
            )
            .with_reporting_activity(worker_activity.clone());

            let has_error = self.has_error.clone();
            let has_panic = self.has_panic.clone();
            let error_list = self.errors.clone();
            let cancellation_token = self.cancellation_token.clone();

            // The worker stops by itself when it is asked to after a
            // cancellation, so that it is never stopped while it is reporting
            // the results of a deletion.
            self.supervise_stoppable_stage(
                worker_activity.run(async move { object_deleter.delete().await }),
                move |join_result| match join_result {
                    Ok(Ok(())) => {
                        debug!(worker_index, "delete worker completed successfully.");
                    }
                    Ok(Err(e)) => {
                        // Check if this is a cancellation (e.g. max-delete threshold)
                        if crate::types::error::is_cancelled_error(&e) {
                            info!(worker_index, "delete worker cancelled.");
                        } else {
                            cancellation_token.cancel();
                            has_error.store(true, Ordering::SeqCst);
                            error!(worker_index, "delete worker failed: {}", e);
                            error_list
                                .lock()
                                .expect("error list mutex poisoned")
                                .push_back(e);
                        }
                    }
                    Err(e) => {
                        cancellation_token.cancel();
                        has_error.store(true, Ordering::SeqCst);
                        has_panic.store(true, Ordering::SeqCst);
                        error!(worker_index, "delete worker task panicked: {}", e);
                        error_list
                            .lock()
                            .unwrap()
                            .push_back(anyhow::anyhow!("delete worker panicked: {}", e));
                    }
                },
            );
        }

        // Drop the cloned sender so the channel closes when all workers finish
        drop(sender);

        next_stage_receiver
    }

    /// Stage 4: Spawn the Terminator to drain the final output channel.
    fn terminate(&self, deleted_objects: Receiver<S3Object>) -> JoinHandle<()> {
        let terminator = Terminator::new(deleted_objects);
        tokio::spawn(async move {
            terminator.terminate().await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TracingConfig;
    use crate::filters::tests::{create_mock_storage, create_test_config};
    use crate::storage::StorageTrait;
    use crate::test_utils::init_dummy_tracing_subscriber;
    use crate::types::DeletionStatistics;
    use crate::types::token::create_pipeline_cancellation_token;
    use async_trait::async_trait;
    use aws_sdk_s3::primitives::DateTime;
    use aws_sdk_s3::types::Object;
    use proptest::prelude::*;
    use std::sync::atomic::AtomicBool;

    // -----------------------------------------------------------------------
    // Stage creation and channel communication tests
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn spsc_stage_creates_connected_channels() {
        init_dummy_tracing_subscriber();

        let (stats_sender, _stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver: async_channel::unbounded().1,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        let (input_sender, input_receiver) = async_channel::bounded::<S3Object>(10);
        let (stage, output_receiver) =
            pipeline.create_spsc_stage(Some(input_receiver), pipeline.has_warning.clone());

        // Verify the stage has the right channels
        assert!(stage.receiver.is_some());
        assert!(stage.sender.is_some());

        // Send an object through
        let obj = S3Object::NotVersioning(Object::builder().key("test-key").build());
        input_sender.send(obj).await.unwrap();
        input_sender.close();

        // Read from stage receiver, forward via stage sender
        let received = stage.receiver.as_ref().unwrap().recv().await.unwrap();
        assert_eq!(received.key(), "test-key");
        stage.sender.as_ref().unwrap().send(received).await.unwrap();

        // Should appear on the output
        let output = output_receiver.recv().await.unwrap();
        assert_eq!(output.key(), "test-key");
    }

    #[tokio::test]
    async fn mpmc_stage_shares_channels() {
        init_dummy_tracing_subscriber();

        let (stats_sender, _stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver: async_channel::unbounded().1,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        let (shared_sender, shared_receiver) = async_channel::bounded::<S3Object>(10);
        let (output_sender, _output_receiver) = async_channel::bounded::<S3Object>(10);

        // Create two MPMC stages sharing the same channels
        let stage1 = pipeline.create_mpmc_stage(
            output_sender.clone(),
            shared_receiver.clone(),
            pipeline.has_warning.clone(),
        );
        let stage2 = pipeline.create_mpmc_stage(
            output_sender,
            shared_receiver,
            pipeline.has_warning.clone(),
        );

        // Both stages should have receivers and senders
        assert!(stage1.receiver.is_some());
        assert!(stage1.sender.is_some());
        assert!(stage2.receiver.is_some());
        assert!(stage2.sender.is_some());

        // Send two objects
        let obj1 = S3Object::NotVersioning(Object::builder().key("key1").build());
        let obj2 = S3Object::NotVersioning(Object::builder().key("key2").build());
        shared_sender.send(obj1).await.unwrap();
        shared_sender.send(obj2).await.unwrap();

        // Both objects should be receivable (by either stage)
        let r1 = stage1.receiver.as_ref().unwrap().recv().await.unwrap();
        let r2 = stage2.receiver.as_ref().unwrap().recv().await.unwrap();

        let mut keys: Vec<String> = vec![r1.key().to_string(), r2.key().to_string()];
        keys.sort();
        assert_eq!(keys, vec!["key1", "key2"]);
    }

    // -----------------------------------------------------------------------
    // Error and stats methods tests
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn has_error_initially_false() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        assert!(!pipeline.has_error());
        assert!(!pipeline.has_warning());
        assert!(pipeline.get_errors_and_consume().is_none());
    }

    #[tokio::test]
    async fn record_error_sets_flag_and_stores_error() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.record_error(anyhow::anyhow!("test error"));
        assert!(pipeline.has_error());

        let errors = pipeline.get_errors_and_consume().unwrap();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].to_string(), "test error");

        // After consuming, errors list is empty but flag remains
        assert!(pipeline.has_error());
    }

    #[tokio::test]
    async fn deletion_stats_initially_zero() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        let stats = pipeline.get_deletion_stats();
        assert_eq!(stats.stats_deleted_objects, 0);
        assert_eq!(stats.stats_failed_objects, 0);
        assert_eq!(stats.stats_deleted_bytes, 0);
    }

    // -----------------------------------------------------------------------
    // Cancellation test
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn cancellation_propagates_to_stages() {
        init_dummy_tracing_subscriber();

        let (stats_sender, _stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver: async_channel::unbounded().1,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        // Create a stage and verify cancellation propagates
        let (stage, _receiver) = pipeline.create_spsc_stage(None, pipeline.has_warning.clone());

        assert!(!stage.cancellation_token.is_cancelled());
        cancellation_token.cancel();
        assert!(stage.cancellation_token.is_cancelled());
    }

    // -----------------------------------------------------------------------
    // Pipeline integration test with mock storage
    // -----------------------------------------------------------------------

    /// Mock storage that sends specific objects when list_objects is called.
    #[derive(Clone)]
    struct ListingMockStorage {
        objects: Vec<S3Object>,
        stats_sender: async_channel::Sender<DeletionStatistics>,
        has_warning: Arc<AtomicBool>,
    }

    #[async_trait]
    impl StorageTrait for ListingMockStorage {
        fn is_express_onezone_storage(&self) -> bool {
            false
        }

        async fn list_objects(
            &self,
            sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            for obj in &self.objects {
                sender.send(obj.clone()).await.unwrap();
            }
            Ok(())
        }

        async fn list_object_versions(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            Ok(())
        }

        async fn head_object(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::head_object::HeadObjectOutput> {
            Ok(aws_sdk_s3::operation::head_object::HeadObjectOutput::builder().build())
        }

        async fn get_object_tagging(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput> {
            Ok(
                aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput::builder()
                    .set_tag_set(Some(vec![]))
                    .build()
                    .unwrap(),
            )
        }

        async fn delete_object(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
            _if_match: Option<String>,
        ) -> Result<aws_sdk_s3::operation::delete_object::DeleteObjectOutput> {
            Ok(aws_sdk_s3::operation::delete_object::DeleteObjectOutput::builder().build())
        }

        async fn delete_objects(
            &self,
            objects: Vec<aws_sdk_s3::types::ObjectIdentifier>,
        ) -> Result<aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput> {
            use aws_sdk_s3::types::DeletedObject;
            let deleted: Vec<DeletedObject> = objects
                .into_iter()
                .map(|oi| {
                    DeletedObject::builder()
                        .key(oi.key())
                        .set_version_id(oi.version_id().map(|s| s.to_string()))
                        .build()
                })
                .collect();
            Ok(
                aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput::builder()
                    .set_deleted(Some(deleted))
                    .build(),
            )
        }

        async fn is_versioning_enabled(&self) -> Result<bool> {
            Ok(false)
        }

        fn get_client(&self) -> Option<Arc<aws_sdk_s3::Client>> {
            None
        }

        fn get_stats_sender(&self) -> async_channel::Sender<DeletionStatistics> {
            self.stats_sender.clone()
        }

        async fn send_stats(&self, stats: DeletionStatistics) {
            let _ = self.stats_sender.send(stats).await;
        }

        fn set_warning(&self) {
            self.has_warning
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn pipeline_runs_with_mock_storage_dry_run() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("file1.txt")
                    .size(100)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("file2.txt")
                    .size(200)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.dry_run = true;
        config.force = true;
        config.batch_size = 1; // Use single deleter for simplicity

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        // Pipeline should complete without errors in dry-run mode
        assert!(!pipeline.has_error());
    }

    #[tokio::test]
    async fn pipeline_runs_with_mock_storage_and_deletes() {
        init_dummy_tracing_subscriber();

        let objects = vec![S3Object::NotVersioning(
            Object::builder()
                .key("delete-me.txt")
                .size(50)
                .last_modified(DateTime::from_secs(0))
                .build(),
        )];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true; // Skip confirmation
        config.batch_size = 1;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        // Should complete without errors
        assert!(!pipeline.has_error());

        // Stats should show the deletion
        let stats = pipeline.get_deletion_stats();
        assert_eq!(stats.stats_deleted_objects, 1);
        assert_eq!(stats.stats_deleted_bytes, 50);
    }

    #[tokio::test]
    async fn pipeline_empty_listing_completes() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        assert!(!pipeline.has_error());
        let stats = pipeline.get_deletion_stats();
        assert_eq!(stats.stats_deleted_objects, 0);
    }

    #[tokio::test]
    async fn pipeline_cancellation_stops_processing() {
        init_dummy_tracing_subscriber();

        // Create objects but cancel immediately
        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("key1")
                    .size(10)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("key2")
                    .size(20)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("key3")
                    .size(30)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;

        let cancellation_token = create_pipeline_cancellation_token();

        // Cancel before running
        cancellation_token.cancel();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        // A pre-cancelled pipeline must not delete any objects
        let report = pipeline.deletion_stats_report.clone();
        assert_eq!(
            report.stats_deleted_objects.load(Ordering::Relaxed),
            0,
            "Pre-cancelled pipeline must not delete objects"
        );
        assert_eq!(
            report.stats_deleted_bytes.load(Ordering::Relaxed),
            0,
            "Pre-cancelled pipeline must not report deleted bytes"
        );
        assert!(
            !pipeline.has_error(),
            "Clean cancellation should not set error flag"
        );
    }

    #[tokio::test]
    async fn pipeline_with_filters() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("include-me.log")
                    .size(100)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("exclude-me.txt")
                    .size(200)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.filter_config.include_regex = Some(fancy_regex::Regex::new(r"\.log$").unwrap());

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        assert!(!pipeline.has_error());
        // Only the .log file should be deleted
        let stats = pipeline.get_deletion_stats();
        assert_eq!(stats.stats_deleted_objects, 1);
        assert_eq!(stats.stats_deleted_bytes, 100);
    }

    #[tokio::test]
    async fn pipeline_multiple_workers() {
        init_dummy_tracing_subscriber();

        let mut objects = Vec::new();
        for i in 0..20 {
            objects.push(S3Object::NotVersioning(
                Object::builder()
                    .key(format!("file{i}.txt"))
                    .size(10)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ));
        }

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.worker_size = 4;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        assert!(!pipeline.has_error());
        let stats = pipeline.get_deletion_stats();
        assert_eq!(stats.stats_deleted_objects, 20);
        assert_eq!(stats.stats_deleted_bytes, 200);
    }

    #[tokio::test]
    async fn pipeline_batch_deletion() {
        init_dummy_tracing_subscriber();

        let mut objects = Vec::new();
        for i in 0..5 {
            objects.push(S3Object::NotVersioning(
                Object::builder()
                    .key(format!("batch{i}.txt"))
                    .size(25)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ));
        }

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1000; // Use batch mode

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        assert!(!pipeline.has_error());
        let stats = pipeline.get_deletion_stats();
        assert_eq!(stats.stats_deleted_objects, 5);
        assert_eq!(stats.stats_deleted_bytes, 125);
    }

    #[tokio::test]
    #[should_panic(expected = "called more than once")]
    async fn pipeline_panics_on_double_run() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        pipeline.run().await; // Should panic
    }

    #[tokio::test]
    async fn pipeline_safety_check_cancelled() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        // Use force mode to bypass interactive prompts in test environment.
        // SafetyChecker prompt behavior is tested separately in safety module.
        config.force = true;
        let cancellation_token = create_pipeline_cancellation_token();

        // Cancel before running so the pipeline exits quickly
        cancellation_token.cancel();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        // Pipeline should complete without hanging
    }

    #[tokio::test]
    async fn pipeline_delete_all_versions_on_unversioned_bucket_clears_flag() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        // ListingMockStorage returns is_versioning_enabled() == false
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.delete_all_versions = true;
        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        // Pipeline should succeed — the flag is silently cleared (Requirement 5.6)
        pipeline.run().await;
        assert!(!pipeline.has_error());
        assert!(!pipeline.config.delete_all_versions);
    }

    #[tokio::test]
    async fn pipeline_keep_latest_only_without_delete_all_versions_errors() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.filter_config.keep_latest_only = true;
        config.delete_all_versions = false;
        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        // Should error: keep_latest_only requires delete_all_versions
        let result = pipeline.check_prerequisites().await;
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("--keep-latest-only requires --delete-all-versions")
        );
    }

    #[tokio::test]
    async fn pipeline_if_match_with_delete_all_versions_errors() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.if_match = true;
        config.delete_all_versions = true;
        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        let result = pipeline.check_prerequisites().await;
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("--if-match cannot be used with --delete-all-versions")
        );
    }

    #[tokio::test]
    async fn pipeline_delete_marker_only_without_delete_all_versions_errors() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.filter_config.delete_marker_only = true;
        config.delete_all_versions = false;
        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        // Should error: delete_marker_only requires delete_all_versions
        let result = pipeline.check_prerequisites().await;
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("--filter-delete-marker-only requires --delete-all-versions")
        );
    }

    #[tokio::test]
    async fn pipeline_delete_marker_only_on_non_versioned_bucket_errors() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        // ListingMockStorage.is_versioning_enabled() returns false
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.filter_config.delete_marker_only = true;
        config.delete_all_versions = true;
        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        // Should error: non-versioned bucket + delete_marker_only
        let result = pipeline.check_prerequisites().await;
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("--filter-delete-marker-only cannot be used on a non-versioned bucket")
        );
    }

    // -----------------------------------------------------------------------
    // Pipeline: max-delete threshold enforcement (Requirement 3.6)
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn pipeline_max_delete_cancels_when_threshold_exceeded() {
        init_dummy_tracing_subscriber();

        // Create 10 objects but set max_delete=3 — pipeline should stop after 3
        let mut objects = Vec::new();
        for i in 0..10 {
            objects.push(S3Object::NotVersioning(
                Object::builder()
                    .key(format!("file{i}.txt"))
                    .size(10)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ));
        }

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1; // Single deleter for predictable counting
        config.worker_size = 1; // Single worker for deterministic ordering
        config.max_delete = Some(3);

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning: has_warning.clone(),
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        // Pipeline should NOT have an error — max-delete is a cancellation, not an error
        assert!(!pipeline.has_error());

        // Should have a warning
        assert!(pipeline.has_warning());

        // Deleted count should be at most max_delete (3)
        let stats = pipeline.get_deletion_stats();
        assert!(
            stats.stats_deleted_objects <= 3,
            "Expected at most 3 deletions with max_delete=3, got {}",
            stats.stats_deleted_objects
        );
    }

    // -----------------------------------------------------------------------
    // Pipeline: event callback fires during execution (Requirements 7.6-7.7)
    // -----------------------------------------------------------------------

    /// Mock event callback that records all received events.
    struct RecordingEventCallback {
        events: Arc<Mutex<Vec<EventData>>>,
    }

    #[async_trait]
    impl crate::types::event_callback::EventCallback for RecordingEventCallback {
        async fn on_event(&mut self, event_data: EventData) {
            self.events.lock().unwrap().push(event_data);
        }
    }

    #[tokio::test]
    async fn pipeline_event_callback_fires_during_execution() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("event1.txt")
                    .size(50)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("event2.txt")
                    .size(75)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let recorded_events: Arc<Mutex<Vec<EventData>>> = Arc::new(Mutex::new(Vec::new()));
        let callback = RecordingEventCallback {
            events: recorded_events.clone(),
        };

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.event_manager.register_callback(
            crate::types::event_callback::EventType::ALL_EVENTS,
            callback,
            false,
        );

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        let events = recorded_events.lock().unwrap();

        // Should have received DELETE_COMPLETE events for each object
        let delete_complete_events: Vec<&EventData> = events
            .iter()
            .filter(|e| {
                e.event_type
                    .contains(crate::types::event_callback::EventType::DELETE_COMPLETE)
            })
            .collect();
        assert_eq!(
            delete_complete_events.len(),
            2,
            "Expected 2 DELETE_COMPLETE events, got {}",
            delete_complete_events.len()
        );

        // Verify event data includes object keys
        let keys: Vec<&str> = delete_complete_events
            .iter()
            .filter_map(|e| e.key.as_deref())
            .collect();
        assert!(keys.contains(&"event1.txt"), "Missing event1.txt in events");
        assert!(keys.contains(&"event2.txt"), "Missing event2.txt in events");

        // Should have received a PIPELINE_END event
        let end_events: Vec<&EventData> = events
            .iter()
            .filter(|e| {
                e.event_type
                    .contains(crate::types::event_callback::EventType::PIPELINE_END)
            })
            .collect();
        assert!(
            !end_events.is_empty(),
            "Expected at least one PIPELINE_END event"
        );
    }

    // -----------------------------------------------------------------------
    // Pipeline: Rust filter callback integration (Requirement 2.9)
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn pipeline_rust_filter_callback_integration() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("keep-me.log")
                    .size(100)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("remove-me.txt")
                    .size(200)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("also-keep.log")
                    .size(300)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        // Register a Rust filter callback that only accepts .log files
        struct LogOnlyFilter;

        #[async_trait]
        impl crate::types::filter_callback::FilterCallback for LogOnlyFilter {
            async fn filter(&mut self, object: &S3Object) -> Result<bool> {
                Ok(object.key().ends_with(".log"))
            }
        }

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.filter_manager.register_callback(LogOnlyFilter);
        config.test_user_defined_callback = true;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        // Only the two .log files should be deleted
        let stats = pipeline.get_deletion_stats();
        assert_eq!(
            stats.stats_deleted_objects, 2,
            "Expected 2 deletions (only .log files), got {}",
            stats.stats_deleted_objects
        );
        assert_eq!(
            stats.stats_deleted_bytes, 400,
            "Expected 400 bytes (100 + 300), got {}",
            stats.stats_deleted_bytes
        );
    }

    // -----------------------------------------------------------------------
    // Pipeline: partial batch failure with fallback retry (Requirement 6.3)
    // -----------------------------------------------------------------------

    /// Mock storage where delete_objects returns partial failures
    /// but individual delete_object succeeds.
    #[derive(Clone)]
    struct PartialFailureMockStorage {
        objects: Vec<S3Object>,
        stats_sender: async_channel::Sender<DeletionStatistics>,
        has_warning: Arc<AtomicBool>,
        /// Keys that will fail in batch delete but succeed in single delete
        fail_in_batch: Arc<Vec<String>>,
    }

    #[async_trait]
    impl StorageTrait for PartialFailureMockStorage {
        fn is_express_onezone_storage(&self) -> bool {
            false
        }

        async fn list_objects(
            &self,
            sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            for obj in &self.objects {
                sender.send(obj.clone()).await.unwrap();
            }
            Ok(())
        }

        async fn list_object_versions(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            Ok(())
        }

        async fn head_object(
            &self,
            _key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::head_object::HeadObjectOutput> {
            Ok(aws_sdk_s3::operation::head_object::HeadObjectOutput::builder().build())
        }

        async fn get_object_tagging(
            &self,
            _key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput> {
            Ok(
                aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput::builder()
                    .set_tag_set(Some(vec![]))
                    .build()
                    .unwrap(),
            )
        }

        async fn delete_object(
            &self,
            _key: &str,
            _version_id: Option<String>,
            _if_match: Option<String>,
        ) -> Result<aws_sdk_s3::operation::delete_object::DeleteObjectOutput> {
            // Individual deletes always succeed (the fallback retry works)
            Ok(aws_sdk_s3::operation::delete_object::DeleteObjectOutput::builder().build())
        }

        async fn delete_objects(
            &self,
            objects: Vec<aws_sdk_s3::types::ObjectIdentifier>,
        ) -> Result<aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput> {
            use aws_sdk_s3::types::{DeletedObject, Error as AwsS3Error};

            let mut builder = aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput::builder();

            for oi in &objects {
                let key = oi.key().to_string();
                if self.fail_in_batch.contains(&key) {
                    // Return a retryable error for this key
                    builder = builder.errors(
                        AwsS3Error::builder()
                            .key(&key)
                            .code("InternalError")
                            .message("Transient internal error")
                            .build(),
                    );
                } else {
                    builder = builder.deleted(
                        DeletedObject::builder()
                            .key(oi.key())
                            .set_version_id(oi.version_id().map(|s| s.to_string()))
                            .build(),
                    );
                }
            }

            Ok(builder.build())
        }

        async fn is_versioning_enabled(&self) -> Result<bool> {
            Ok(false)
        }

        fn get_client(&self) -> Option<Arc<aws_sdk_s3::Client>> {
            None
        }

        fn get_stats_sender(&self) -> async_channel::Sender<DeletionStatistics> {
            self.stats_sender.clone()
        }

        async fn send_stats(&self, stats: DeletionStatistics) {
            let _ = self.stats_sender.send(stats).await;
        }

        fn set_warning(&self) {
            self.has_warning
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn pipeline_partial_batch_failure_retries_via_single_delete() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("ok1.txt")
                    .size(10)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("fail1.txt")
                    .size(20)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("ok2.txt")
                    .size(30)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("fail2.txt")
                    .size(40)
                    .last_modified(DateTime::from_secs(0))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let fail_in_batch = Arc::new(vec!["fail1.txt".to_string(), "fail2.txt".to_string()]);

        let storage: Storage = Box::new(PartialFailureMockStorage {
            objects: objects.clone(),
            stats_sender,
            has_warning: has_warning.clone(),
            fail_in_batch,
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1000; // Batch mode
        config.worker_size = 1;
        config.force_retry_config.force_retry_count = 1;
        config.force_retry_config.force_retry_interval_milliseconds = 0;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        // ALL 4 objects should be successfully deleted:
        // - ok1.txt and ok2.txt succeed in batch
        // - fail1.txt and fail2.txt fail in batch but succeed via single-delete fallback
        let stats = pipeline.get_deletion_stats();
        assert_eq!(
            stats.stats_deleted_objects, 4,
            "All 4 objects should be deleted (2 batch + 2 fallback), got {}",
            stats.stats_deleted_objects
        );
        assert_eq!(
            stats.stats_deleted_bytes, 100,
            "Expected 100 bytes (10+20+30+40), got {}",
            stats.stats_deleted_bytes
        );
    }

    // -----------------------------------------------------------------------
    // Pipeline: error path — storage listing failure (Requirement 6)
    // -----------------------------------------------------------------------

    /// Mock storage that fails during listing.
    #[derive(Clone)]
    struct FailingListerStorage {
        stats_sender: async_channel::Sender<DeletionStatistics>,
        has_warning: Arc<AtomicBool>,
    }

    #[async_trait]
    impl StorageTrait for FailingListerStorage {
        fn is_express_onezone_storage(&self) -> bool {
            false
        }

        async fn list_objects(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            Err(anyhow::anyhow!("S3 ListObjects failed: AccessDenied"))
        }

        async fn list_object_versions(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            Err(anyhow::anyhow!("S3 ListObjectVersions failed"))
        }

        async fn head_object(
            &self,
            _key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::head_object::HeadObjectOutput> {
            Ok(aws_sdk_s3::operation::head_object::HeadObjectOutput::builder().build())
        }

        async fn get_object_tagging(
            &self,
            _key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput> {
            Ok(
                aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput::builder()
                    .set_tag_set(Some(vec![]))
                    .build()
                    .unwrap(),
            )
        }

        async fn delete_object(
            &self,
            _key: &str,
            _version_id: Option<String>,
            _if_match: Option<String>,
        ) -> Result<aws_sdk_s3::operation::delete_object::DeleteObjectOutput> {
            Ok(aws_sdk_s3::operation::delete_object::DeleteObjectOutput::builder().build())
        }

        async fn delete_objects(
            &self,
            _objects: Vec<aws_sdk_s3::types::ObjectIdentifier>,
        ) -> Result<aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput> {
            Ok(aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput::builder().build())
        }

        async fn is_versioning_enabled(&self) -> Result<bool> {
            Ok(false)
        }

        fn get_client(&self) -> Option<Arc<aws_sdk_s3::Client>> {
            None
        }

        fn get_stats_sender(&self) -> async_channel::Sender<DeletionStatistics> {
            self.stats_sender.clone()
        }

        async fn send_stats(&self, stats: DeletionStatistics) {
            let _ = self.stats_sender.send(stats).await;
        }

        fn set_warning(&self) {
            self.has_warning
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn pipeline_listing_failure_produces_error() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(FailingListerStorage {
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        // Pipeline should report an error when listing fails
        assert!(
            pipeline.has_error(),
            "Pipeline must report error when listing fails"
        );
        let errors = pipeline.get_errors_and_consume().unwrap();
        assert!(
            !errors.is_empty(),
            "Error list must contain the listing failure"
        );
        let error_msg = errors[0].to_string();
        assert!(
            error_msg.contains("AccessDenied") || error_msg.contains("ListObjects"),
            "Error message should describe the listing failure, got: {}",
            error_msg
        );
    }

    // -----------------------------------------------------------------------
    // Pipeline: event callback fires on error path
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn pipeline_event_callback_fires_on_error() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(FailingListerStorage {
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let recorded_events: Arc<Mutex<Vec<EventData>>> = Arc::new(Mutex::new(Vec::new()));
        let callback = RecordingEventCallback {
            events: recorded_events.clone(),
        };

        let mut config = create_test_config();
        config.force = true;
        config.event_manager.register_callback(
            crate::types::event_callback::EventType::ALL_EVENTS,
            callback,
            false,
        );

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(pipeline.has_error());

        let events = recorded_events.lock().unwrap();

        // Should have a PIPELINE_ERROR event
        let error_events: Vec<&EventData> = events
            .iter()
            .filter(|e| {
                e.event_type
                    .contains(crate::types::event_callback::EventType::PIPELINE_ERROR)
            })
            .collect();
        assert!(
            !error_events.is_empty(),
            "Expected PIPELINE_ERROR event on listing failure"
        );

        // Should always have PIPELINE_END
        let end_events: Vec<&EventData> = events
            .iter()
            .filter(|e| {
                e.event_type
                    .contains(crate::types::event_callback::EventType::PIPELINE_END)
            })
            .collect();
        assert!(
            !end_events.is_empty(),
            "Expected PIPELINE_END event even on error path"
        );
    }

    // -----------------------------------------------------------------------
    // Pipeline: warn_as_error feature (post-run promotion of warnings to errors)
    // -----------------------------------------------------------------------

    /// Mock storage where delete_objects returns non-retryable partial failures.
    /// Non-retryable errors stay as FailedKeys and trigger the warn_as_error path.
    #[derive(Clone)]
    struct NonRetryableFailureMockStorage {
        objects: Vec<S3Object>,
        stats_sender: async_channel::Sender<DeletionStatistics>,
        has_warning: Arc<AtomicBool>,
        /// Keys that will fail with non-retryable error in batch delete
        fail_in_batch: Arc<Vec<String>>,
    }

    #[async_trait]
    impl StorageTrait for NonRetryableFailureMockStorage {
        fn is_express_onezone_storage(&self) -> bool {
            false
        }

        async fn list_objects(
            &self,
            sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            for obj in &self.objects {
                sender.send(obj.clone()).await.unwrap();
            }
            Ok(())
        }

        async fn list_object_versions(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            Ok(())
        }

        async fn head_object(
            &self,
            _key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::head_object::HeadObjectOutput> {
            Ok(aws_sdk_s3::operation::head_object::HeadObjectOutput::builder().build())
        }

        async fn get_object_tagging(
            &self,
            _key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput> {
            Ok(
                aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput::builder()
                    .set_tag_set(Some(vec![]))
                    .build()
                    .unwrap(),
            )
        }

        async fn delete_object(
            &self,
            _key: &str,
            _version_id: Option<String>,
            _if_match: Option<String>,
        ) -> Result<aws_sdk_s3::operation::delete_object::DeleteObjectOutput> {
            Ok(aws_sdk_s3::operation::delete_object::DeleteObjectOutput::builder().build())
        }

        async fn delete_objects(
            &self,
            objects: Vec<aws_sdk_s3::types::ObjectIdentifier>,
        ) -> Result<aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput> {
            use aws_sdk_s3::types::{DeletedObject, Error as AwsS3Error};

            let mut builder = aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput::builder();

            for oi in &objects {
                let key = oi.key().to_string();
                if self.fail_in_batch.contains(&key) {
                    // Non-retryable error: AccessDenied
                    builder = builder.errors(
                        AwsS3Error::builder()
                            .key(&key)
                            .code("AccessDenied")
                            .message("Access denied")
                            .build(),
                    );
                } else {
                    builder = builder.deleted(
                        DeletedObject::builder()
                            .key(oi.key())
                            .set_version_id(oi.version_id().map(|s| s.to_string()))
                            .build(),
                    );
                }
            }

            Ok(builder.build())
        }

        async fn is_versioning_enabled(&self) -> Result<bool> {
            Ok(false)
        }

        fn get_client(&self) -> Option<Arc<aws_sdk_s3::Client>> {
            None
        }

        fn get_stats_sender(&self) -> async_channel::Sender<DeletionStatistics> {
            self.stats_sender.clone()
        }

        async fn send_stats(&self, stats: DeletionStatistics) {
            let _ = self.stats_sender.send(stats).await;
        }

        fn set_warning(&self) {
            self.has_warning
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Pipeline integration test: warn_as_error=true with non-retryable
    /// partial failures should produce a pipeline error after completion.
    ///
    /// This tests the post-run check in execute_pipeline (line 267):
    /// if warn_as_error is true and has_warning is set, record a
    /// "warnings promoted to errors" error.
    #[tokio::test]
    async fn pipeline_warn_as_error_true_promotes_warnings_to_errors() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("ok.txt")
                    .size(10)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("fail.txt")
                    .size(20)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let fail_in_batch = Arc::new(vec!["fail.txt".to_string()]);

        let storage: Storage = Box::new(NonRetryableFailureMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
            fail_in_batch,
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1000;
        config.worker_size = 1;
        config.warn_as_error = true;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        // Pipeline MUST report an error because warn_as_error=true and failures occurred
        assert!(
            pipeline.has_error(),
            "Pipeline must report error when warn_as_error=true and warnings exist"
        );
        assert!(
            pipeline.has_warning(),
            "Warning flag must be set when partial failures occur"
        );

        let errors = pipeline.get_errors_and_consume().unwrap();
        let error_messages: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        assert!(
            error_messages
                .iter()
                .any(|m| m.contains("warnings promoted to errors")),
            "Error message should mention promotion, got: {:?}",
            error_messages
        );
    }

    /// Pipeline integration test: warn_as_error=false with non-retryable
    /// partial failures should produce a warning but NOT a pipeline error.
    #[tokio::test]
    async fn pipeline_warn_as_error_false_does_not_promote_warnings() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("ok.txt")
                    .size(10)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("fail.txt")
                    .size(20)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let fail_in_batch = Arc::new(vec!["fail.txt".to_string()]);

        let storage: Storage = Box::new(NonRetryableFailureMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
            fail_in_batch,
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1000;
        config.worker_size = 1;
        config.warn_as_error = false;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        // Pipeline should NOT report an error when warn_as_error=false
        assert!(
            !pipeline.has_error(),
            "Pipeline should not report error when warn_as_error=false"
        );

        // But warning flag should still be set
        assert!(
            pipeline.has_warning(),
            "Warning flag should be set when partial failures occur"
        );

        // Some deletions should have succeeded
        let stats = pipeline.get_deletion_stats();
        assert_eq!(stats.stats_deleted_objects, 1); // "ok.txt"
        assert_eq!(stats.stats_failed_objects, 1); // "fail.txt"
    }

    // -------------------------------------------------------------------
    // Max-delete threshold through full pipeline
    // **Validates: Requirements 3.6**
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn pipeline_max_delete_stops_at_threshold() {
        init_dummy_tracing_subscriber();

        // Create 10 objects, set max_delete=3
        let objects: Vec<S3Object> = (0..10)
            .map(|i| {
                S3Object::NotVersioning(
                    Object::builder()
                        .key(format!("obj/{i}"))
                        .size(50)
                        .last_modified(DateTime::from_secs(0))
                        .build(),
                )
            })
            .collect();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.max_delete = Some(3);

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        let stats = pipeline.get_deletion_stats();
        // max_delete=3, so at most 4 objects counted (3 + the triggering one)
        assert!(
            stats.stats_deleted_objects <= 4,
            "Expected at most 4 deleted objects (max_delete=3 + 1 triggering), got {}",
            stats.stats_deleted_objects
        );
        assert!(
            pipeline.has_warning(),
            "Warning flag should be set when max-delete threshold is exceeded"
        );
    }

    // -------------------------------------------------------------------
    // Listing failure always sets error flag
    // **Validates: Requirements 6.4, 6.5**
    // -------------------------------------------------------------------

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(10))]

        #[test]
        fn prop_listing_failure_always_sets_error(_seed in 0u32..50) {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();

            rt.block_on(async {
                let (stats_sender, stats_receiver) = async_channel::unbounded();
                let has_warning = Arc::new(AtomicBool::new(false));
                let storage: Storage = Box::new(FailingListerStorage {
                    stats_sender,
                    has_warning: has_warning.clone(),
                });

                let mut config = create_test_config();
                config.force = true;

                let cancellation_token = create_pipeline_cancellation_token();

                let mut pipeline = DeletionPipeline {
                    config,
                    target: storage,
                    cancellation_token,
                    stats_receiver,
                    has_error: Arc::new(AtomicBool::new(false)),
                    has_panic: Arc::new(AtomicBool::new(false)),
                    has_warning,
                    errors: Arc::new(Mutex::new(VecDeque::new())),
                    ready: true,
                    prerequisites_checked: false,
                    deletion_stats_report: Arc::new(DeletionStatsReport::new()),
                    stage_supervisors: Mutex::new(Vec::new()),
                    reporting_activity: Arc::default(),
                };

                pipeline.run().await;

                prop_assert!(
                    pipeline.has_error(),
                    "Pipeline must set error flag when listing fails"
                );

                Ok(())
            })?;
        }
    }

    // -------------------------------------------------------------------
    // Accessor tests (has_panic, get_stats_receiver, get_error_messages)
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn pipeline_has_panic_initially_false() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        assert!(!pipeline.has_panic());
    }

    #[tokio::test]
    async fn pipeline_has_panic_reflects_atomic_flag() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();
        let has_panic = Arc::new(AtomicBool::new(false));

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: has_panic.clone(),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        assert!(!pipeline.has_panic());
        has_panic.store(true, Ordering::SeqCst);
        assert!(pipeline.has_panic());
    }

    #[tokio::test]
    async fn pipeline_get_stats_receiver_returns_working_channel() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender.clone(), has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        let receiver = pipeline.get_stats_receiver();
        // Send through the sender and verify we can read from the cloned receiver
        let stats = DeletionStatistics::DeleteComplete {
            key: "test-key".to_string(),
        };
        stats_sender.send(stats).await.unwrap();
        let received = receiver.recv().await.unwrap();
        match received {
            DeletionStatistics::DeleteComplete { key } => assert_eq!(key, "test-key"),
            other => panic!("Expected DeleteComplete, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn pipeline_get_error_messages_none_when_no_errors() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        assert!(pipeline.get_error_messages().is_none());
    }

    #[tokio::test]
    async fn pipeline_get_error_messages_returns_messages() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.record_error(anyhow::anyhow!("first error"));
        pipeline.record_error(anyhow::anyhow!("second error"));

        let messages = pipeline.get_error_messages().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0], "first error");
        assert_eq!(messages[1], "second error");
    }

    // -------------------------------------------------------------------
    // Prerequisites failure path (lines 131-138)
    // In test environment (no TTY), force=false & dry_run=false triggers
    // the non-interactive safety check which returns an error.
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn pipeline_prerequisites_failure_records_error_and_stops() {
        init_dummy_tracing_subscriber();

        let objects = vec![S3Object::NotVersioning(
            Object::builder()
                .key("should-not-be-deleted.txt")
                .size(100)
                .last_modified(DateTime::from_secs(0))
                .build(),
        )];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        // No force, no dry_run, json_tracing → guaranteed non-interactive
        // (json_tracing forces is_non_interactive()=true regardless of TTY,
        // preventing the test from hanging on stdin in TTY environments)
        config.force = false;
        config.dry_run = false;
        config.tracing_config = Some(TracingConfig {
            tracing_level: log::Level::Info,
            json_tracing: true,
            aws_sdk_tracing: false,
            span_events_tracing: false,
            disable_color_tracing: false,
        });

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false, // Force prerequisites check
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        // Pipeline must have recorded an error
        assert!(
            pipeline.has_error(),
            "Pipeline must set error when prerequisites fail"
        );

        let errors = pipeline.get_errors_and_consume().unwrap();
        assert!(
            errors.iter().any(|e| e
                .to_string()
                .contains("Cannot run destructive operation without --force")),
            "Error should mention --force requirement, got: {:?}",
            errors.iter().map(|e| e.to_string()).collect::<Vec<_>>()
        );

        // No objects should have been deleted
        let stats = pipeline.get_deletion_stats();
        assert_eq!(stats.stats_deleted_objects, 0);
    }

    // -------------------------------------------------------------------
    // Filter branch coverage tests (lines 450-494)
    // Each test enables one filter in FilterConfig and verifies the
    // pipeline filters objects accordingly.
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn pipeline_mtime_before_filter_applied() {
        init_dummy_tracing_subscriber();

        // Object at t=2000s, filter before_time=t=1500s → object is AFTER threshold → filtered out
        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("old.txt")
                    .size(10)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("new.txt")
                    .size(20)
                    .last_modified(DateTime::from_secs(2000))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.worker_size = 1;
        // before_time = 1500s → only objects BEFORE this time pass
        config.filter_config.before_time =
            Some(time::OffsetDateTime::from_unix_timestamp(1500).unwrap());

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        let stats = pipeline.get_deletion_stats();
        // Only "old.txt" (t=1000s) is before 1500s
        assert_eq!(
            stats.stats_deleted_objects, 1,
            "Only one object should pass mtime_before filter, got {}",
            stats.stats_deleted_objects
        );
        assert_eq!(stats.stats_deleted_bytes, 10);
    }

    #[tokio::test]
    async fn pipeline_mtime_after_filter_applied() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("old.txt")
                    .size(10)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("new.txt")
                    .size(20)
                    .last_modified(DateTime::from_secs(2000))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.worker_size = 1;
        // after_time = 1500s → only objects AFTER this time pass
        config.filter_config.after_time =
            Some(time::OffsetDateTime::from_unix_timestamp(1500).unwrap());

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        let stats = pipeline.get_deletion_stats();
        // Only "new.txt" (t=2000s) is after 1500s
        assert_eq!(
            stats.stats_deleted_objects, 1,
            "Only one object should pass mtime_after filter, got {}",
            stats.stats_deleted_objects
        );
        assert_eq!(stats.stats_deleted_bytes, 20);
    }

    #[tokio::test]
    async fn pipeline_smaller_size_filter_applied() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("small.txt")
                    .size(50)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("large.txt")
                    .size(500)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.worker_size = 1;
        // smaller_size = 100 → only objects SMALLER than 100 bytes pass
        config.filter_config.smaller_size = Some(100);

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        let stats = pipeline.get_deletion_stats();
        assert_eq!(
            stats.stats_deleted_objects, 1,
            "Only small.txt should pass smaller_size filter, got {}",
            stats.stats_deleted_objects
        );
        assert_eq!(stats.stats_deleted_bytes, 50);
    }

    #[tokio::test]
    async fn pipeline_larger_size_filter_applied() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("small.txt")
                    .size(50)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("large.txt")
                    .size(500)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.worker_size = 1;
        // larger_size = 100 → only objects LARGER than 100 bytes pass
        config.filter_config.larger_size = Some(100);

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        let stats = pipeline.get_deletion_stats();
        assert_eq!(
            stats.stats_deleted_objects, 1,
            "Only large.txt should pass larger_size filter, got {}",
            stats.stats_deleted_objects
        );
        assert_eq!(stats.stats_deleted_bytes, 500);
    }

    #[tokio::test]
    async fn pipeline_exclude_regex_filter_applied() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            S3Object::NotVersioning(
                Object::builder()
                    .key("keep.txt")
                    .size(10)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
            S3Object::NotVersioning(
                Object::builder()
                    .key("remove.log")
                    .size(20)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.worker_size = 1;
        // exclude_regex = ".*\\.log$" → objects matching are filtered OUT
        config.filter_config.exclude_regex = Some(fancy_regex::Regex::new(r".*\.log$").unwrap());

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        let stats = pipeline.get_deletion_stats();
        assert_eq!(
            stats.stats_deleted_objects, 1,
            "Only keep.txt should remain after exclude_regex, got {}",
            stats.stats_deleted_objects
        );
        assert_eq!(stats.stats_deleted_bytes, 10);
    }

    // -------------------------------------------------------------------
    // Combined filter test — multiple filters at once
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn pipeline_multiple_filters_combined() {
        init_dummy_tracing_subscriber();

        let objects = vec![
            // small + old → passes smaller_size + mtime_before
            S3Object::NotVersioning(
                Object::builder()
                    .key("small-old.txt")
                    .size(50)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
            // small + new → passes smaller_size but NOT mtime_before
            S3Object::NotVersioning(
                Object::builder()
                    .key("small-new.txt")
                    .size(50)
                    .last_modified(DateTime::from_secs(3000))
                    .build(),
            ),
            // large + old → passes mtime_before but NOT smaller_size
            S3Object::NotVersioning(
                Object::builder()
                    .key("large-old.txt")
                    .size(500)
                    .last_modified(DateTime::from_secs(1000))
                    .build(),
            ),
        ];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.worker_size = 1;
        // Both filters: smaller_size=100 AND before_time=2000s
        config.filter_config.smaller_size = Some(100);
        config.filter_config.before_time =
            Some(time::OffsetDateTime::from_unix_timestamp(2000).unwrap());

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;
        assert!(!pipeline.has_error());

        let stats = pipeline.get_deletion_stats();
        // Only "small-old.txt" passes both filters
        assert_eq!(
            stats.stats_deleted_objects, 1,
            "Only small-old.txt should pass both filters, got {}",
            stats.stats_deleted_objects
        );
        assert_eq!(stats.stats_deleted_bytes, 50);
    }

    // -----------------------------------------------------------------------
    // Lister panic handling test (line 419)
    // -----------------------------------------------------------------------

    /// Mock storage whose list_objects panics to test panic recovery.
    #[derive(Clone)]
    struct PanickingListerMockStorage {
        stats_sender: async_channel::Sender<DeletionStatistics>,
        has_warning: Arc<AtomicBool>,
    }

    #[async_trait]
    impl StorageTrait for PanickingListerMockStorage {
        fn is_express_onezone_storage(&self) -> bool {
            false
        }

        async fn list_objects(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            panic!("simulated lister panic");
        }

        async fn list_object_versions(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            panic!("simulated lister panic");
        }

        async fn head_object(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::head_object::HeadObjectOutput> {
            unimplemented!()
        }

        async fn get_object_tagging(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput> {
            unimplemented!()
        }

        async fn delete_object(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
            _if_match: Option<String>,
        ) -> Result<aws_sdk_s3::operation::delete_object::DeleteObjectOutput> {
            unimplemented!()
        }

        async fn delete_objects(
            &self,
            _objects: Vec<aws_sdk_s3::types::ObjectIdentifier>,
        ) -> Result<aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput> {
            unimplemented!()
        }

        async fn is_versioning_enabled(&self) -> Result<bool> {
            Ok(false)
        }

        fn get_client(&self) -> Option<Arc<aws_sdk_s3::Client>> {
            None
        }

        fn get_stats_sender(&self) -> async_channel::Sender<DeletionStatistics> {
            self.stats_sender.clone()
        }

        async fn send_stats(&self, stats: DeletionStatistics) {
            let _ = self.stats_sender.send(stats).await;
        }

        fn set_warning(&self) {
            self.has_warning
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[tokio::test]
    #[should_panic(expected = "not implemented")]
    async fn panicking_lister_mock_head_object_panics_unimplemented() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        let _ = mock.head_object("key", None).await;
    }

    #[tokio::test]
    #[should_panic(expected = "not implemented")]
    async fn panicking_lister_mock_get_object_tagging_panics_unimplemented() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        let _ = mock.get_object_tagging("key", None).await;
    }

    #[tokio::test]
    #[should_panic(expected = "not implemented")]
    async fn panicking_lister_mock_delete_object_panics_unimplemented() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        let _ = mock.delete_object("key", None, None).await;
    }

    #[tokio::test]
    #[should_panic(expected = "not implemented")]
    async fn panicking_lister_mock_delete_objects_panics_unimplemented() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        let _ = mock.delete_objects(vec![]).await;
    }

    #[tokio::test]
    async fn list_target_panic_sets_has_error_and_has_panic() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Box<dyn StorageTrait + Send + Sync> = Box::new(PanickingListerMockStorage {
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.worker_size = 1;
        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: true,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        assert!(
            pipeline.has_error(),
            "Pipeline should have error after lister panic"
        );
        assert!(pipeline.has_panic(), "Pipeline should have panic flag set");

        let errors = pipeline.errors.lock().unwrap();
        assert_eq!(errors.len(), 1);
        let msg = errors[0].to_string();
        assert!(
            msg.contains("object lister task panicked"),
            "Error should mention lister panic, got: {}",
            msg
        );
    }

    #[test]
    fn panicking_lister_mock_is_express_onezone_returns_false() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        assert!(!mock.is_express_onezone_storage());
    }

    #[tokio::test]
    async fn panicking_lister_mock_is_versioning_enabled_returns_false() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        assert!(!mock.is_versioning_enabled().await.unwrap());
    }

    #[test]
    fn panicking_lister_mock_get_client_returns_none() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        assert!(mock.get_client().is_none());
    }

    #[tokio::test]
    async fn panicking_lister_mock_get_stats_sender_works() {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        let sender = mock.get_stats_sender();
        sender
            .send(DeletionStatistics::DeleteBytes(55))
            .await
            .unwrap();
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(received, DeletionStatistics::DeleteBytes(55)));
    }

    #[tokio::test]
    async fn panicking_lister_mock_send_stats_delivers_stat() {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning,
        };
        mock.send_stats(DeletionStatistics::DeleteComplete {
            key: "k".to_string(),
        })
        .await;
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(
            received,
            DeletionStatistics::DeleteComplete { .. }
        ));
    }

    #[test]
    fn panicking_lister_mock_set_warning_sets_flag() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingListerMockStorage {
            stats_sender,
            has_warning: has_warning.clone(),
        };
        assert!(!has_warning.load(std::sync::atomic::Ordering::SeqCst));
        mock.set_warning();
        assert!(has_warning.load(std::sync::atomic::Ordering::SeqCst));
    }

    // -----------------------------------------------------------------------
    // spawn_filter error / panic handling tests (lines 371, 377)
    // -----------------------------------------------------------------------

    /// A filter that returns an error.
    struct ErrorFilter;

    #[async_trait]
    impl ObjectFilter for ErrorFilter {
        async fn filter(&self) -> Result<()> {
            Err(anyhow::anyhow!("simulated filter error"))
        }
    }

    /// A filter that panics.
    struct PanickingFilter;

    #[async_trait]
    impl ObjectFilter for PanickingFilter {
        async fn filter(&self) -> Result<()> {
            panic!("simulated filter panic");
        }
    }

    #[tokio::test]
    async fn spawn_filter_error_sets_has_error_and_records_error() {
        init_dummy_tracing_subscriber();

        let (stats_sender, _stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver: async_channel::unbounded().1,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.spawn_filter(Box::new(ErrorFilter));

        // Allow the spawned task to complete
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        assert!(
            pipeline.has_error(),
            "has_error should be set after filter error"
        );
        assert!(
            !pipeline.has_panic(),
            "has_panic should NOT be set for a normal error"
        );
        assert!(
            cancellation_token.is_cancelled(),
            "cancellation_token should be cancelled"
        );

        let errors = pipeline.errors.lock().unwrap();
        assert_eq!(errors.len(), 1);
        let msg = errors[0].to_string();
        assert!(
            msg.contains("simulated filter error"),
            "Error message should contain the filter error, got: {}",
            msg
        );
    }

    #[tokio::test]
    async fn spawn_filter_panic_sets_has_error_and_has_panic() {
        init_dummy_tracing_subscriber();

        let (stats_sender, _stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage = create_mock_storage(stats_sender, has_warning.clone());
        let config = create_test_config();
        let cancellation_token = create_pipeline_cancellation_token();

        let pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver: async_channel::unbounded().1,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: false,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.spawn_filter(Box::new(PanickingFilter));

        // Allow the spawned task to complete
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        assert!(
            pipeline.has_error(),
            "has_error should be set after filter panic"
        );
        assert!(
            pipeline.has_panic(),
            "has_panic should be set after filter panic"
        );
        assert!(
            cancellation_token.is_cancelled(),
            "cancellation_token should be cancelled"
        );

        let errors = pipeline.errors.lock().unwrap();
        assert_eq!(errors.len(), 1);
        let msg = errors[0].to_string();
        assert!(
            msg.contains("filter task panicked"),
            "Error message should mention filter panic, got: {}",
            msg
        );
    }

    // -----------------------------------------------------------------------
    // UserDefinedFilter panic handling test (line 522)
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn user_defined_filter_panic_sets_has_error_and_has_panic() {
        init_dummy_tracing_subscriber();

        let objects = vec![S3Object::NotVersioning(
            Object::builder()
                .key("trigger-panic.txt")
                .size(100)
                .last_modified(DateTime::from_secs(0))
                .build(),
        )];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        struct PanickingFilterCallback;

        #[async_trait]
        impl crate::types::filter_callback::FilterCallback for PanickingFilterCallback {
            async fn filter(&mut self, _object: &S3Object) -> Result<bool> {
                panic!("simulated user defined filter panic");
            }
        }

        let mut config = create_test_config();
        config.force = true;
        config.worker_size = 1;
        config
            .filter_manager
            .register_callback(PanickingFilterCallback);
        config.test_user_defined_callback = true;

        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: true,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        assert!(
            pipeline.has_error(),
            "has_error should be set after user defined filter panic"
        );
        assert!(
            pipeline.has_panic(),
            "has_panic should be set after user defined filter panic"
        );

        let errors = pipeline.errors.lock().unwrap();
        let panic_error = errors.iter().find(|e| {
            let msg = e.to_string();
            msg.contains("user defined filter panicked")
        });
        assert!(
            panic_error.is_some(),
            "Should contain 'user defined filter panicked' error, got: {:?}",
            errors.iter().map(|e| e.to_string()).collect::<Vec<_>>()
        );
    }

    // -----------------------------------------------------------------------
    // delete_objects worker error / panic handling tests (lines 576, 587)
    // -----------------------------------------------------------------------

    /// Mock storage whose delete_objects returns an error.
    #[derive(Clone)]
    struct ErrorDeleteMockStorage {
        objects: Vec<S3Object>,
        stats_sender: async_channel::Sender<DeletionStatistics>,
        has_warning: Arc<AtomicBool>,
    }

    #[async_trait]
    impl StorageTrait for ErrorDeleteMockStorage {
        fn is_express_onezone_storage(&self) -> bool {
            false
        }

        async fn list_objects(
            &self,
            sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            for obj in &self.objects {
                sender.send(obj.clone()).await.unwrap();
            }
            Ok(())
        }

        async fn list_object_versions(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            Ok(())
        }

        async fn head_object(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::head_object::HeadObjectOutput> {
            Ok(aws_sdk_s3::operation::head_object::HeadObjectOutput::builder().build())
        }

        async fn get_object_tagging(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput> {
            Ok(
                aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput::builder()
                    .set_tag_set(Some(vec![]))
                    .build()
                    .unwrap(),
            )
        }

        async fn delete_object(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
            _if_match: Option<String>,
        ) -> Result<aws_sdk_s3::operation::delete_object::DeleteObjectOutput> {
            Err(anyhow::anyhow!("simulated delete error"))
        }

        async fn delete_objects(
            &self,
            _objects: Vec<aws_sdk_s3::types::ObjectIdentifier>,
        ) -> Result<aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput> {
            Err(anyhow::anyhow!("simulated batch delete error"))
        }

        async fn is_versioning_enabled(&self) -> Result<bool> {
            Ok(false)
        }

        fn get_client(&self) -> Option<Arc<aws_sdk_s3::Client>> {
            None
        }

        fn get_stats_sender(&self) -> async_channel::Sender<DeletionStatistics> {
            self.stats_sender.clone()
        }

        async fn send_stats(&self, stats: DeletionStatistics) {
            let _ = self.stats_sender.send(stats).await;
        }

        fn set_warning(&self) {
            self.has_warning
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Mock storage whose delete_objects panics.
    #[derive(Clone)]
    struct PanickingDeleteMockStorage {
        objects: Vec<S3Object>,
        stats_sender: async_channel::Sender<DeletionStatistics>,
        has_warning: Arc<AtomicBool>,
    }

    #[async_trait]
    impl StorageTrait for PanickingDeleteMockStorage {
        fn is_express_onezone_storage(&self) -> bool {
            false
        }

        async fn list_objects(
            &self,
            sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            for obj in &self.objects {
                sender.send(obj.clone()).await.unwrap();
            }
            Ok(())
        }

        async fn list_object_versions(
            &self,
            _sender: &async_channel::Sender<S3Object>,
            _max_keys: i32,
        ) -> Result<()> {
            Ok(())
        }

        async fn head_object(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::head_object::HeadObjectOutput> {
            Ok(aws_sdk_s3::operation::head_object::HeadObjectOutput::builder().build())
        }

        async fn get_object_tagging(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
        ) -> Result<aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput> {
            Ok(
                aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput::builder()
                    .set_tag_set(Some(vec![]))
                    .build()
                    .unwrap(),
            )
        }

        async fn delete_object(
            &self,
            _relative_key: &str,
            _version_id: Option<String>,
            _if_match: Option<String>,
        ) -> Result<aws_sdk_s3::operation::delete_object::DeleteObjectOutput> {
            panic!("simulated delete worker panic");
        }

        async fn delete_objects(
            &self,
            _objects: Vec<aws_sdk_s3::types::ObjectIdentifier>,
        ) -> Result<aws_sdk_s3::operation::delete_objects::DeleteObjectsOutput> {
            panic!("simulated batch delete worker panic");
        }

        async fn is_versioning_enabled(&self) -> Result<bool> {
            Ok(false)
        }

        fn get_client(&self) -> Option<Arc<aws_sdk_s3::Client>> {
            None
        }

        fn get_stats_sender(&self) -> async_channel::Sender<DeletionStatistics> {
            self.stats_sender.clone()
        }

        async fn send_stats(&self, stats: DeletionStatistics) {
            let _ = self.stats_sender.send(stats).await;
        }

        fn set_warning(&self) {
            self.has_warning
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    // A stage's error is recorded by its supervisor task, which runs after the
    // stage has closed its output channel. `run()` must wait for the supervisors,
    // otherwise it can return (and report success) before the error is recorded.
    // The real window is a scheduling race, so this test widens it: a supervisor
    // that records its error late must still be seen by the time `run()` returns.
    #[tokio::test]
    async fn run_waits_for_stage_supervisors_before_reporting() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let recorded_events: Arc<Mutex<Vec<EventData>>> = Arc::new(Mutex::new(Vec::new()));
        let mut config = create_test_config();
        config.force = true;
        config.event_manager.register_callback(
            crate::types::event_callback::EventType::ALL_EVENTS,
            RecordingEventCallback {
                events: recorded_events.clone(),
            },
            false,
        );

        let pipeline_has_error = Arc::new(AtomicBool::new(false));
        let pipeline_errors = Arc::new(Mutex::new(VecDeque::new()));

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: create_pipeline_cancellation_token(),
            stats_receiver,
            has_error: pipeline_has_error.clone(),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: pipeline_errors.clone(),
            ready: true,
            prerequisites_checked: true,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        // Stands in for a stage supervisor that is scheduled late: the stages
        // (an empty listing) and the terminator finish long before it records.
        pipeline.supervise_stage(
            tokio::time::sleep(std::time::Duration::from_millis(200)),
            move |_| {
                pipeline_has_error.store(true, Ordering::SeqCst);
                pipeline_errors
                    .lock()
                    .unwrap()
                    .push_back(anyhow::anyhow!("late stage error"));
            },
        );

        pipeline.run().await;

        assert!(
            pipeline.has_error(),
            "run() returned before a stage supervisor recorded its error"
        );
        assert!(
            pipeline.stage_supervisors.lock().unwrap().is_empty(),
            "every stage supervisor must have been awaited"
        );
        assert!(
            recorded_events.lock().unwrap().iter().any(|e| {
                e.event_type
                    .contains(crate::types::event_callback::EventType::PIPELINE_ERROR)
            }),
            "PIPELINE_ERROR must fire for an error recorded by a late supervisor"
        );
        assert_eq!(
            pipeline.get_error_messages().unwrap(),
            vec!["late stage error".to_string()]
        );
    }

    // A stage that does not observe the cancellation token while it is busy
    // (a blocked user-defined filter callback, a stalled listing request) keeps
    // its supervisor alive. Once the pipeline is cancelled, `run()` must give up
    // on such a supervisor after the grace period instead of waiting forever.
    #[tokio::test]
    async fn run_returns_after_cancellation_when_a_stage_supervisor_is_stuck() {
        init_dummy_tracing_subscriber();

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;

        let cancellation_token = create_pipeline_cancellation_token();
        let pipeline_has_error = Arc::new(AtomicBool::new(false));
        let pipeline_errors = Arc::new(Mutex::new(VecDeque::new()));

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver,
            has_error: pipeline_has_error.clone(),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: pipeline_errors.clone(),
            ready: true,
            prerequisites_checked: true,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        // Stands in for a stage that never notices the cancellation.
        let stuck_stopped = Arc::new(AtomicBool::new(false));
        let stuck_guard = SetOnDrop(stuck_stopped.clone());
        pipeline.supervise_stage(
            async move {
                let _guard = stuck_guard;
                std::future::pending::<()>().await
            },
            |_| panic!("an aborted stage has no result to record"),
        );

        // Stands in for a stage that fails only after the grace period (e.g. a
        // listing request that was in retry backoff when the run was cancelled).
        // Its error must not appear after `run()` has returned.
        let late_has_error = pipeline_has_error.clone();
        let late_errors = pipeline_errors.clone();
        let late_stage_finished = Arc::new(AtomicBool::new(false));
        let late_stage_finished_in_task = late_stage_finished.clone();
        pipeline.supervise_stage(
            async move {
                tokio::time::sleep(STAGE_SHUTDOWN_GRACE_PERIOD * 3).await;
                late_stage_finished_in_task.store(true, Ordering::SeqCst);
            },
            move |_| {
                late_has_error.store(true, Ordering::SeqCst);
                late_errors
                    .lock()
                    .unwrap()
                    .push_back(anyhow::anyhow!("stage error after the grace period"));
            },
        );

        // A stage that fails the pipeline: the token is cancelled first and the
        // error is recorded afterwards, as the real stages do. It is registered
        // after the stuck one, so its error is only seen if `run()` keeps
        // collecting finished supervisors once the grace period has started.
        let failing_token = cancellation_token.clone();
        pipeline.supervise_stage(
            async move {
                failing_token.cancel();
                tokio::task::yield_now().await;
            },
            move |_| {
                pipeline_has_error.store(true, Ordering::SeqCst);
                pipeline_errors
                    .lock()
                    .unwrap()
                    .push_back(anyhow::anyhow!("stage error that cancelled the pipeline"));
            },
        );

        tokio::time::timeout(std::time::Duration::from_secs(30), pipeline.run())
            .await
            .expect("run() must not wait forever for a stage that ignores cancellation");

        assert_eq!(
            pipeline.get_error_messages().unwrap(),
            vec!["stage error that cancelled the pipeline".to_string()],
            "the error that cancelled the pipeline must still be reported"
        );
        assert!(
            !pipeline.has_panic(),
            "an aborted supervisor is not a panic"
        );
        assert!(
            stuck_stopped.load(Ordering::SeqCst),
            "a stage still running after the grace period must be aborted"
        );

        // Nothing may be recorded once `run()` has returned, and the stage task
        // of an aborted supervisor must have been stopped with it.
        tokio::time::sleep(STAGE_SHUTDOWN_GRACE_PERIOD * 5).await;
        assert_eq!(
            pipeline.get_error_messages().unwrap(),
            vec!["stage error that cancelled the pipeline".to_string()],
            "an aborted stage recorded an error after run() returned"
        );
        assert!(
            !late_stage_finished.load(Ordering::SeqCst),
            "an aborted stage kept running"
        );
    }

    /// Sets its flag when dropped: tells a test that a stage's future is gone.
    struct SetOnDrop(Arc<AtomicBool>);

    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A pipeline over `ListingMockStorage` whose prerequisites are already checked.
    fn create_supervision_test_pipeline(
        objects: Vec<S3Object>,
        config: Config,
        cancellation_token: PipelineCancellationToken,
    ) -> DeletionPipeline {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ListingMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        DeletionPipeline {
            config,
            target: storage,
            cancellation_token,
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: true,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        }
    }

    // An aborted stage only stops at its next await point. A stage that is in a
    // synchronous section when the grace period expires (a filter callback doing
    // CPU work) must be waited for, otherwise it carries on after `run()` has
    // returned and fires events or sends stats after PIPELINE_END.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_waits_for_an_aborted_stage_to_stop() {
        init_dummy_tracing_subscriber();

        let mut config = create_test_config();
        config.force = true;
        let cancellation_token = create_pipeline_cancellation_token();
        let mut pipeline =
            create_supervision_test_pipeline(vec![], config, cancellation_token.clone());

        let stage_stopped = Arc::new(AtomicBool::new(false));
        let stage_guard = SetOnDrop(stage_stopped.clone());
        let ran_past_await_point = Arc::new(AtomicBool::new(false));
        let ran_past_await_point_in_stage = ran_past_await_point.clone();
        let probe_aborted = Arc::new(AtomicBool::new(false));
        let probe_aborted_in_stage = probe_aborted.clone();
        pipeline.supervise_stage(
            async move {
                let _guard = stage_guard;
                cancellation_token.cancel();
                // Busy, without yielding, until after the stage has been
                // aborted, and then for a little longer, during which `run()`
                // has to wait. That must end before `run()` gives up on the
                // stage, a whole grace period after the abort, so it is kept
                // short: just long enough for a `run()` that does not wait to
                // return first.
                while !probe_aborted_in_stage.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                std::thread::sleep(STAGE_SHUTDOWN_GRACE_PERIOD / 10);
                tokio::task::yield_now().await;
                ran_past_await_point_in_stage.store(true, Ordering::SeqCst);
            },
            |_| panic!("an aborted stage has no result to record"),
        );

        // Tells the stage above that it has been aborted, without relying on
        // the clock: the stages are aborted in the order they were added, and
        // this one, which is parked, is dropped as soon as it is aborted.
        let probe_guard = SetOnDrop(probe_aborted);
        pipeline.supervise_stage(
            async move {
                let _guard = probe_guard;
                std::future::pending::<()>().await
            },
            |_| panic!("an aborted stage has no result to record"),
        );

        tokio::time::timeout(std::time::Duration::from_secs(30), pipeline.run())
            .await
            .expect("run() must return once the aborted stage has stopped");

        assert!(
            stage_stopped.load(Ordering::SeqCst),
            "run() returned while an aborted stage was still running"
        );
        assert!(
            !ran_past_await_point.load(Ordering::SeqCst),
            "an aborted stage must stop at its next await point"
        );
        assert!(!pipeline.has_error());
        assert!(!pipeline.has_panic());
    }

    // The stage that outlasts the grace period may fail (or finish) on its own
    // before it is aborted. Its result must then be recorded as usual instead
    // of being discarded along with the stages that really are stuck.
    //
    // The clock is paused, so the stage's timer and the grace period expire in
    // that order however late the tasks are scheduled.
    #[tokio::test(start_paused = true)]
    async fn run_records_the_error_of_a_stage_that_finishes_before_it_is_aborted() {
        init_dummy_tracing_subscriber();

        let mut config = create_test_config();
        config.force = true;
        let cancellation_token = create_pipeline_cancellation_token();
        let mut pipeline =
            create_supervision_test_pipeline(vec![], config, cancellation_token.clone());

        // Keeps `run()` waiting until the grace period expires.
        pipeline.supervise_stage(std::future::pending::<()>(), |_| {
            panic!("an aborted stage has no result to record")
        });

        // Fails just before the grace period expires, without observing the
        // cancellation: `run()` gets to it only after the stages are aborted.
        let has_error = pipeline.has_error.clone();
        let errors = pipeline.errors.clone();
        pipeline.supervise_stage(
            async move {
                tokio::time::sleep(STAGE_SHUTDOWN_GRACE_PERIOD / 2).await;
                anyhow::anyhow!("listing failed during shutdown")
            },
            move |join_result| {
                has_error.store(true, Ordering::SeqCst);
                errors.lock().unwrap().push_back(join_result.unwrap());
            },
        );

        cancellation_token.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(30), pipeline.run())
            .await
            .expect("run() must not wait forever for a stage that ignores cancellation");

        assert_eq!(
            pipeline.get_error_messages().unwrap(),
            vec!["listing failed during shutdown".to_string()]
        );
    }

    /// Event callback that never returns from a `DELETE_COMPLETE` event.
    struct StuckOnDeleteEventCallback {
        entered: Arc<tokio::sync::Notify>,
    }

    #[async_trait]
    impl crate::types::event_callback::EventCallback for StuckOnDeleteEventCallback {
        async fn on_event(&mut self, event_data: EventData) {
            if event_data
                .event_type
                .contains(crate::types::event_callback::EventType::DELETE_COMPLETE)
            {
                self.entered.notify_one();
                std::future::pending::<()>().await;
            }
        }
    }

    // A delete worker does not observe the cancellation token while it is
    // processing an object. One stuck there (a stalled S3 request, a blocked
    // event callback) never lets the terminator finish, so the grace period
    // has to cover the wait for the terminator as well.
    #[tokio::test]
    async fn run_returns_after_cancellation_when_a_delete_worker_is_stuck() {
        init_dummy_tracing_subscriber();

        let objects = vec![S3Object::NotVersioning(
            Object::builder()
                .key("stuck.txt")
                .size(1)
                .last_modified(DateTime::from_secs(0))
                .build(),
        )];

        let entered = Arc::new(tokio::sync::Notify::new());
        let mut config = create_test_config();
        config.force = true;
        config.batch_size = 1;
        config.event_manager.register_callback(
            crate::types::event_callback::EventType::DELETE_COMPLETE,
            StuckOnDeleteEventCallback {
                entered: entered.clone(),
            },
            false,
        );

        let cancellation_token = create_pipeline_cancellation_token();
        let mut pipeline =
            create_supervision_test_pipeline(objects, config, cancellation_token.clone());

        let canceller = tokio::spawn(async move {
            entered.notified().await;
            cancellation_token.cancel();
        });

        tokio::time::timeout(std::time::Duration::from_secs(30), pipeline.run())
            .await
            .expect("run() must not wait forever for a stuck delete worker");
        canceller.await.unwrap();

        assert!(!pipeline.has_error(), "an aborted stage is not an error");
        assert!(!pipeline.has_panic(), "an aborted stage is not a panic");
        assert!(
            pipeline.has_warning(),
            "a run whose stages were aborted must not be reported as clean"
        );
    }

    // With --warn-as-error the warning for an aborted stage becomes an error,
    // like any other warning.
    #[tokio::test]
    async fn an_aborted_stage_is_an_error_with_warn_as_error() {
        init_dummy_tracing_subscriber();

        let mut config = create_test_config();
        config.force = true;
        config.warn_as_error = true;
        let cancellation_token = create_pipeline_cancellation_token();
        let mut pipeline =
            create_supervision_test_pipeline(vec![], config, cancellation_token.clone());

        pipeline.supervise_stage(std::future::pending::<()>(), |_| {
            panic!("an aborted stage has no result to record")
        });

        cancellation_token.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(30), pipeline.run())
            .await
            .expect("run() must not wait forever for a stage that ignores cancellation");

        assert!(pipeline.has_warning());
        assert_eq!(
            pipeline.get_error_messages().unwrap(),
            vec!["warnings promoted to errors (--warn-as-error)".to_string()]
        );
    }

    fn create_objects_to_delete(count: usize) -> Vec<S3Object> {
        (0..count)
            .map(|i| {
                S3Object::NotVersioning(
                    Object::builder()
                        .key(format!("object-{i}.txt"))
                        .size(1)
                        .last_modified(DateTime::from_secs(0))
                        .build(),
                )
            })
            .collect()
    }

    /// Event callback that takes a while over every `DELETE_COMPLETE` event.
    struct SlowDeleteEventCallback {
        entered: Arc<tokio::sync::Notify>,
        delay: std::time::Duration,
        events: Arc<Mutex<Vec<EventData>>>,
    }

    #[async_trait]
    impl crate::types::event_callback::EventCallback for SlowDeleteEventCallback {
        async fn on_event(&mut self, event_data: EventData) {
            if event_data
                .event_type
                .contains(crate::types::event_callback::EventType::DELETE_COMPLETE)
            {
                self.entered.notify_one();
                tokio::time::sleep(self.delay).await;
            }
            self.events.lock().unwrap().push(event_data);
        }
    }

    // A delete worker that already holds the response of a DeleteObjects
    // request reports it object by object. With a slow event callback that
    // outlasts the grace period, and the objects are gone by then: the worker
    // must be left to finish, otherwise deleted objects go unreported.
    #[tokio::test]
    async fn run_lets_a_delete_worker_finish_reporting_after_cancellation() {
        init_dummy_tracing_subscriber();

        const OBJECT_COUNT: usize = 40;

        let entered = Arc::new(tokio::sync::Notify::new());
        let recorded_events: Arc<Mutex<Vec<EventData>>> = Arc::new(Mutex::new(Vec::new()));
        let mut config = create_test_config();
        config.force = true;
        config.worker_size = 1;
        config.batch_size = OBJECT_COUNT as u16;
        config.event_manager.register_callback(
            crate::types::event_callback::EventType::ALL_EVENTS,
            SlowDeleteEventCallback {
                entered: entered.clone(),
                // Well within the grace period for one event, four times the
                // grace period for the whole batch.
                delay: STAGE_SHUTDOWN_GRACE_PERIOD / 10,
                events: recorded_events.clone(),
            },
            false,
        );

        let cancellation_token = create_pipeline_cancellation_token();
        let mut pipeline = create_supervision_test_pipeline(
            create_objects_to_delete(OBJECT_COUNT),
            config,
            cancellation_token.clone(),
        );

        // Cancel as soon as the worker starts reporting the batch.
        let canceller = tokio::spawn(async move {
            entered.notified().await;
            cancellation_token.cancel();
        });

        tokio::time::timeout(std::time::Duration::from_secs(30), pipeline.run())
            .await
            .expect("run() must return once the worker has reported the batch");
        canceller.await.unwrap();

        assert_eq!(
            pipeline.get_deletion_stats().stats_deleted_objects,
            OBJECT_COUNT as u64,
            "deleted objects are missing from the statistics"
        );
        let delete_complete_events = recorded_events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| {
                e.event_type
                    .contains(crate::types::event_callback::EventType::DELETE_COMPLETE)
            })
            .count();
        assert_eq!(
            delete_complete_events, OBJECT_COUNT,
            "deleted objects are missing from the event stream"
        );
        assert!(!pipeline.has_warning(), "no stage had to be aborted");
        assert!(!pipeline.has_error());
    }

    // The outcome of a deletion can arrive late in the grace period (a slow
    // DeleteObjects response), with a callback that then takes a while over
    // the first result. Nothing has been reported since the cancellation at
    // that point, which must not make the worker look stuck.
    #[tokio::test]
    async fn a_delete_worker_that_starts_reporting_late_is_not_taken_for_stuck() {
        init_dummy_tracing_subscriber();

        let mut config = create_test_config();
        config.force = true;
        let cancellation_token = create_pipeline_cancellation_token();
        let pipeline = create_supervision_test_pipeline(vec![], config, cancellation_token.clone());

        let reported = Arc::new(AtomicBool::new(false));
        let worker_activity = pipeline.reporting_activity.worker();
        let worker = {
            let worker_activity = worker_activity.clone();
            let reported = reported.clone();
            tokio::spawn(worker_activity.clone().run(async move {
                // The deletion itself, which ends shortly before the grace
                // period does.
                tokio::time::sleep(STAGE_SHUTDOWN_GRACE_PERIOD * 8 / 10).await;

                let reporting = worker_activity.begin();
                // The first result, which is reported after the grace period
                // has ended.
                tokio::time::sleep(STAGE_SHUTDOWN_GRACE_PERIOD * 6 / 10).await;
                worker_activity.record_progress();
                reported.store(true, Ordering::SeqCst);
                drop(reporting);
            }))
        };

        cancellation_token.cancel();
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            pipeline.wait_for_shutdown_grace_period(),
        )
        .await
        .expect("the wait must end once the worker has finished");

        assert!(
            reported.load(Ordering::SeqCst),
            "the stages were to be aborted while a delete worker was reporting"
        );
        assert_eq!(worker.await.unwrap(), Some(()));
    }

    // A delete worker that is not reporting is asked to stop when the grace
    // period is over, and the wait ends as soon as it has.
    //
    // The clock is paused, so the time measured below is the time the wait
    // itself took, without any delay in scheduling this test.
    #[tokio::test(start_paused = true)]
    async fn a_delete_worker_that_is_not_reporting_is_stopped_after_the_grace_period() {
        init_dummy_tracing_subscriber();

        let mut config = create_test_config();
        config.force = true;
        let cancellation_token = create_pipeline_cancellation_token();
        let pipeline = create_supervision_test_pipeline(vec![], config, cancellation_token.clone());

        let worker = tokio::spawn(
            pipeline
                .reporting_activity
                .worker()
                .run(std::future::pending::<()>()),
        );

        cancellation_token.cancel();
        let started = tokio::time::Instant::now();
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            pipeline.wait_for_shutdown_grace_period(),
        )
        .await
        .expect("the wait must end once the worker has stopped");
        let waited = started.elapsed();

        assert!(waited >= STAGE_SHUTDOWN_GRACE_PERIOD);
        assert!(
            waited < STAGE_SHUTDOWN_GRACE_PERIOD * 2,
            "a worker that stopped when asked to was waited for like a stuck one"
        );
        assert_eq!(worker.await.unwrap(), None);
    }

    /// Lets a test hold a thread inside a callback until it says otherwise.
    #[derive(Default)]
    struct Gate {
        open: Mutex<bool>,
        opened: std::sync::Condvar,
    }

    impl Gate {
        fn wait_until_open(&self) {
            let mut open = self.open.lock().unwrap();
            while !*open {
                open = self.opened.wait(open).unwrap();
            }
        }

        fn open(&self) {
            *self.open.lock().unwrap() = true;
            self.opened.notify_all();
        }
    }

    /// Event callback that cancels the pipeline and then blocks its thread in
    /// a `DELETE_COMPLETE` event until the gate is opened. Records the events
    /// it returns from.
    ///
    /// It cancels the pipeline itself: a task woken from here to do it could
    /// be queued behind this very thread and never run.
    struct BlockingDeleteEventCallback {
        cancellation_token: PipelineCancellationToken,
        gate: Arc<Gate>,
        events: Arc<Mutex<Vec<EventData>>>,
    }

    #[async_trait]
    impl crate::types::event_callback::EventCallback for BlockingDeleteEventCallback {
        async fn on_event(&mut self, event_data: EventData) {
            if event_data
                .event_type
                .contains(crate::types::event_callback::EventType::DELETE_COMPLETE)
            {
                self.cancellation_token.cancel();
                self.gate.wait_until_open();
            }
            self.events.lock().unwrap().push(event_data);
        }
    }

    // A callback that blocks its thread cannot be interrupted, and the worker
    // calling it keeps the event callback locked. The completion events need
    // the same lock, so `run()` must give up on them instead of waiting for
    // the callback to return.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn run_returns_when_a_blocked_event_callback_holds_the_callback_lock() {
        init_dummy_tracing_subscriber();

        let gate = Arc::new(Gate::default());
        let recorded_events: Arc<Mutex<Vec<EventData>>> = Arc::new(Mutex::new(Vec::new()));
        let cancellation_token = create_pipeline_cancellation_token();
        let mut config = create_test_config();
        config.force = true;
        config.worker_size = 1;
        config.batch_size = 1;
        config.event_manager.register_callback(
            crate::types::event_callback::EventType::ALL_EVENTS,
            BlockingDeleteEventCallback {
                cancellation_token: cancellation_token.clone(),
                gate: gate.clone(),
                events: recorded_events.clone(),
            },
            false,
        );

        let mut pipeline = create_supervision_test_pipeline(
            create_objects_to_delete(1),
            config,
            cancellation_token,
        );

        // The callback stays blocked until after `run()` has returned.
        let returned = tokio::time::timeout(std::time::Duration::from_secs(30), pipeline.run())
            .await
            .is_ok();
        let events_at_return: Vec<_> = recorded_events
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.event_type)
            .collect();
        gate.open();

        assert!(
            returned,
            "run() waited for an event callback that blocks its thread"
        );
        assert_eq!(
            events_at_return,
            vec![crate::types::event_callback::EventType::PIPELINE_START],
            "no completion event can be delivered while the callback is blocked"
        );
        assert!(
            pipeline.has_warning(),
            "a run with a stage that could not be stopped must not be reported as clean"
        );
        assert!(!pipeline.has_error());
        assert!(!pipeline.has_panic());
    }

    #[tokio::test]
    async fn delete_worker_error_sets_has_error() {
        init_dummy_tracing_subscriber();

        let objects = vec![S3Object::NotVersioning(
            Object::builder()
                .key("error-obj.txt")
                .size(100)
                .last_modified(DateTime::from_secs(0))
                .build(),
        )];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(ErrorDeleteMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.worker_size = 1;
        // Use batch_size > 1 so BatchDeleter is selected; BatchDeleter propagates
        // the delete_objects error via ?, hitting Ok(Err(e)) at line 576.
        config.batch_size = 1000;
        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: true,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        assert!(
            pipeline.has_error(),
            "has_error should be set after delete worker error"
        );
        assert!(
            !pipeline.has_panic(),
            "has_panic should NOT be set for a normal error"
        );

        let errors = pipeline.errors.lock().unwrap();
        assert!(!errors.is_empty(), "Should have recorded an error");
    }

    #[tokio::test]
    async fn delete_worker_panic_sets_has_error_and_has_panic() {
        init_dummy_tracing_subscriber();

        let objects = vec![S3Object::NotVersioning(
            Object::builder()
                .key("panic-obj.txt")
                .size(100)
                .last_modified(DateTime::from_secs(0))
                .build(),
        )];

        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let storage: Storage = Box::new(PanickingDeleteMockStorage {
            objects,
            stats_sender,
            has_warning: has_warning.clone(),
        });

        let mut config = create_test_config();
        config.force = true;
        config.worker_size = 1;
        // Use batch_size > 1 so BatchDeleter is selected; the panic in
        // delete_objects is caught by the double-spawn at line 587.
        config.batch_size = 1000;
        let cancellation_token = create_pipeline_cancellation_token();

        let mut pipeline = DeletionPipeline {
            config,
            target: storage,
            cancellation_token: cancellation_token.clone(),
            stats_receiver,
            has_error: Arc::new(AtomicBool::new(false)),
            has_panic: Arc::new(AtomicBool::new(false)),
            has_warning,
            errors: Arc::new(Mutex::new(VecDeque::new())),
            ready: true,
            prerequisites_checked: true,
            deletion_stats_report: Arc::new(DeletionStatsReport::new()),
            stage_supervisors: Mutex::new(Vec::new()),
            reporting_activity: Arc::default(),
        };

        pipeline.run().await;

        assert!(
            pipeline.has_error(),
            "has_error should be set after delete worker panic"
        );
        assert!(
            pipeline.has_panic(),
            "has_panic should be set after delete worker panic"
        );

        let errors = pipeline.errors.lock().unwrap();
        let panic_error = errors.iter().find(|e| {
            let msg = e.to_string();
            msg.contains("delete worker panicked")
        });
        assert!(
            panic_error.is_some(),
            "Should contain 'delete worker panicked' error, got: {:?}",
            errors.iter().map(|e| e.to_string()).collect::<Vec<_>>()
        );
    }

    // -----------------------------------------------------------------------
    // ErrorDeleteMockStorage method tests
    // -----------------------------------------------------------------------

    fn make_error_delete_mock() -> (
        ErrorDeleteMockStorage,
        async_channel::Receiver<DeletionStatistics>,
    ) {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = ErrorDeleteMockStorage {
            objects: vec![],
            stats_sender,
            has_warning,
        };
        (mock, stats_receiver)
    }

    #[test]
    fn error_delete_mock_is_express_onezone_returns_false() {
        let (mock, _) = make_error_delete_mock();
        assert!(!mock.is_express_onezone_storage());
    }

    #[tokio::test]
    async fn error_delete_mock_list_objects_returns_ok() {
        let (mock, _) = make_error_delete_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_objects(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn error_delete_mock_list_object_versions_returns_ok() {
        let (mock, _) = make_error_delete_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_object_versions(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn error_delete_mock_head_object_returns_ok() {
        let (mock, _) = make_error_delete_mock();
        assert!(mock.head_object("key", None).await.is_ok());
    }

    #[tokio::test]
    async fn error_delete_mock_get_object_tagging_returns_ok() {
        let (mock, _) = make_error_delete_mock();
        assert!(mock.get_object_tagging("key", None).await.is_ok());
    }

    #[tokio::test]
    async fn error_delete_mock_delete_object_returns_err() {
        let (mock, _) = make_error_delete_mock();
        let result = mock.delete_object("key", None, None).await;
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("simulated delete error")
        );
    }

    #[tokio::test]
    async fn error_delete_mock_delete_objects_returns_err() {
        let (mock, _) = make_error_delete_mock();
        let result = mock.delete_objects(vec![]).await;
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("simulated batch delete error")
        );
    }

    #[tokio::test]
    async fn error_delete_mock_is_versioning_enabled_returns_false() {
        let (mock, _) = make_error_delete_mock();
        assert!(!mock.is_versioning_enabled().await.unwrap());
    }

    #[test]
    fn error_delete_mock_get_client_returns_none() {
        let (mock, _) = make_error_delete_mock();
        assert!(mock.get_client().is_none());
    }

    #[tokio::test]
    async fn error_delete_mock_get_stats_sender_works() {
        let (mock, stats_receiver) = make_error_delete_mock();
        let sender = mock.get_stats_sender();
        sender
            .send(DeletionStatistics::DeleteBytes(10))
            .await
            .unwrap();
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(received, DeletionStatistics::DeleteBytes(10)));
    }

    #[tokio::test]
    async fn error_delete_mock_send_stats_delivers_stat() {
        let (mock, stats_receiver) = make_error_delete_mock();
        mock.send_stats(DeletionStatistics::DeleteComplete {
            key: "k".to_string(),
        })
        .await;
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(
            received,
            DeletionStatistics::DeleteComplete { .. }
        ));
    }

    #[test]
    fn error_delete_mock_set_warning_sets_flag() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = ErrorDeleteMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        };
        assert!(!has_warning.load(std::sync::atomic::Ordering::SeqCst));
        mock.set_warning();
        assert!(has_warning.load(std::sync::atomic::Ordering::SeqCst));
    }

    // -----------------------------------------------------------------------
    // PanickingDeleteMockStorage method tests
    // -----------------------------------------------------------------------

    fn make_panicking_delete_mock() -> (
        PanickingDeleteMockStorage,
        async_channel::Receiver<DeletionStatistics>,
    ) {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingDeleteMockStorage {
            objects: vec![],
            stats_sender,
            has_warning,
        };
        (mock, stats_receiver)
    }

    #[test]
    fn panicking_delete_mock_is_express_onezone_returns_false() {
        let (mock, _) = make_panicking_delete_mock();
        assert!(!mock.is_express_onezone_storage());
    }

    #[tokio::test]
    async fn panicking_delete_mock_list_objects_returns_ok() {
        let (mock, _) = make_panicking_delete_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_objects(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn panicking_delete_mock_list_object_versions_returns_ok() {
        let (mock, _) = make_panicking_delete_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_object_versions(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn panicking_delete_mock_head_object_returns_ok() {
        let (mock, _) = make_panicking_delete_mock();
        assert!(mock.head_object("key", None).await.is_ok());
    }

    #[tokio::test]
    async fn panicking_delete_mock_get_object_tagging_returns_ok() {
        let (mock, _) = make_panicking_delete_mock();
        assert!(mock.get_object_tagging("key", None).await.is_ok());
    }

    #[tokio::test]
    async fn panicking_delete_mock_is_versioning_enabled_returns_false() {
        let (mock, _) = make_panicking_delete_mock();
        assert!(!mock.is_versioning_enabled().await.unwrap());
    }

    #[test]
    fn panicking_delete_mock_get_client_returns_none() {
        let (mock, _) = make_panicking_delete_mock();
        assert!(mock.get_client().is_none());
    }

    #[tokio::test]
    async fn panicking_delete_mock_get_stats_sender_works() {
        let (mock, stats_receiver) = make_panicking_delete_mock();
        let sender = mock.get_stats_sender();
        sender
            .send(DeletionStatistics::DeleteBytes(20))
            .await
            .unwrap();
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(received, DeletionStatistics::DeleteBytes(20)));
    }

    #[tokio::test]
    async fn panicking_delete_mock_send_stats_delivers_stat() {
        let (mock, stats_receiver) = make_panicking_delete_mock();
        mock.send_stats(DeletionStatistics::DeleteComplete {
            key: "k".to_string(),
        })
        .await;
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(
            received,
            DeletionStatistics::DeleteComplete { .. }
        ));
    }

    #[test]
    fn panicking_delete_mock_set_warning_sets_flag() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PanickingDeleteMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        };
        assert!(!has_warning.load(std::sync::atomic::Ordering::SeqCst));
        mock.set_warning();
        assert!(has_warning.load(std::sync::atomic::Ordering::SeqCst));
    }

    // -----------------------------------------------------------------------
    // ListingMockStorage method verification tests
    // -----------------------------------------------------------------------

    fn make_listing_mock() -> (
        ListingMockStorage,
        async_channel::Receiver<DeletionStatistics>,
    ) {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning,
        };
        (mock, stats_receiver)
    }

    #[test]
    fn listing_mock_is_express_onezone_returns_false() {
        let (mock, _) = make_listing_mock();
        assert!(!mock.is_express_onezone_storage());
    }

    #[tokio::test]
    async fn listing_mock_list_objects_sends_objects() {
        let obj = S3Object::NotVersioning(
            Object::builder()
                .key("a.txt")
                .size(10)
                .last_modified(DateTime::from_secs(0))
                .build(),
        );
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = ListingMockStorage {
            objects: vec![obj],
            stats_sender,
            has_warning,
        };
        let (sender, receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_objects(&sender, 1000).await.is_ok());
        let received = receiver.try_recv().unwrap();
        assert_eq!(received.key(), "a.txt");
    }

    #[tokio::test]
    async fn listing_mock_list_object_versions_returns_ok() {
        let (mock, _) = make_listing_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_object_versions(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn listing_mock_head_object_returns_ok() {
        let (mock, _) = make_listing_mock();
        assert!(mock.head_object("key", None).await.is_ok());
    }

    #[tokio::test]
    async fn listing_mock_get_object_tagging_returns_ok() {
        let (mock, _) = make_listing_mock();
        let result = mock.get_object_tagging("key", None).await;
        assert!(result.is_ok());
        assert!(result.unwrap().tag_set().is_empty());
    }

    #[tokio::test]
    async fn listing_mock_delete_object_returns_ok() {
        let (mock, _) = make_listing_mock();
        assert!(mock.delete_object("key", None, None).await.is_ok());
    }

    #[tokio::test]
    async fn listing_mock_delete_objects_returns_deleted_keys() {
        let (mock, _) = make_listing_mock();
        let idents = vec![
            aws_sdk_s3::types::ObjectIdentifier::builder()
                .key("x.txt")
                .build()
                .unwrap(),
            aws_sdk_s3::types::ObjectIdentifier::builder()
                .key("y.txt")
                .build()
                .unwrap(),
        ];
        let result = mock.delete_objects(idents).await;
        assert!(result.is_ok());
        let output = result.unwrap();
        let deleted: Vec<&str> = output.deleted().iter().filter_map(|d| d.key()).collect();
        assert_eq!(deleted, vec!["x.txt", "y.txt"]);
    }

    #[tokio::test]
    async fn listing_mock_is_versioning_enabled_returns_false() {
        let (mock, _) = make_listing_mock();
        assert!(!mock.is_versioning_enabled().await.unwrap());
    }

    #[test]
    fn listing_mock_get_client_returns_none() {
        let (mock, _) = make_listing_mock();
        assert!(mock.get_client().is_none());
    }

    #[tokio::test]
    async fn listing_mock_get_stats_sender_works() {
        let (mock, stats_receiver) = make_listing_mock();
        let sender = mock.get_stats_sender();
        sender
            .send(DeletionStatistics::DeleteBytes(55))
            .await
            .unwrap();
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(received, DeletionStatistics::DeleteBytes(55)));
    }

    #[tokio::test]
    async fn listing_mock_send_stats_delivers_stat() {
        let (mock, stats_receiver) = make_listing_mock();
        mock.send_stats(DeletionStatistics::DeleteComplete {
            key: "k".to_string(),
        })
        .await;
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(
            received,
            DeletionStatistics::DeleteComplete { .. }
        ));
    }

    #[test]
    fn listing_mock_set_warning_sets_flag() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = ListingMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
        };
        assert!(!has_warning.load(std::sync::atomic::Ordering::SeqCst));
        mock.set_warning();
        assert!(has_warning.load(std::sync::atomic::Ordering::SeqCst));
    }

    // -----------------------------------------------------------------------
    // PartialFailureMockStorage method verification tests
    // -----------------------------------------------------------------------

    fn make_partial_failure_mock() -> (
        PartialFailureMockStorage,
        async_channel::Receiver<DeletionStatistics>,
    ) {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PartialFailureMockStorage {
            objects: vec![],
            stats_sender,
            has_warning,
            fail_in_batch: Arc::new(vec!["fail.txt".to_string()]),
        };
        (mock, stats_receiver)
    }

    #[test]
    fn partial_failure_mock_is_express_onezone_returns_false() {
        let (mock, _) = make_partial_failure_mock();
        assert!(!mock.is_express_onezone_storage());
    }

    #[tokio::test]
    async fn partial_failure_mock_list_objects_returns_ok() {
        let (mock, _) = make_partial_failure_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_objects(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn partial_failure_mock_list_object_versions_returns_ok() {
        let (mock, _) = make_partial_failure_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_object_versions(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn partial_failure_mock_head_object_returns_ok() {
        let (mock, _) = make_partial_failure_mock();
        assert!(mock.head_object("key", None).await.is_ok());
    }

    #[tokio::test]
    async fn partial_failure_mock_get_object_tagging_returns_ok() {
        let (mock, _) = make_partial_failure_mock();
        let result = mock.get_object_tagging("key", None).await;
        assert!(result.is_ok());
        assert!(result.unwrap().tag_set().is_empty());
    }

    #[tokio::test]
    async fn partial_failure_mock_delete_object_returns_ok() {
        let (mock, _) = make_partial_failure_mock();
        assert!(mock.delete_object("key", None, None).await.is_ok());
    }

    #[tokio::test]
    async fn partial_failure_mock_delete_objects_partial_failure() {
        let (mock, _) = make_partial_failure_mock();
        let idents = vec![
            aws_sdk_s3::types::ObjectIdentifier::builder()
                .key("ok.txt")
                .build()
                .unwrap(),
            aws_sdk_s3::types::ObjectIdentifier::builder()
                .key("fail.txt")
                .build()
                .unwrap(),
        ];
        let result = mock.delete_objects(idents).await.unwrap();
        assert_eq!(result.deleted().len(), 1);
        assert_eq!(result.deleted()[0].key(), Some("ok.txt"));
        assert_eq!(result.errors().len(), 1);
        assert_eq!(result.errors()[0].key(), Some("fail.txt"));
        assert_eq!(result.errors()[0].code(), Some("InternalError"));
    }

    #[tokio::test]
    async fn partial_failure_mock_is_versioning_enabled_returns_false() {
        let (mock, _) = make_partial_failure_mock();
        assert!(!mock.is_versioning_enabled().await.unwrap());
    }

    #[test]
    fn partial_failure_mock_get_client_returns_none() {
        let (mock, _) = make_partial_failure_mock();
        assert!(mock.get_client().is_none());
    }

    #[tokio::test]
    async fn partial_failure_mock_get_stats_sender_works() {
        let (mock, stats_receiver) = make_partial_failure_mock();
        let sender = mock.get_stats_sender();
        sender
            .send(DeletionStatistics::DeleteBytes(33))
            .await
            .unwrap();
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(received, DeletionStatistics::DeleteBytes(33)));
    }

    #[tokio::test]
    async fn partial_failure_mock_send_stats_delivers_stat() {
        let (mock, stats_receiver) = make_partial_failure_mock();
        mock.send_stats(DeletionStatistics::DeleteComplete {
            key: "k".to_string(),
        })
        .await;
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(
            received,
            DeletionStatistics::DeleteComplete { .. }
        ));
    }

    #[test]
    fn partial_failure_mock_set_warning_sets_flag() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = PartialFailureMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
            fail_in_batch: Arc::new(vec![]),
        };
        assert!(!has_warning.load(std::sync::atomic::Ordering::SeqCst));
        mock.set_warning();
        assert!(has_warning.load(std::sync::atomic::Ordering::SeqCst));
    }

    // -----------------------------------------------------------------------
    // FailingListerStorage method verification tests
    // -----------------------------------------------------------------------

    fn make_failing_lister_mock() -> (
        FailingListerStorage,
        async_channel::Receiver<DeletionStatistics>,
    ) {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = FailingListerStorage {
            stats_sender,
            has_warning,
        };
        (mock, stats_receiver)
    }

    #[test]
    fn failing_lister_mock_is_express_onezone_returns_false() {
        let (mock, _) = make_failing_lister_mock();
        assert!(!mock.is_express_onezone_storage());
    }

    #[tokio::test]
    async fn failing_lister_mock_list_objects_returns_err() {
        let (mock, _) = make_failing_lister_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        let result = mock.list_objects(&sender, 1000).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("AccessDenied"));
    }

    #[tokio::test]
    async fn failing_lister_mock_list_object_versions_returns_err() {
        let (mock, _) = make_failing_lister_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        let result = mock.list_object_versions(&sender, 1000).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn failing_lister_mock_head_object_returns_ok() {
        let (mock, _) = make_failing_lister_mock();
        assert!(mock.head_object("key", None).await.is_ok());
    }

    #[tokio::test]
    async fn failing_lister_mock_get_object_tagging_returns_ok() {
        let (mock, _) = make_failing_lister_mock();
        let result = mock.get_object_tagging("key", None).await;
        assert!(result.is_ok());
        assert!(result.unwrap().tag_set().is_empty());
    }

    #[tokio::test]
    async fn failing_lister_mock_delete_object_returns_ok() {
        let (mock, _) = make_failing_lister_mock();
        assert!(mock.delete_object("key", None, None).await.is_ok());
    }

    #[tokio::test]
    async fn failing_lister_mock_delete_objects_returns_ok() {
        let (mock, _) = make_failing_lister_mock();
        assert!(mock.delete_objects(vec![]).await.is_ok());
    }

    #[tokio::test]
    async fn failing_lister_mock_is_versioning_enabled_returns_false() {
        let (mock, _) = make_failing_lister_mock();
        assert!(!mock.is_versioning_enabled().await.unwrap());
    }

    #[test]
    fn failing_lister_mock_get_client_returns_none() {
        let (mock, _) = make_failing_lister_mock();
        assert!(mock.get_client().is_none());
    }

    #[tokio::test]
    async fn failing_lister_mock_get_stats_sender_works() {
        let (mock, stats_receiver) = make_failing_lister_mock();
        let sender = mock.get_stats_sender();
        sender
            .send(DeletionStatistics::DeleteBytes(11))
            .await
            .unwrap();
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(received, DeletionStatistics::DeleteBytes(11)));
    }

    #[tokio::test]
    async fn failing_lister_mock_send_stats_delivers_stat() {
        let (mock, stats_receiver) = make_failing_lister_mock();
        mock.send_stats(DeletionStatistics::DeleteComplete {
            key: "k".to_string(),
        })
        .await;
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(
            received,
            DeletionStatistics::DeleteComplete { .. }
        ));
    }

    #[test]
    fn failing_lister_mock_set_warning_sets_flag() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = FailingListerStorage {
            stats_sender,
            has_warning: has_warning.clone(),
        };
        assert!(!has_warning.load(std::sync::atomic::Ordering::SeqCst));
        mock.set_warning();
        assert!(has_warning.load(std::sync::atomic::Ordering::SeqCst));
    }

    // -----------------------------------------------------------------------
    // NonRetryableFailureMockStorage method verification tests
    // -----------------------------------------------------------------------

    fn make_non_retryable_failure_mock() -> (
        NonRetryableFailureMockStorage,
        async_channel::Receiver<DeletionStatistics>,
    ) {
        let (stats_sender, stats_receiver) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = NonRetryableFailureMockStorage {
            objects: vec![],
            stats_sender,
            has_warning,
            fail_in_batch: Arc::new(vec!["denied.txt".to_string()]),
        };
        (mock, stats_receiver)
    }

    #[test]
    fn non_retryable_failure_mock_is_express_onezone_returns_false() {
        let (mock, _) = make_non_retryable_failure_mock();
        assert!(!mock.is_express_onezone_storage());
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_list_objects_returns_ok() {
        let (mock, _) = make_non_retryable_failure_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_objects(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_list_object_versions_returns_ok() {
        let (mock, _) = make_non_retryable_failure_mock();
        let (sender, _receiver) = async_channel::bounded::<S3Object>(10);
        assert!(mock.list_object_versions(&sender, 1000).await.is_ok());
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_head_object_returns_ok() {
        let (mock, _) = make_non_retryable_failure_mock();
        assert!(mock.head_object("key", None).await.is_ok());
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_get_object_tagging_returns_ok() {
        let (mock, _) = make_non_retryable_failure_mock();
        let result = mock.get_object_tagging("key", None).await;
        assert!(result.is_ok());
        assert!(result.unwrap().tag_set().is_empty());
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_delete_object_returns_ok() {
        let (mock, _) = make_non_retryable_failure_mock();
        assert!(mock.delete_object("key", None, None).await.is_ok());
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_delete_objects_access_denied() {
        let (mock, _) = make_non_retryable_failure_mock();
        let idents = vec![
            aws_sdk_s3::types::ObjectIdentifier::builder()
                .key("ok.txt")
                .build()
                .unwrap(),
            aws_sdk_s3::types::ObjectIdentifier::builder()
                .key("denied.txt")
                .build()
                .unwrap(),
        ];
        let result = mock.delete_objects(idents).await.unwrap();
        assert_eq!(result.deleted().len(), 1);
        assert_eq!(result.deleted()[0].key(), Some("ok.txt"));
        assert_eq!(result.errors().len(), 1);
        assert_eq!(result.errors()[0].key(), Some("denied.txt"));
        assert_eq!(result.errors()[0].code(), Some("AccessDenied"));
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_is_versioning_enabled_returns_false() {
        let (mock, _) = make_non_retryable_failure_mock();
        assert!(!mock.is_versioning_enabled().await.unwrap());
    }

    #[test]
    fn non_retryable_failure_mock_get_client_returns_none() {
        let (mock, _) = make_non_retryable_failure_mock();
        assert!(mock.get_client().is_none());
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_get_stats_sender_works() {
        let (mock, stats_receiver) = make_non_retryable_failure_mock();
        let sender = mock.get_stats_sender();
        sender
            .send(DeletionStatistics::DeleteBytes(77))
            .await
            .unwrap();
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(received, DeletionStatistics::DeleteBytes(77)));
    }

    #[tokio::test]
    async fn non_retryable_failure_mock_send_stats_delivers_stat() {
        let (mock, stats_receiver) = make_non_retryable_failure_mock();
        mock.send_stats(DeletionStatistics::DeleteComplete {
            key: "k".to_string(),
        })
        .await;
        let received = stats_receiver.recv().await.unwrap();
        assert!(matches!(
            received,
            DeletionStatistics::DeleteComplete { .. }
        ));
    }

    #[test]
    fn non_retryable_failure_mock_set_warning_sets_flag() {
        let (stats_sender, _) = async_channel::unbounded();
        let has_warning = Arc::new(AtomicBool::new(false));
        let mock = NonRetryableFailureMockStorage {
            objects: vec![],
            stats_sender,
            has_warning: has_warning.clone(),
            fail_in_batch: Arc::new(vec![]),
        };
        assert!(!has_warning.load(std::sync::atomic::Ordering::SeqCst));
        mock.set_warning();
        assert!(has_warning.load(std::sync::atomic::Ordering::SeqCst));
    }
}
