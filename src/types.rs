//! Plain data types shared by the UI, configuration and yt-dlp layers.

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Instant;

/// Top-level workflow. `SubtitlesOnly` is the "Subtitles/Meta Only" mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DownloadMode {
    #[default]
    Audio,
    VideoAudio,
    VideoOnly,
    SubtitlesOnly,
}

impl DownloadMode {
    pub const ALL: [DownloadMode; 4] = [
        DownloadMode::Audio,
        DownloadMode::VideoAudio,
        DownloadMode::VideoOnly,
        DownloadMode::SubtitlesOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DownloadMode::Audio => "Audio",
            DownloadMode::VideoAudio => "Video+Audio",
            DownloadMode::VideoOnly => "Video Only",
            DownloadMode::SubtitlesOnly => "Subs/Meta Only",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            DownloadMode::Audio => "Extract audio, tag metadata and embed cover art",
            DownloadMode::VideoAudio => "Best video + best audio, merged with ffmpeg",
            DownloadMode::VideoOnly => "Video stream without audio",
            DownloadMode::SubtitlesOnly => "Skip media: subtitles, thumbnail and/or info JSON",
        }
    }

    pub fn index(self) -> usize {
        match self {
            DownloadMode::Audio => 0,
            DownloadMode::VideoAudio => 1,
            DownloadMode::VideoOnly => 2,
            DownloadMode::SubtitlesOnly => 3,
        }
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index % Self::ALL.len()]
    }

    pub fn cycle(self, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let next = (self.index() as isize + delta).rem_euclid(len) as usize;
        Self::from_index(next)
    }
}

/// Target codec/container for audio extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    #[default]
    Opus,
    M4a,
    Flac,
    Mp3,
    Wav,
    /// Keep the best available audio stream without re-encoding.
    Best,
}

impl AudioFormat {
    pub const ALL: [AudioFormat; 6] = [
        AudioFormat::Opus,
        AudioFormat::M4a,
        AudioFormat::Flac,
        AudioFormat::Mp3,
        AudioFormat::Wav,
        AudioFormat::Best,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AudioFormat::Opus => "opus",
            AudioFormat::M4a => "m4a",
            AudioFormat::Flac => "flac",
            AudioFormat::Mp3 => "mp3",
            AudioFormat::Wav => "wav",
            AudioFormat::Best => "best (remux)",
        }
    }

    /// Value passed to `--audio-format`; `None` means "leave the stream as-is".
    pub fn arg(self) -> Option<&'static str> {
        match self {
            AudioFormat::Opus => Some("opus"),
            AudioFormat::M4a => Some("m4a"),
            AudioFormat::Flac => Some("flac"),
            AudioFormat::Mp3 => Some("mp3"),
            AudioFormat::Wav => Some("wav"),
            AudioFormat::Best => None,
        }
    }

    /// `--audio-quality` only makes sense for lossy, re-encoded targets.
    pub fn uses_quality(self) -> bool {
        matches!(
            self,
            AudioFormat::Opus | AudioFormat::M4a | AudioFormat::Mp3
        )
    }

    pub fn index(self) -> usize {
        match self {
            AudioFormat::Opus => 0,
            AudioFormat::M4a => 1,
            AudioFormat::Flac => 2,
            AudioFormat::Mp3 => 3,
            AudioFormat::Wav => 4,
            AudioFormat::Best => 5,
        }
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index % Self::ALL.len()]
    }

    pub fn cycle(self, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let next = (self.index() as isize + delta).rem_euclid(len) as usize;
        Self::from_index(next)
    }
}

/// Maximum vertical resolution for automatic video format selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ResolutionCap {
    #[default]
    #[serde(rename = "best")]
    Best,
    #[serde(rename = "2160p")]
    P2160,
    #[serde(rename = "1440p")]
    P1440,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "480p")]
    P480,
    #[serde(rename = "360p")]
    P360,
}

impl ResolutionCap {
    pub const ALL: [ResolutionCap; 7] = [
        ResolutionCap::Best,
        ResolutionCap::P2160,
        ResolutionCap::P1440,
        ResolutionCap::P1080,
        ResolutionCap::P720,
        ResolutionCap::P480,
        ResolutionCap::P360,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ResolutionCap::Best => "best",
            ResolutionCap::P2160 => "2160p",
            ResolutionCap::P1440 => "1440p",
            ResolutionCap::P1080 => "1080p",
            ResolutionCap::P720 => "720p",
            ResolutionCap::P480 => "480p",
            ResolutionCap::P360 => "360p",
        }
    }

    pub fn height(self) -> Option<u32> {
        match self {
            ResolutionCap::Best => None,
            ResolutionCap::P2160 => Some(2160),
            ResolutionCap::P1440 => Some(1440),
            ResolutionCap::P1080 => Some(1080),
            ResolutionCap::P720 => Some(720),
            ResolutionCap::P480 => Some(480),
            ResolutionCap::P360 => Some(360),
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|v| *v == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index % Self::ALL.len()]
    }

    pub fn cycle(self, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let next = (self.index() as isize + delta).rem_euclid(len) as usize;
        Self::from_index(next)
    }
}

