//! Deletion components for the s3rm-rs pipeline.
//!
//! This module contains the ObjectDeleter worker and the Deleter trait
//! with its two implementations: BatchDeleter and SingleDeleter.
//!
//! **Adapted from s3sync**: ObjectDeleter is adapted from s3sync's ObjectSyncer
//! and ObjectDeleter patterns. Content-type, metadata, and tag filtering are
//! performed within the ObjectDeleter because they require API calls
//! (HeadObject / GetObjectTagging).

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::task::Poll;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
#[cfg(test)]
use aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingOutput;
use aws_sdk_s3::primitives::DateTimeFormat;
use aws_sdk_s3::types::Tag;
use aws_smithy_runtime_api::client::result::SdkError;
use aws_smithy_runtime_api::http::Response;
use aws_smithy_types::body::SdkBody;
use fancy_regex::Regex;
use tracing::{debug, error, info, trace, warn};
use urlencoding::encode;

use crate::config::Config;
use crate::stage::{SendResult, Stage};
use crate::types::event_callback::{EventData, EventType};
use crate::types::{DeletionStatistics, DeletionStatsReport, S3Object};

pub mod batch;
pub mod single;

pub use batch::BatchDeleter;
pub use single::SingleDeleter;

// ---------------------------------------------------------------------------
// Deleter trait
// ---------------------------------------------------------------------------

/// Result of a deletion operation, reporting which keys succeeded and which failed.
#[derive(Debug, Clone, Default)]
pub struct DeleteResult {
    /// Keys (with optional version IDs) that were successfully deleted.
    pub deleted: Vec<DeletedKey>,
    /// Keys that failed with error details.
    pub failed: Vec<FailedKey>,
}

/// A successfully deleted key.
#[derive(Debug, Clone)]
pub struct DeletedKey {
    pub key: String,
    pub version_id: Option<String>,
}

/// A key that failed to delete.
#[derive(Debug, Clone)]
pub struct FailedKey {
    pub key: String,
    pub version_id: Option<String>,
    pub error_code: String,
    pub error_message: String,
}

/// Trait for deletion backends (batch or single mode).
///
/// Both BatchDeleter and SingleDeleter implement this trait.
#[async_trait]
pub trait Deleter: Send + Sync {
    /// Delete the given objects from S3.
    ///
    /// Returns detailed results indicating which objects were deleted and which failed.
    async fn delete(&self, objects: &[S3Object], config: &Config) -> Result<DeleteResult>;
}

// ---------------------------------------------------------------------------
// Filter name constants (matching s3sync's naming)
// ---------------------------------------------------------------------------

const INCLUDE_CONTENT_TYPE_REGEX_FILTER_NAME: &str = "include_content_type_regex_filter";
const EXCLUDE_CONTENT_TYPE_REGEX_FILTER_NAME: &str = "exclude_content_type_regex_filter";
const INCLUDE_METADATA_REGEX_FILTER_NAME: &str = "include_metadata_regex_filter";
const EXCLUDE_METADATA_REGEX_FILTER_NAME: &str = "exclude_metadata_regex_filter";
const INCLUDE_TAG_REGEX_FILTER_NAME: &str = "include_tag_regex_filter";
const EXCLUDE_TAG_REGEX_FILTER_NAME: &str = "exclude_tag_regex_filter";
const DELETE_MARKER_ATTRIBUTE_FILTER_NAME: &str = "delete_marker_attribute_filter";

// ---------------------------------------------------------------------------
// ObjectDeleter worker
// ---------------------------------------------------------------------------

/// Pipeline worker that reads objects from the input channel, applies
/// content-type / metadata / tag filters, and deletes matching objects.
///
/// Adapted from s3sync's ObjectSyncer and ObjectDeleter patterns.
pub struct ObjectDeleter {
    worker_index: u16,
    base: Stage,
    deletion_stats_report: Arc<DeletionStatsReport>,
    delete_counter: Arc<AtomicU64>,
    /// Deletion backend: BatchDeleter (batch_size > 1) or SingleDeleter (batch_size == 1).
    deleter: Box<dyn Deleter>,
    /// Buffer of objects that passed filtering, flushed to the deleter at batch boundaries.
    buffer: Vec<S3Object>,
    /// Effective batch size (min of config.batch_size and MAX_BATCH_SIZE).
    effective_batch_size: usize,
    /// Tells the pipeline when this worker is reporting the results of a
    /// deletion, so that a shutdown does not stop it in the middle.
    reporting_activity: Arc<WorkerActivity>,
}

