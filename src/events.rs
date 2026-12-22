//! Events sent from background yt-dlp tasks to the UI event loop.

use crate::types::{JobStatus, LogStream, Progress, ScanResult};
use tokio::sync::mpsc;

#[derive(Debug)]
pub struct JobOutcome {
    pub status: JobStatus,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
}

/// Every asynchronous update funnels through one unbounded channel, so the
/// render loop never blocks on child processes or metadata scans.
#[derive(Debug)]
pub enum AppEvent {
    ScanFinished {
        scan_id: u64,
        result: Result<ScanResult, String>,
    },
    JobStarted {
        job_id: u64,
        pid: Option<u32>,
    },
    /// A non-progress stdout/stderr line.
    JobOutput {
        job_id: u64,
        stream: LogStream,
        text: String,
    },
    /// A structured progress update decoded from the `DLP_PROGRESS` template.
    JobProgress {
        job_id: u64,
        progress: Progress,
    },
    /// Final media path reported by yt-dlp's `DLP_FILE` marker; used to keep
    /// the download archive in sync with files that still exist on disk.
    ArchiveFile {
        job_id: u64,
        key: String,
        path: String,
    },
    JobFinished {
        job_id: u64,
        outcome: JobOutcome,
    },
}

pub type EventTx = mpsc::UnboundedSender<AppEvent>;
pub type EventRx = mpsc::UnboundedReceiver<AppEvent>;