/// Requested output container for video modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Container {
    #[default]
    Auto,
    Mkv,
    Mp4,
    Webm,
}

impl Container {
    pub const ALL: [Container; 4] = [
        Container::Auto,
        Container::Mkv,
        Container::Mp4,
        Container::Webm,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Container::Auto => "auto",
            Container::Mkv => "mkv",
            Container::Mp4 => "mp4",
            Container::Webm => "webm",
        }
    }

    pub fn arg(self) -> Option<&'static str> {
        match self {
            Container::Auto => None,
            Container::Mkv => Some("mkv"),
            Container::Mp4 => Some("mp4"),
            Container::Webm => Some("webm"),
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|v| *v == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index % Self::ALL.len()]
    }

    pub fn cycle(self, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let next = (self.index() as isize + delta).rem_euclid(len) as usize;
        Self::from_index(next)
    }
}

/// What yt-dlp should do with SponsorBlock segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SponsorMode {
    #[default]
    Remove,
    Mark,
}

impl SponsorMode {
    pub fn label(self) -> &'static str {
        match self {
            SponsorMode::Remove => "remove",
            SponsorMode::Mark => "mark",
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            SponsorMode::Remove => "--sponsorblock-remove",
            SponsorMode::Mark => "--sponsorblock-mark",
        }
    }

    pub fn cycle(self, delta: isize) -> Self {
        match (self, delta.rem_euclid(2)) {
            (SponsorMode::Remove, 0) | (SponsorMode::Mark, 1) => SponsorMode::Remove,
            _ => SponsorMode::Mark,
        }
    }
}

/// The five main views of the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Add,
    Batch,
    Queue,
    Options,
    Logs,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Add, Tab::Batch, Tab::Queue, Tab::Options, Tab::Logs];

    pub fn index(self) -> usize {
        match self {
            Tab::Add => 0,
            Tab::Batch => 1,
            Tab::Queue => 2,
            Tab::Options => 3,
            Tab::Logs => 4,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            Tab::Add => "Add / Presets",
            Tab::Batch => "Batch Browser",
            Tab::Queue => "Queue & Progress",
            Tab::Options => "Options & Raw Flags",
            Tab::Logs => "Logs",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Tab::Add => "Add",
            Tab::Batch => "Batch",
            Tab::Queue => "Queue",
            Tab::Options => "Options",
            Tab::Logs => "Logs",
        }
    }

    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len()).unwrap_or(Tab::Add)
    }

    pub fn previous(self) -> Self {
        let idx = (self.index() + Self::ALL.len() - 1) % Self::ALL.len();
        Self::from_index(idx).unwrap_or(Tab::Add)
    }
}

/// Availability reported by yt-dlp for one format.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FormatInfo {
    pub format_id: String,
    pub ext: String,
    pub resolution: String,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub abr: Option<f64>,
    pub tbr: Option<f64>,
    pub filesize: Option<u64>,
    pub format_note: String,
    pub protocol: String,
    pub language: Option<String>,
}

impl FormatInfo {
    pub fn has_video(&self) -> bool {
        matches!(self.vcodec.as_deref(), Some(codec) if codec != "none")
    }

    pub fn has_audio(&self) -> bool {
        matches!(self.acodec.as_deref(), Some(codec) if codec != "none")
    }

    pub fn kind_short(&self) -> &'static str {
        match (self.has_video(), self.has_audio()) {
            (true, true) => "V+A",
            (true, false) => "V",
            (false, true) => "A",
            (false, false) => "-",
        }
    }

    pub fn resolution_label(&self) -> String {
        if !self.resolution.trim().is_empty() && self.resolution != "None" {
            return self.resolution.clone();
        }
        match (self.width, self.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            (None, Some(h)) => format!("{h}p"),
            _ => {
                if self.has_video() {
                    "video".to_string()
                } else {
                    "audio only".to_string()
                }
            }
        }
    }

    /// Compact codec label for the inspector.
    pub fn codecs_label(&self) -> String {
        let short = |c: &Option<String>| -> String {
            match c.as_deref() {
                None => "?".to_string(),
                Some("none") => "-".to_string(),
                Some(v) => v.to_string(),
            }
        };
        format!("{} / {}", short(&self.vcodec), short(&self.acodec))
    }
}

/// One item discovered by the batch metadata scan.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaEntry {
    /// 1-based position in the scanned collection.
    pub index: usize,
    pub id: String,
    pub title: String,
    pub uploader: String,
    pub duration: Option<f64>,
    pub availability: String,
    /// Direct URL that yt-dlp can download.
    pub url: String,
    pub selected: bool,
}

impl MediaEntry {
    pub fn duration_label(&self) -> String {
        format_duration(self.duration)
    }
}

/// Result of a metadata scan: either a single item with formats, or a batch.
#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub title: String,
    pub uploader: String,
    pub webpage_url: Option<String>,
    pub is_collection: bool,
    pub entries: Vec<MediaEntry>,
    pub formats: Vec<FormatInfo>,
}

/// Information about an external tool (`yt-dlp` or `ffmpeg`).
#[derive(Debug, Clone, Default)]
pub struct ToolStatus {
    pub name: String,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
}