/// Tracks the delete workers of a pipeline, and which of them are reporting
/// the results of a deletion they have already carried out (log lines,
/// statistics, events).
///
/// A worker in that section does not observe the cancellation token, and must
/// not be stopped either: the objects are gone, so cutting the report short
/// leaves them missing from the statistics and the event stream.
///
/// The pipeline therefore does not abort a delete worker's task outright after
/// a cancellation. It asks the workers to stop ([`Self::request_stop`]), and
/// each worker acts on that itself, between two polls and only while it is not
/// reporting (see [`WorkerActivity::run`]). Whether a worker is reporting is
/// decided on the worker's own task, so it cannot change between the check and
/// the stop. The task is only aborted once the worker has made no progress for
/// a whole grace period.
#[derive(Debug, Default)]
pub(crate) struct ReportingActivity {
    /// Number of workers that have not finished or been stopped yet.
    running: AtomicUsize,
    /// Number of workers currently reporting results.
    reporting: AtomicUsize,
    /// Counts the steps taken while reporting: a report started, a result
    /// reported, a report finished.
    progress: AtomicU64,
    /// Cancelled to ask the workers to stop.
    stop: tokio_util::sync::CancellationToken,
}

impl ReportingActivity {
    /// Number of workers that have not finished or been stopped yet.
    pub(crate) fn running(&self) -> usize {
        self.running.load(Ordering::SeqCst)
    }

    /// Number of workers that are reporting results right now.
    pub(crate) fn reporting(&self) -> usize {
        self.reporting.load(Ordering::SeqCst)
    }

    /// Changes whenever a worker starts a report, reports a result or finishes
    /// a report. Only its changes are meaningful: a value that stays the same
    /// means that no worker is getting on with a report.
    ///
    /// Read it after [`Self::reporting`]: a worker counts its step before it
    /// shows up as reporting, so a worker seen reporting is never mistaken for
    /// one that has made no progress since before it started.
    pub(crate) fn progress(&self) -> u64 {
        self.progress.load(Ordering::SeqCst)
    }

    /// Ask every worker to stop as soon as it is not reporting results.
    pub(crate) fn request_stop(&self) {
        self.stop.cancel();
    }

    /// Register a delete worker. It counts as running until the future
    /// returned by [`WorkerActivity::run`] has completed or been dropped.
    pub(crate) fn worker(self: &Arc<Self>) -> Arc<WorkerActivity> {
        Arc::new(WorkerActivity {
            shared: self.clone(),
            reporting: AtomicBool::new(false),
        })
    }
}

/// One delete worker's share of a [`ReportingActivity`].
#[derive(Debug, Default)]
pub(crate) struct WorkerActivity {
    shared: Arc<ReportingActivity>,
    /// Whether this worker is reporting results right now.
    reporting: AtomicBool,
}

impl WorkerActivity {
    /// Run `worker` until it completes or is stopped by
    /// [`ReportingActivity::request_stop`], in which case `None` is returned.
    ///
    /// A stop request takes effect between two polls of `worker`, and only
    /// when the worker is not reporting results at that point. A worker that
    /// is reporting carries on, and is stopped once it has finished the report
    /// and next waits for something.
    pub(crate) fn run<F>(self: Arc<Self>, worker: F) -> impl Future<Output = Option<F::Output>>
    where
        F: Future,
    {
        self.shared.running.fetch_add(1, Ordering::SeqCst);
        let running = RunningGuard(self.shared.clone());

        async move {
            let _running = running;
            let stop = self.shared.stop.clone();
            let stop_requested = stop.cancelled();
            tokio::pin!(worker, stop_requested);

            std::future::poll_fn(|cx| {
                let must_stop = || stop.is_cancelled() && !self.reporting.load(Ordering::SeqCst);

                if must_stop() {
                    return Poll::Ready(None);
                }
                if let Poll::Ready(output) = worker.as_mut().poll(cx) {
                    return Poll::Ready(Some(output));
                }
                // The worker is waiting for something. Stop it if that was
                // asked for in the meantime (or earlier, while it was
                // reporting), and otherwise make sure to be woken when it is.
                if !stop.is_cancelled() && stop_requested.as_mut().poll(cx).is_pending() {
                    return Poll::Pending;
                }
                if must_stop() {
                    Poll::Ready(None)
                } else {
                    Poll::Pending
                }
            })
            .await
        }
    }