impl ToolStatus {
    pub fn available(&self) -> bool {
        self.path.is_some()
    }

    pub fn display_version(&self) -> String {
        self.version.clone().unwrap_or_else(|| "?".to_string())
    }
}

/// Which stream produced a log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogStream {
    Stdout,
    Stderr,
    System,
}

impl LogStream {
    pub fn label(self) -> &'static str {
        match self {
            LogStream::Stdout => "out",
            LogStream::Stderr => "err",
            LogStream::System => "sys",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogLine {
    pub stream: LogStream,
    pub text: String,
    pub timestamp: DateTime<Local>,
}

/// A log line tagged with the job that produced it, for the global log view.
#[derive(Debug, Clone)]
pub struct GlobalLogLine {
    pub job_id: u64,
    pub line: LogLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JobStatus {
    #[default]
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
        )
    }

    pub fn is_active(self) -> bool {
        matches!(self, JobStatus::Running)
    }

    pub fn label(self) -> &'static str {
        match self {
            JobStatus::Queued => "QUEUED",
            JobStatus::Running => "RUNNING",
            JobStatus::Completed => "DONE",
            JobStatus::Failed => "FAILED",
            JobStatus::Cancelled => "CANCELLED",
        }
    }
}

/// Progress information parsed from yt-dlp's custom `--progress-template`.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// 0..=100 when it can be derived from bytes or fragments.
    pub percent: Option<f64>,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub speed_bps: Option<f64>,
    pub eta_secs: Option<u64>,
    pub fragment_index: Option<u64>,
    pub fragment_count: Option<u64>,
    /// Human-readable phase, e.g. "Downloading" or "Extracting audio".
    pub stage: String,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub is_batch: bool,
    /// Full argv, starting with the program name, as shown in the command preview.
    pub command: Vec<String>,
    pub status: JobStatus,
    pub progress: Progress,
    pub pid: Option<u32>,
    pub cancel_requested: bool,
    pub error: Option<String>,
    pub logs: Vec<LogLine>,
    pub created_at: DateTime<Local>,
    pub started_at: Option<DateTime<Local>>,
    pub finished_at: Option<DateTime<Local>>,
    pub exit_code: Option<i32>,
    /// Archive file this job reports to (and its sidecar mapping lives next
    /// to it), captured when the job was queued so later settings edits do not
    /// redirect completed-file records.
    pub archive_path: Option<PathBuf>,
}

impl Job {
    pub fn status_label(&self) -> &'static str {
        if self.status == JobStatus::Running && self.cancel_requested {
            "CANCEL…"
        } else {
            self.status.label()
        }
    }
}

/// State of a running metadata scan.
#[derive(Debug, Clone)]
pub struct ScanState {
    pub scan_id: u64,
    pub label: String,
    pub started: Instant,
}

/// Severity of the status-line notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub level: NoticeLevel,
    pub text: String,
}

impl Notice {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            level: NoticeLevel::Info,
            text: text.into(),
        }
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self {
            level: NoticeLevel::Success,
            text: text.into(),
        }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            level: NoticeLevel::Warning,
            text: text.into(),
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            level: NoticeLevel::Error,
            text: text.into(),
        }
    }
}

/// Format bytes using binary units.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// Format bytes per second using binary units.
pub fn format_speed(bps: f64) -> String {
    if !bps.is_finite() || bps <= 0.0 {
        return "—".to_string();
    }
    format!("{}/s", format_bytes(bps.round() as u64))
}

/// Format seconds as `h:mm:ss` or `m:ss`.
pub fn format_duration(seconds: Option<f64>) -> String {
    let Some(secs) = seconds.filter(|v| v.is_finite() && *v >= 0.0) else {
        return "—".to_string();
    };
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Format an ETA in seconds as a short human string.
pub fn format_eta(seconds: Option<u64>) -> String {
    match seconds {
        None => "—".to_string(),
        Some(s) => format_duration(Some(s as f64)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_helpers_are_sane() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_speed(2_000_000.0), "1.9 MiB/s");
        assert_eq!(format_duration(Some(59.0)), "0:59");
        assert_eq!(format_duration(Some(3661.0)), "1:01:01");
        assert_eq!(format_duration(None), "—");
        assert_eq!(format_eta(Some(75)), "1:15");
    }

    #[test]
    fn cycles_wrap_in_both_directions() {
        assert_eq!(DownloadMode::Audio.cycle(-1), DownloadMode::SubtitlesOnly);
        assert_eq!(DownloadMode::Audio.cycle(1), DownloadMode::VideoAudio);
        assert_eq!(AudioFormat::Opus.cycle(-1), AudioFormat::Best);
        assert_eq!(ResolutionCap::Best.cycle(-1), ResolutionCap::P360);
        assert_eq!(Container::Auto.cycle(2), Container::Mp4);
        assert_eq!(SponsorMode::Mark.cycle(1), SponsorMode::Remove);
        assert_eq!(Tab::Logs.next(), Tab::Add);
        assert_eq!(Tab::Add.previous(), Tab::Logs);
    }
}