    /// Mark the worker as reporting until the returned guard is dropped.
    pub(crate) fn begin(self: &Arc<Self>) -> ReportingGuard {
        // The step is counted first: see `ReportingActivity::progress`.
        self.record_progress();
        self.reporting.store(true, Ordering::SeqCst);
        self.shared.reporting.fetch_add(1, Ordering::SeqCst);
        ReportingGuard(self.clone())
    }

    /// Count one reported result.
    pub(crate) fn record_progress(&self) {
        self.shared.progress.fetch_add(1, Ordering::SeqCst);
    }
}

/// Marks a worker as reporting results. Dropped when the worker has finished
/// reporting, and also when its task is aborted while doing so.
pub(crate) struct ReportingGuard(Arc<WorkerActivity>);

impl Drop for ReportingGuard {
    fn drop(&mut self) {
        // Finishing a report is a step too, so that a worker that has just
        // finished one is not taken for a worker that is stuck.
        self.0.record_progress();
        self.0.shared.reporting.fetch_sub(1, Ordering::SeqCst);
        self.0.reporting.store(false, Ordering::SeqCst);
    }
}

/// Counts a worker as running until it is dropped.
struct RunningGuard(Arc<ReportingActivity>);

impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ObjectDeleter {
    pub fn new(
        base: Stage,
        worker_index: u16,
        deletion_stats_report: Arc<DeletionStatsReport>,
        delete_counter: Arc<AtomicU64>,
    ) -> Self {
        // Clone the target storage for the deleter backend.
        let target_storage = base.target.clone();
        let cancellation_token = base.cancellation_token.clone();

        let effective_batch_size = if base.config.batch_size <= 1 {
            1
        } else {
            (base.config.batch_size as usize).min(batch::MAX_BATCH_SIZE)
        };

        let deleter: Box<dyn Deleter> = if base.config.batch_size <= 1 {
            Box::new(SingleDeleter::new(target_storage))
        } else {
            Box::new(BatchDeleter::new(target_storage).with_cancellation_token(cancellation_token))
        };

        Self {
            worker_index,
            base,
            deletion_stats_report,
            delete_counter,
            deleter,
            buffer: Vec::with_capacity(effective_batch_size),
            effective_batch_size,
            reporting_activity: Arc::default(),
        }
    }

    /// Share the record of result reporting with the pipeline, which reads it
    /// to decide when a worker can be stopped after a cancellation.
    pub(crate) fn with_reporting_activity(
        mut self,
        reporting_activity: Arc<WorkerActivity>,
    ) -> Self {
        self.reporting_activity = reporting_activity;
        self
    }

    /// Main entry point: read objects from channel, filter, and delete.
    pub async fn delete(&mut self) -> Result<()> {
        debug!(worker_index = self.worker_index, "delete worker started.");
        self.receive_and_delete().await
    }

    async fn receive_and_delete(&mut self) -> Result<()> {
        loop {
            tokio::select! {
                recv_result = self.base.receiver.as_ref().expect("ObjectDeleter receiver not initialized").recv() => {
                    match recv_result {
                        Ok(object) => {
                            self.process_object(object).await?;
                            // Check if process_object triggered cancellation
                            // (e.g. max_delete threshold — buffer already flushed).
                            if self.base.cancellation_token.is_cancelled() {
                                info!(worker_index = self.worker_index, "delete worker has been cancelled.");
                                return Ok(());
                            }
                        },
                        Err(_) if self.base.receiver.as_ref().expect("ObjectDeleter receiver not initialized").is_closed() => {
                            // Channel closed: all senders dropped. Flush remaining buffer.
                            self.delete_buffered_objects().await?;
                            debug!(worker_index = self.worker_index, "delete worker has been completed.");
                            break;
                        }
                        Err(e) => {
                            error!(worker_index = self.worker_index, error = %e, "unexpected channel error.");
                            break;
                        }
                    }
                },
                _ = self.base.cancellation_token.cancelled() => {
                    info!(worker_index = self.worker_index, "delete worker has been cancelled.");
                    return Ok(());
                }
            }
        }

        Ok(())
    }

    async fn process_object(&mut self, object: S3Object) -> Result<()> {
        if self.apply_head_object_filters(&object).await? {
            return Ok(());
        }

        if self.apply_tag_filters(&object).await? {
            return Ok(());
        }

        if self.check_max_delete(&object).await? {
            return Ok(());
        }

        self.buffer_and_delete(object).await
    }

    /// Check max_delete threshold. Returns `Ok(true)` if the threshold was
    /// exceeded and the pipeline has been cancelled.
    ///
    /// When the threshold is exceeded, the already-buffered objects are
    /// flushed (deleted) before cancelling the pipeline.
    async fn check_max_delete(&mut self, object: &S3Object) -> Result<bool> {
        let deleted_count = self.delete_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(max_delete) = self.base.config.max_delete else {
            return Ok(false);
        };

        if deleted_count <= max_delete {
            return Ok(false);
        }

        // Flush buffered objects that were already allowed before cancelling.
        self.delete_buffered_objects().await?;

        self.base
            .send_stats(DeletionStatistics::DeleteError {
                key: object.key().to_string(),
            })
            .await;
        self.base.set_warning();

        let message = "--max-delete has been reached. delete operation has been cancelled.";
        warn!(key = object.key(), message);

        let mut event_data = EventData::new(EventType::DELETE_FAILED);
        event_data.key = Some(object.key().to_string());
        event_data.message = Some(message.to_string());
        self.base
            .config
            .event_manager
            .trigger_event(event_data)
            .await;

        self.base.cancellation_token.cancel();
        Ok(true)
    }

    /// Apply content-type and metadata filters via HeadObject.
    /// Returns `Ok(true)` if the object was filtered out or not found (404).
    /// Returns `Err` on fatal API errors (which also cancels the pipeline).
    async fn apply_head_object_filters(&self, object: &S3Object) -> Result<bool> {
        let fc = &self.base.config.filter_config;
        let needs_head_object = fc.include_content_type_regex.is_some()
            || fc.exclude_content_type_regex.is_some()
            || fc.include_metadata_regex.is_some()
            || fc.exclude_metadata_regex.is_some();

        if !needs_head_object {
            return Ok(false);
        }

        let key = object.key();

        // A delete marker has no content-type or user metadata, so a
        // content-type/metadata filter cannot meaningfully describe it. Exclude
        // markers from deletion whenever such a filter is active: deleting a
        // latest delete marker resurrects the object it hides, which an
        // attribute-scoped run never intends. (This also avoids the HTTP 405 a
        // HeadObject on a delete-marker version returns, which would otherwise
        // cancel the whole pipeline.) A full purge without attribute filters, or
        // an explicit --filter-delete-marker-only run, still deletes markers.
        if object.is_delete_marker() {
            self.emit_filter_skip(object, DELETE_MARKER_ATTRIBUTE_FILTER_NAME)
                .await;
            return Ok(true);
        }

        let head_output = match self
            .base
            .target
            .head_object(key, object.version_id().map(|v| v.to_string()))
            .await
        {
            Ok(output) => Some(output),
            Err(e) => {
                return self.handle_api_error(&e, key, "head_object").await;
            }
        };

        // Content-type filters
        let content_type = head_output.as_ref().and_then(|o| o.content_type());
        if !self.decide_delete_by_regex(
            key,
            fc.include_content_type_regex.as_ref(),
            content_type,
            INCLUDE_CONTENT_TYPE_REGEX_FILTER_NAME,
            true,
        )? {
            self.emit_filter_skip(object, INCLUDE_CONTENT_TYPE_REGEX_FILTER_NAME)
                .await;
            return Ok(true);
        }
        if !self.decide_delete_by_regex(
            key,
            fc.exclude_content_type_regex.as_ref(),
            content_type,
            EXCLUDE_CONTENT_TYPE_REGEX_FILTER_NAME,
            false,
        )? {
            self.emit_filter_skip(object, EXCLUDE_CONTENT_TYPE_REGEX_FILTER_NAME)
                .await;
            return Ok(true);
        }

        // Metadata filters
        let formatted_metadata = head_output
            .as_ref()
            .and_then(|o| o.metadata())
            .filter(|m| !m.is_empty())
            .map(format_metadata);
        let formatted_metadata_ref = formatted_metadata.as_deref();
        if !self.decide_delete_by_regex(
            key,
            fc.include_metadata_regex.as_ref(),
            formatted_metadata_ref,
            INCLUDE_METADATA_REGEX_FILTER_NAME,
            true,
        )? {
            self.emit_filter_skip(object, INCLUDE_METADATA_REGEX_FILTER_NAME)
                .await;
            return Ok(true);
        }
        if !self.decide_delete_by_regex(
            key,
            fc.exclude_metadata_regex.as_ref(),
            formatted_metadata_ref,
            EXCLUDE_METADATA_REGEX_FILTER_NAME,
            false,
        )? {
            self.emit_filter_skip(object, EXCLUDE_METADATA_REGEX_FILTER_NAME)
                .await;
            return Ok(true);
        }

        Ok(false)
    }

    /// Apply tag filters via GetObjectTagging.
    /// Returns `Ok(true)` if the object was filtered out or not found (404).
    /// Returns `Err` on fatal API errors (which also cancels the pipeline).
    async fn apply_tag_filters(&self, object: &S3Object) -> Result<bool> {
        let fc = &self.base.config.filter_config;
        let needs_tagging = fc.include_tag_regex.is_some() || fc.exclude_tag_regex.is_some();

        if !needs_tagging {
            return Ok(false);
        }

        let key = object.key();

        // A delete marker cannot be tagged, so a tag filter cannot meaningfully
        // describe it. Exclude markers from deletion whenever a tag filter is
        // active: deleting a latest delete marker resurrects the object it
        // hides, which a tag-scoped run never intends. (This also avoids the
        // HTTP 405 a GetObjectTagging on a delete-marker version returns, which
        // would otherwise cancel the whole pipeline.) A full purge without tag
        // filters, or an explicit --filter-delete-marker-only run, still deletes
        // markers.
        if object.is_delete_marker() {
            self.emit_filter_skip(object, DELETE_MARKER_ATTRIBUTE_FILTER_NAME)
                .await;
            return Ok(true);
        }

        let tagging_output = match self
            .base
            .target
            .get_object_tagging(key, object.version_id().map(|v| v.to_string()))
            .await
        {
            Ok(output) => Some(output),
            Err(e) => {
                return self.handle_api_error(&e, key, "get_object_tagging").await;
            }
        };

        let formatted_tags = tagging_output.as_ref().map(|o| format_tags(o.tag_set()));
        let formatted_tags_ref = formatted_tags.as_deref();
        if !self.decide_delete_by_regex(
            key,
            fc.include_tag_regex.as_ref(),
            formatted_tags_ref,
            INCLUDE_TAG_REGEX_FILTER_NAME,
            true,
        )? {
            self.emit_filter_skip(object, INCLUDE_TAG_REGEX_FILTER_NAME)
                .await;
            return Ok(true);
        }
        if !self.decide_delete_by_regex(
            key,
            fc.exclude_tag_regex.as_ref(),
            formatted_tags_ref,
            EXCLUDE_TAG_REGEX_FILTER_NAME,
            false,
        )? {
            self.emit_filter_skip(object, EXCLUDE_TAG_REGEX_FILTER_NAME)
                .await;
            return Ok(true);
        }

        Ok(false)
    }

    /// Handle a not-found or fatal API error from HeadObject / GetObjectTagging.
    /// Returns `Ok(true)` to skip the object on 404, or `Err` on fatal errors.
    async fn handle_api_error(
        &self,
        error: &anyhow::Error,
        key: &str,
        operation: &str,
    ) -> Result<bool> {
        if is_not_found_error(error) {
            debug!(
                worker_index = self.worker_index,
                key = key,
                "object not found during {}, skipping.",
                operation,
            );
            self.base
                .send_stats(DeletionStatistics::DeleteSkip {
                    key: key.to_string(),
                })
                .await;
            return Ok(true);
        }

        self.base.cancellation_token.cancel();
        error!(
            worker_index = self.worker_index,
            key = key,
            error = %error,
            "{} failed.",
            operation,
        );
        Err(anyhow!("{:#}", error).context(format!("{} failed for key: {}", operation, key)))
    }

    /// Buffer an object for batch deletion, flushing when the batch is full.
    async fn buffer_and_delete(&mut self, object: S3Object) -> Result<()> {
        self.buffer.push(object);
        if self.buffer.len() >= self.effective_batch_size {
            self.delete_buffered_objects().await?;
        }
        Ok(())
    }

    /// Delete buffered objects by delegating to the Deleter backend
    /// (BatchDeleter or SingleDeleter).
    ///
    /// In dry-run mode, actual S3 API calls are skipped. All objects are
    /// treated as successfully deleted and statistics/events are emitted
    /// with `dry_run = true`.
    async fn delete_buffered_objects(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }

        // Exit immediately if pipeline was cancelled (e.g. max_delete threshold).
        if self.base.cancellation_token.is_cancelled() {
            return Ok(());
        }

        let batch = std::mem::take(&mut self.buffer);
        let is_dry_run = self.base.config.dry_run;

        // Build a lookup from (key, version_id) to object for resolving sizes after deletion.
        // Using composite key avoids collisions when multiple versions of the same key
        // are in the same batch.
        let obj_by_key: HashMap<(String, Option<String>), &S3Object> = batch
            .iter()
            .map(|o| {
                let key = o.key().to_string();
                let version_id = o.version_id().map(|v| v.to_string());
                ((key, version_id), o)
            })
            .collect();

        // In dry-run mode, simulate successful deletion for all objects
        // without making any S3 API calls.
        let delete_result = if is_dry_run {
            DeleteResult {
                deleted: batch
                    .iter()
                    .map(|o| DeletedKey {
                        key: o.key().to_string(),
                        version_id: o.version_id().map(|v| v.to_string()),
                    })
                    .collect(),
                ..DeleteResult::default()
            }
        } else {
            match self.deleter.delete(&batch, &self.base.config).await {
                Ok(result) => result,
                Err(e) => {
                    // Entire operation failed — cancel pipeline
                    self.base.cancellation_token.cancel();
                    error!(
                        worker_index = self.worker_index,
                        error = %e,
                        "delete worker has been cancelled with error."
                    );
                    return Err(e.context("delete worker has been cancelled with error."));
                }
            }
        };

        // From here on the outcome of the deletion is known and only has to be
        // reported. Nothing below checks the cancellation token, and the guard
        // keeps the pipeline from stopping this worker while it makes progress.
        let reporting = self.reporting_activity.begin();

        // Emit per-object stats and events for successes.
        for dk in &delete_result.deleted {
            let lookup_key = (dk.key.clone(), dk.version_id.clone());
            let size = obj_by_key
                .get(&lookup_key)
                .map(|o| o.size() as u64)
                .unwrap_or(0);

            // Per-object info logging (matching s3sync pattern).
            // Dry-run uses "[dry-run]" prefix like s3sync's storage layer.
            let version_id_str = dk.version_id.as_deref().unwrap_or("");
            let last_modified_str = obj_by_key
                .get(&lookup_key)
                .map(|o| {
                    o.last_modified()
                        .fmt(DateTimeFormat::DateTime)
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            if is_dry_run {
                info!(
                    key = dk.key.as_str(),
                    version_id = version_id_str,
                    size = size,
                    last_modified = last_modified_str.as_str(),
                    "[dry-run] delete completed.",
                );
            } else {
                info!(
                    key = dk.key.as_str(),
                    version_id = version_id_str,
                    size = size,
                    last_modified = last_modified_str.as_str(),
                    "delete completed.",
                );
            }

            self.deletion_stats_report.increment_deleted(size);

            self.base
                .send_stats(DeletionStatistics::DeleteComplete {
                    key: dk.key.clone(),
                })
                .await;
            self.base
                .send_stats(DeletionStatistics::DeleteBytes(size))
                .await;

            let mut event_data = EventData::new(EventType::DELETE_COMPLETE);
            event_data.dry_run = is_dry_run;
            event_data.key = Some(dk.key.clone());
            event_data.version_id = dk.version_id.clone();
            event_data.size = Some(size);
            event_data.last_modified = Some(last_modified_str.clone());
            self.base
                .config
                .event_manager
                .trigger_event(event_data)
                .await;
            self.reporting_activity.record_progress();
        }

        // Emit per-object stats and events for failures.
        // Note: DeleteError stats are emitted by the Deleter (BatchDeleter/SingleDeleter).
        for fk in &delete_result.failed {
            self.deletion_stats_report.increment_failed();

            let mut event_data = EventData::new(EventType::DELETE_FAILED);
            event_data.dry_run = is_dry_run;
            event_data.key = Some(fk.key.clone());
            event_data.version_id = fk.version_id.clone();
            event_data.error_message = Some(format!("{}: {}", fk.error_code, fk.error_message));
            self.base
                .config
                .event_manager
                .trigger_event(event_data)
                .await;
            self.reporting_activity.record_progress();
        }

        drop(reporting);

        // Set warning flag and optionally stop pipeline on deletion failures.
        if !delete_result.failed.is_empty() {
            self.base.set_warning();

            if self.base.config.warn_as_error {
                warn!(
                    worker_index = self.worker_index,
                    failed_count = delete_result.failed.len(),
                    "deletion failures promoted to error (--warn-as-error). cancelling pipeline.",
                );
                self.base.cancellation_token.cancel();
                return Ok(());
            }
        }

        // Forward all objects to next stage
        for obj in batch {
            if self.base.send(obj).await? == SendResult::Closed {
                return Ok(());
            }
        }

        Ok(())
    }

    /// Emit a `DeleteSkip` stat and a `DELETE_FILTERED` event for an object
    /// rejected by a content-type, metadata, or tag filter in the deleter.
    async fn emit_filter_skip(&self, object: &S3Object, filter_name: &str) {
        self.base
            .send_stats(DeletionStatistics::DeleteSkip {
                key: object.key().to_string(),
            })
            .await;

        if self.base.config.event_manager.is_callback_registered() {
            let mut event_data = EventData::new(EventType::DELETE_FILTERED);
            event_data.key = Some(object.key().to_string());
            event_data.version_id = object.version_id().map(|v| v.to_string());
            event_data.size = Some(object.size() as u64);
            event_data.last_modified = Some(
                object
                    .last_modified()
                    .fmt(DateTimeFormat::DateTime)
                    .unwrap_or_default(),
            );
            event_data.message = Some(format!("Object filtered by {filter_name}"));
            self.base
                .config
                .event_manager
                .trigger_event(event_data)
                .await;
        }
    }

    // -----------------------------------------------------------------------
    // Unified regex filter (replaces six near-identical filter methods)
    // -----------------------------------------------------------------------

    /// Evaluate a regex filter against an optional pre-formatted value.
    ///
    /// Returns `Ok(true)` if the object passes the filter (should proceed to deletion).
    /// - `regex` is `None` → filter disabled → always passes.
    /// - `formatted_value` is `None` → include filters reject, exclude filters pass.
    /// - Otherwise, include filters pass on match, exclude filters pass on non-match.
    ///
    /// Returns `Err` if the regex engine fails (e.g. backtracking limit exceeded).
    fn decide_delete_by_regex(
        &self,
        key: &str,
        regex: Option<&Regex>,
        formatted_value: Option<&str>,
        filter_name: &str,
        is_include: bool,
    ) -> Result<bool> {
        let Some(regex) = regex else {
            return Ok(true);
        };

        let Some(value) = formatted_value else {
            trace!(
                name = filter_name,
                worker_index = self.worker_index,
                key = key,
                "value = None",
            );
            return Ok(!is_include);
        };

        let is_match = regex.is_match(value).map_err(|e| {
            anyhow!(
                "regex match failed for filter '{}', key '{}': {}",
                filter_name,
                key,
                e
            )
        })?;

        trace!(
            name = filter_name,
            worker_index = self.worker_index,
            key = key,
            value = value,
            is_match = is_match,
        );

        Ok(if is_include { is_match } else { !is_match })
    }
}

// ---------------------------------------------------------------------------
// Formatting helpers (adapted from s3sync)
// ---------------------------------------------------------------------------

/// Format metadata key-value pairs as a sorted comma-separated string for regex matching.
///
/// Reused from s3sync's `format_metadata` function in `src/types/mod.rs`.
pub fn format_metadata(metadata: &HashMap<String, String>) -> String {
    let mut sorted_keys: Vec<&String> = metadata.keys().collect();
    sorted_keys.sort();

    sorted_keys
        .iter()
        .map(|key| {
            let value = encode(&metadata[*key]).to_string();
            format!("{key}={value}")
        })
        .collect::<Vec<String>>()
        .join(",")
}

/// Format tag key-value pairs as an ampersand-separated string for regex matching.
///
/// Reused from s3sync's `format_tags` function in `src/types/mod.rs`.
pub fn format_tags(tags: &[Tag]) -> String {
    let mut tags = tags
        .iter()
        .map(|tag| (tag.key(), tag.value()))
        .collect::<Vec<_>>();

    tags.sort_by(|a, b| a.0.cmp(b.0));

    tags.iter()
        .map(|(key, value)| {
            let escaped_key = encode(key).to_string();
            let encoded_value = encode(value).to_string();
            format!("{escaped_key}={encoded_value}")
        })
        .collect::<Vec<String>>()
        .join("&")
}

/// Generate a tagging string from GetObjectTaggingOutput for display/logging.
///
/// Reused from s3sync's `generate_tagging_string` function in `src/pipeline/syncer.rs`.
#[cfg(test)]
pub fn generate_tagging_string(
    get_object_tagging_output: &Option<GetObjectTaggingOutput>,
) -> Option<String> {
    let output = get_object_tagging_output.as_ref()?;

    let tags = output.tag_set();
    if tags.is_empty() {
        return Some(String::new());
    }

    Some(
        tags.iter()
            .map(|tag| format!("{}={}", encode(tag.key()), encode(tag.value())))
            .collect::<Vec<_>>()
            .join("&"),
    )
}

// ---------------------------------------------------------------------------
// Error classification helpers (adapted from s3sync)
// ---------------------------------------------------------------------------

/// Check if the error is a "not found" (404) error.
fn is_not_found_error(err: &anyhow::Error) -> bool {
    // HeadObject NotFound
    if let Some(SdkError::ServiceError(e)) = err
        .downcast_ref::<SdkError<aws_sdk_s3::operation::head_object::HeadObjectError, Response<SdkBody>>>()
    {
        if matches!(
            e.err(),
            aws_sdk_s3::operation::head_object::HeadObjectError::NotFound(_)
        ) {
            return true;
        }
    }

    // GetObjectTagging 404
    if let Some(SdkError::ServiceError(e)) = err.downcast_ref::<SdkError<
        aws_sdk_s3::operation::get_object_tagging::GetObjectTaggingError,
        Response<SdkBody>,
    >>() {
        if let Some(code) = e.err().meta().code() {
            if code == "NoSuchKey" || code == "NotFound" {
                return true;
            }
        }
        if e.raw().status().as_u16() == 404 {
            return true;
        }
    }

    false
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
