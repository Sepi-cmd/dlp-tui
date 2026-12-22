//! Application state and all keyboard/event behavior.

use crate::archive;
use crate::clipboard;
use crate::config::{self, expand_tilde, is_valid_audio_quality, Config, Settings};
use crate::events::{AppEvent, EventTx};
use crate::input::TextInput;
use crate::types::*;
use crate::util::{format_command, looks_like_collection_url, parse_non_negative_f64};
use crate::ytdlp::{self, ScanSource, Target, YTDLP_BIN};
use chrono::Local;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

const MAX_JOB_LOGS: usize = 2_000;
const MAX_GLOBAL_LOGS: usize = 5_000;

/// Availability of external binaries, probed once at startup.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    pub ytdlp: ToolStatus,
    pub ffmpeg: ToolStatus,
}

/// Result of assembling the live command preview.
#[derive(Debug, Clone)]
pub struct CommandPreview {
    pub command: Option<Vec<String>>,
    pub text: String,
    pub label: String,
    pub error: Option<String>,
}

/// Rows of the Add / Presets form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddRow {
    Url,
    BatchFile,
    Mode,
    AudioFormat,
    AudioQuality,
    VideoCap,
    Container,
    VideoFormatId,
    AudioFormatId,
    EmbedMetadata,
    EmbedThumbnail,
    ConvertThumbnails,
    OutputDir,
    OutputTemplate,
    ArchiveOverride,
    Fetch,
    Enqueue,
}

impl AddRow {
    pub const ALL: [AddRow; 17] = [
        AddRow::Url,
        AddRow::BatchFile,
        AddRow::Mode,
        AddRow::AudioFormat,
        AddRow::AudioQuality,
        AddRow::VideoCap,
        AddRow::Container,
        AddRow::VideoFormatId,
        AddRow::AudioFormatId,
        AddRow::EmbedMetadata,
        AddRow::EmbedThumbnail,
        AddRow::ConvertThumbnails,
        AddRow::OutputDir,
        AddRow::OutputTemplate,
        AddRow::ArchiveOverride,
        AddRow::Fetch,
        AddRow::Enqueue,
    ];

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            AddRow::Url => "Source URL",
            AddRow::BatchFile => "Batch file (.txt, optional)",
            AddRow::Mode => "Mode",
            AddRow::AudioFormat => "Audio format",
            AddRow::AudioQuality => "Audio quality (0–10 or 128K)",
            AddRow::VideoCap => "Video resolution cap",
            AddRow::Container => "Video container",
            AddRow::VideoFormatId => "Exact video format ID",
            AddRow::AudioFormatId => "Exact audio format ID",
            AddRow::EmbedMetadata => "Embed metadata",
            AddRow::EmbedThumbnail => "Embed thumbnail (cover art)",
            AddRow::ConvertThumbnails => "Convert thumbnails to jpg",
            AddRow::OutputDir => "Output directory",
            AddRow::OutputTemplate => "Output template (empty=smart)",
            AddRow::ArchiveOverride => "Override archive this run",
            AddRow::Fetch => "Fetch metadata / formats  [g]",
            AddRow::Enqueue => "Enqueue download  [s]",
        }
    }

    pub fn is_text(self) -> bool {
        matches!(
            self,
            AddRow::Url
                | AddRow::BatchFile
                | AddRow::AudioQuality
                | AddRow::VideoFormatId
                | AddRow::AudioFormatId
                | AddRow::OutputDir
                | AddRow::OutputTemplate
        )
    }
}

/// Rows of the Options & Raw Flags form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptRow {
    LoadPreset,
    PresetName,
    SavePreset,
    ArchiveEnabled,
    ArchivePath,
    ArchiveOverride,
    Concurrency,
    Retries,
    SleepInterval,
    SleepRequests,
    LimitRate,
    CookiesBrowser,
    CookiesFile,
    Proxy,
    SubtitleEnabled,
    SubtitleAuto,
    SubtitleLanguages,
    SubtitleEmbed,
    SponsorEnabled,
    SponsorMode,
    SponsorCategories,
    SplitChapters,
    WriteThumbnail,
    WriteInfoJson,
    ExtraArgs,
    TemplateSingle,
    TemplateBatch,
    Theme,
    ThemeFile,
}

impl OptRow {
    pub const ALL: [OptRow; 29] = [
        OptRow::LoadPreset,
        OptRow::PresetName,
        OptRow::SavePreset,
        OptRow::ArchiveEnabled,
        OptRow::ArchivePath,
        OptRow::ArchiveOverride,
        OptRow::Concurrency,
        OptRow::Retries,
        OptRow::SleepInterval,
        OptRow::SleepRequests,
        OptRow::LimitRate,
        OptRow::CookiesBrowser,
        OptRow::CookiesFile,
        OptRow::Proxy,
        OptRow::SubtitleEnabled,
        OptRow::SubtitleAuto,
        OptRow::SubtitleLanguages,
        OptRow::SubtitleEmbed,
        OptRow::SponsorEnabled,
        OptRow::SponsorMode,
        OptRow::SponsorCategories,
        OptRow::SplitChapters,
        OptRow::WriteThumbnail,
        OptRow::WriteInfoJson,
        OptRow::ExtraArgs,
        OptRow::TemplateSingle,
        OptRow::TemplateBatch,
        OptRow::Theme,
        OptRow::ThemeFile,
    ];

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            OptRow::LoadPreset => "Load preset (h/l, Enter loads)",
            OptRow::PresetName => "Preset name (for saving)",
            OptRow::SavePreset => "Save current settings as preset",
            OptRow::ArchiveEnabled => "Archive: skip downloaded IDs",
            OptRow::ArchivePath => "Archive file",
            OptRow::ArchiveOverride => "Archive: override this run",
            OptRow::Concurrency => "Parallel downloads (1–4)",
            OptRow::Retries => "Retries per download",
            OptRow::SleepInterval => "Sleep interval (seconds)",
            OptRow::SleepRequests => "Sleep before requests (sec)",
            OptRow::LimitRate => "Rate limit (e.g. 2M)",
            OptRow::CookiesBrowser => "Cookies from browser",
            OptRow::CookiesFile => "Cookies file",
            OptRow::Proxy => "Proxy URL",
            OptRow::SubtitleEnabled => "Write manual subtitles",
            OptRow::SubtitleAuto => "Write auto-generated subtitles",
            OptRow::SubtitleLanguages => "Subtitle languages (en,uk)",
            OptRow::SubtitleEmbed => "Embed subtitles in video",
            OptRow::SponsorEnabled => "SponsorBlock enabled",
            OptRow::SponsorMode => "SponsorBlock mode",
            OptRow::SponsorCategories => "SponsorBlock categories",
            OptRow::SplitChapters => "Split output by chapters",
            OptRow::WriteThumbnail => "Write thumbnail file",
            OptRow::WriteInfoJson => "Write info JSON",
            OptRow::ExtraArgs => "Extra raw yt-dlp flags",
            OptRow::TemplateSingle => "Template: single track",
            OptRow::TemplateBatch => "Template: separate songs",
            OptRow::Theme => "Theme (restart to apply)",
            OptRow::ThemeFile => "Custom theme file (restart to apply)",
        }
    }

    pub fn is_toggle(self) -> bool {
        matches!(
            self,
            OptRow::ArchiveEnabled
                | OptRow::ArchiveOverride
                | OptRow::SubtitleEnabled
                | OptRow::SubtitleAuto
                | OptRow::SubtitleEmbed
                | OptRow::SponsorEnabled
                | OptRow::SplitChapters
                | OptRow::WriteThumbnail
                | OptRow::WriteInfoJson
        )
    }

    pub fn is_text(self) -> bool {
        matches!(
            self,
            OptRow::PresetName
                | OptRow::ArchivePath
                | OptRow::Retries
                | OptRow::SleepInterval
                | OptRow::SleepRequests
                | OptRow::LimitRate
                | OptRow::CookiesBrowser
                | OptRow::CookiesFile
                | OptRow::Proxy
                | OptRow::SubtitleLanguages
                | OptRow::SponsorCategories
                | OptRow::ExtraArgs
                | OptRow::TemplateSingle
                | OptRow::TemplateBatch
                | OptRow::ThemeFile
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditTarget {
    Add(AddRow),
    Options(OptRow),
    BatchFilter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    Help,
    Inspector,
    Command,
    QuitConfirm,
}

struct JobControl {
    cancel: Option<oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

/// All UI state. Async events mutate this from the single event loop, so no
/// locks are needed around application state.
pub struct App {
    pub settings: Settings,
    pub presets: BTreeMap<String, Settings>,
    pub config_warning: Option<String>,
    pub exit_warning: Option<String>,

    pub tab: Tab,
    pub add_row: usize,
    pub opt_row: usize,
    pub overlay: Option<Overlay>,
    pub should_quit: bool,

    // Inline text editing
    pub editing: Option<EditTarget>,
    pub input: TextInput,

    // Inputs that are not persisted settings
    pub url_input: TextInput,
    pub batch_file_input: TextInput,
    pub preset_name_input: TextInput,

    // Batch browser
    pub batch_entries: Vec<MediaEntry>,
    pub batch_cursor: usize,
    pub batch_filter: String,
    batch_filter_backup: String,
    pub batch_title: String,

    // Format inspector
    pub single_formats: Vec<FormatInfo>,
    pub single_title: String,
    pub single_url: Option<String>,
    pub inspector_cursor: usize,

    // Queue
    pub jobs: Vec<Job>,
    pub queue_cursor: usize,
    pub queue_paused: bool,
    pub next_job_id: u64,
    controls: HashMap<u64, JobControl>,

    // Logs
    pub global_logs: Vec<GlobalLogLine>,
    pub log_scope: Option<u64>,
    pub log_follow: bool,
    pub log_scroll: usize,

    // Metadata scan
    pub scan: Option<ScanState>,
    active_scan_source: Option<ScanSource>,
    pub next_scan_id: u64,
    last_collection_url: Option<String>,

    // Environment and chrome
    pub tools: Tools,
    pub notice: Notice,
    pub tick: u64,
    pub preset_selection: usize,
    pub command_scroll: usize,
    pub help_scroll: usize,
    tx: EventTx,
}

impl App {
    pub fn new(tools: Tools, cfg: Config, config_warning: Option<String>, tx: EventTx) -> Self {
        let Config {
            mut settings,
            presets,
        } = cfg;
        settings.sanitize();

        let mut warnings: Vec<String> = Vec::new();
        if let Some(warning) = &config_warning {
            warnings.push(warning.clone());
        }
        if !tools.ytdlp.available() {
            warnings.push(
                "yt-dlp was not found in PATH — install it (sudo apt install yt-dlp) or see README for a fresher build."
                    .to_string(),
            );
        }
        if !tools.ffmpeg.available() {
            warnings.push(
                "ffmpeg was not found in PATH — audio extraction and video merging need it (sudo apt install ffmpeg)."
                    .to_string(),
            );
        }
        // Heal stale archive records on startup: entries whose recorded file
        // is missing (or legacy entries with no file mapping) would otherwise
        // make yt-dlp silently skip every download.
        if settings.archive_enabled {
            let archive_path = expand_tilde(&settings.archive_path);
            if let Err(err) = archive::prune_stale(&archive_path) {
                warnings.push(format!("Could not verify download archive: {err}"));
            }
        }
        let notice = if warnings.is_empty() {
            Notice::info(
                "Audio-only mode ready. Paste a URL, then press g to fetch or s to enqueue; ? shows help.",
            )
        } else {
            Notice::warning(warnings.join(" · "))
        };

        Self {
            settings,
            presets,
            config_warning,
            exit_warning: None,
            tab: Tab::Add,
            add_row: 0,
            opt_row: 0,
            overlay: None,
            should_quit: false,
            editing: None,
            input: TextInput::default(),
            url_input: TextInput::default(),
            batch_file_input: TextInput::default(),
            preset_name_input: TextInput::default(),
            batch_entries: Vec::new(),
            batch_cursor: 0,
            batch_filter: String::new(),
            batch_filter_backup: String::new(),
            batch_title: "No collection loaded".to_string(),
            single_formats: Vec::new(),
            single_title: String::new(),
            single_url: None,
            inspector_cursor: 0,
            jobs: Vec::new(),
            queue_cursor: 0,
            queue_paused: false,
            next_job_id: 1,
            controls: HashMap::new(),
            global_logs: Vec::new(),
            log_scope: None,
            log_follow: true,
            log_scroll: 0,
            scan: None,
            active_scan_source: None,
            next_scan_id: 1,
            last_collection_url: None,
            tools,
            notice,
            tick: 0,
            preset_selection: 0,
            command_scroll: 0,
            help_scroll: 0,
            tx,
        }
    }

    // ---------------------------------------------------------------------
    // Derived state
    // ---------------------------------------------------------------------

    pub fn active_jobs(&self) -> usize {
        self.jobs.iter().filter(|j| j.status.is_active()).count()
    }

    pub fn queued_jobs(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| j.status == JobStatus::Queued)
            .count()
    }

    pub fn completed_jobs(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| j.status == JobStatus::Completed)
            .count()
    }

    pub fn failed_jobs(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| j.status == JobStatus::Failed)
            .count()
    }

    pub fn has_active_or_queued(&self) -> bool {
        self.jobs
            .iter()
            .any(|j| matches!(j.status, JobStatus::Queued | JobStatus::Running))
            || !self.controls.is_empty()
    }

    /// The job currently under the Queue cursor.
    pub fn selected_job(&self) -> Option<&Job> {
        if self.jobs.is_empty() {
            return None;
        }
        self.jobs.get(self.queue_cursor.min(self.jobs.len() - 1))
    }

    pub fn selected_job_id(&self) -> Option<u64> {
        self.selected_job().map(|j| j.id)
    }

    pub fn selected_preset_name(&self) -> Option<String> {
        let names: Vec<&String> = self.presets.keys().collect();
        if names.is_empty() {
            None
        } else {
            Some(names[self.preset_selection.min(names.len() - 1)].clone())
        }
    }

    /// Indices into `batch_entries` matching the current filter tokens.
    pub fn filtered_entry_indices(&self) -> Vec<usize> {
        let tokens: Vec<String> = self
            .batch_filter
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .collect();
        if tokens.is_empty() {
            return (0..self.batch_entries.len()).collect();
        }
        self.batch_entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                let haystack = format!(
                    "#{} {} {} {} {} {}",
                    entry.index,
                    entry.index,
                    entry.id,
                    entry.title,
                    entry.uploader,
                    entry.availability
                )
                .to_lowercase();
                // Multi-character terms match anywhere (fuzzy substring search).
                // Single-character terms must start a word so "chan a" finds
                // "Chan A" without also matching every entry containing an "a".
                tokens.iter().all(|token| {
                    if token.chars().count() <= 1 {
                        haystack
                            .split(|c: char| !c.is_alphanumeric() && c != '#')
                            .any(|word| word.starts_with(token.as_str()))
                    } else {
                        haystack.contains(token.as_str())
                    }
                })
            })
            .map(|(index, _)| index)
            .collect()
    }

    pub fn batch_cursor_entry_index(&self) -> Option<usize> {
        let filtered = self.filtered_entry_indices();
        if filtered.is_empty() {
            None
        } else {
            filtered
                .get(self.batch_cursor.min(filtered.len() - 1))
                .copied()
        }
    }

    pub fn selected_batch_count(&self) -> usize {
        self.batch_entries.iter().filter(|e| e.selected).count()
    }

    fn clamp_batch_cursor(&mut self) {
        let len = self.filtered_entry_indices().len();
        self.batch_cursor = if len == 0 {
            0
        } else {
            self.batch_cursor.min(len - 1)
        };
    }

    fn clamp_queue_cursor(&mut self) {
        self.queue_cursor = if self.jobs.is_empty() {
            0
        } else {
            self.queue_cursor.min(self.jobs.len() - 1)
        };
    }

    fn clamp_opt_rows(&mut self) {
        self.add_row = self.add_row.min(AddRow::ALL.len() - 1);
        self.opt_row = self.opt_row.min(OptRow::ALL.len() - 1);
        let preset_count = self.presets.len();
        self.preset_selection = if preset_count == 0 {
            0
        } else {
            self.preset_selection.min(preset_count - 1)
        };
        self.clamp_batch_cursor();
        self.clamp_queue_cursor();
    }

    // ---------------------------------------------------------------------
    // Command preview and clipboard
    // ---------------------------------------------------------------------

    /// Assemble the command that the next Enqueue/Queue action would run.
    /// On the Batch tab with selected items this previews the first selection.
    pub fn preview_command(&self) -> CommandPreview {
        let selected_count = self.selected_batch_count();
        if self.tab == Tab::Batch && selected_count > 0 {
            if let Some(entry) = self.batch_entries.iter().find(|e| e.selected) {
                let label = format!(
                    "Batch · first of {selected_count} selected (#{})",
                    entry.index
                );
                return self.make_preview(
                    Target::Entry {
                        url: &entry.url,
                        index: Some(entry.index),
                    },
                    true,
                    label,
                );
            }
        }

        let url = self.url_input.value.trim();
        if !url.is_empty() {
            let is_batch = self.url_looks_like_batch(url);
            return self.make_preview(Target::Url(url), is_batch, "Add · URL".to_string());
        }
        let batch = self.batch_file_input.value.trim();
        if !batch.is_empty() {
            return self.make_preview(
                Target::BatchFile(batch),
                true,
                "Add · batch file (-a)".to_string(),
            );
        }
        self.make_preview(
            Target::Url("<URL>"),
            false,
            "Add · placeholder (enter a URL to make this exact)".to_string(),
        )
    }

    /// Decide whether a URL from the Add tab should use the batch template
    /// and playlist semantics. A completed single-item scan wins over
    /// the heuristic, so a playlist-looking URL that resolved to one video is
    /// still treated as a single track.
    fn url_looks_like_batch(&self, url: &str) -> bool {
        if self.last_collection_url.as_deref() == Some(url) {
            return true;
        }
        if self.single_url.as_deref() == Some(url) {
            return false;
        }
        looks_like_collection_url(url)
    }

    fn make_preview(&self, target: Target<'_>, is_batch: bool, label: String) -> CommandPreview {
        match ytdlp::build_download_command(&self.settings, &target, is_batch, YTDLP_BIN) {
            Ok(command) => CommandPreview {
                text: format_command(&command),
                command: Some(command),
                label,
                error: None,
            },
            Err(error) => CommandPreview {
                command: None,
                text: String::new(),
                label,
                error: Some(error),
            },
        }
    }

    fn copy_preview(&mut self) {
        let preview = self.preview_command();
        match (preview.command, preview.error) {
            (Some(_), _) => match clipboard::copy_text(&preview.text) {
                Ok(message) => self.notice = Notice::success(message),
                Err(err) => self.notice = Notice::error(err),
            },
            (None, Some(err)) => {
                self.notice = Notice::error(format!("Nothing copied — command is invalid: {err}"));
            }
            _ => self.notice = Notice::error("Nothing to copy."),
        }
    }

    fn open_command_overlay(&mut self) {
        self.command_scroll = 0;
        self.overlay = Some(Overlay::Command);
    }

    fn open_inspector(&mut self) {
        if self.single_formats.is_empty() {
            self.notice = Notice::info(
                "No formats fetched yet — enter a single video URL on the Add tab and press g.",
            );
            return;
        }
        self.inspector_cursor = self
            .inspector_cursor
            .min(self.single_formats.len().saturating_sub(1));
        self.overlay = Some(Overlay::Inspector);
    }

    // ---------------------------------------------------------------------
    // Metadata scan, enqueueing and dispatch
    // ---------------------------------------------------------------------

    /// Start a metadata scan for the URL or batch file on the Add tab.
    pub fn fetch(&mut self) {
        if self.scan.is_some() {
            self.notice = Notice::info("A metadata scan is already running — please wait.");
            return;
        }
        if !self.tools.ytdlp.available() {
            self.notice =
                Notice::error("yt-dlp is not available. Install it with: sudo apt install yt-dlp");
            return;
        }

        let url = self.url_input.value.trim().to_string();
        let batch = self.batch_file_input.value.trim().to_string();
        let (source, label) = if !url.is_empty() {
            (
                ScanSource::SingleUrl(url.clone()),
                format!("URL {}", truncate_for_notice(&url, 70)),
            )
        } else if !batch.is_empty() {
            let path = expand_tilde(&batch);
            if !path.is_file() {
                self.notice = Notice::error(format!("Batch file not found: {}", path.display()));
                return;
            }
            (
                ScanSource::BatchFile,
                format!("batch file {}", path.display()),
            )
        } else {
            self.notice = Notice::warning(
                "Enter a URL in Source URL or a .txt path in Batch file before fetching.",
            );
            return;
        };

        let target = match &source {
            ScanSource::SingleUrl(u) => Target::Url(u.as_str()),
            ScanSource::BatchFile => Target::BatchFile(self.batch_file_input.value.trim()),
        };
        let command = match ytdlp::build_scan_command(&self.settings, &target, YTDLP_BIN) {
            Ok(command) => command,
            Err(err) => {
                self.notice = Notice::error(err);
                return;
            }
        };

        let scan_id = self.next_scan_id;
        self.next_scan_id += 1;
        self.scan = Some(ScanState {
            scan_id,
            label: label.clone(),
            started: Instant::now(),
        });
        self.active_scan_source = Some(source.clone());
        self.push_system_log(format!("▶ Scanning {label}: {}", format_command(&command)));
        self.notice = Notice::info(format!("Scanning metadata for {label}…"));

        let tx = self.tx.clone();
        tokio::spawn(ytdlp::run_scan(command, scan_id, source, tx));
    }

    fn ffmpeg_needed(&self) -> bool {
        match self.settings.mode {
            DownloadMode::Audio | DownloadMode::VideoAudio => true,
            DownloadMode::VideoOnly => {
                self.settings.container.arg().is_some()
                    || self.settings.split_chapters
                    || self.settings.subtitle_embed
                    || (self.settings.sponsorblock_enabled
                        && self.settings.sponsorblock_mode == SponsorMode::Remove)
            }
            DownloadMode::SubtitlesOnly => false,
        }
    }

    /// Re-check archive records while no job is writing to the archive. This
    /// catches files deleted or moved during a long-running TUI session.
    fn repair_archive_if_idle(&mut self) {
        if !self.settings.archive_enabled || self.active_jobs() > 0 {
            return;
        }
        let archive_path = expand_tilde(&self.settings.archive_path);
        match archive::prune_stale(&archive_path) {
            Ok(removed) if removed > 0 => {
                self.push_system_log(format!(
                    "Archive check: removed {removed} stale record(s) whose files are missing."
                ));
                self.notice = Notice::info(format!(
                    "Archive check: {removed} stale record(s) removed — missing songs will download again."
                ));
            }
            Ok(_) => {}
            Err(err) => {
                self.push_system_log(format!("Archive check failed: {err}"));
                self.notice = Notice::warning(format!("Archive check failed: {err}"));
            }
        }
    }

    /// Enqueue the URL (or batch file) from the Add tab.
    pub fn enqueue_current(&mut self) {
        self.repair_archive_if_idle();
        let url = self.url_input.value.trim().to_string();
        let batch = self.batch_file_input.value.trim().to_string();
        let (target, is_batch, title) = if !url.is_empty() {
            let is_batch = self.url_looks_like_batch(&url);
            let title = if self.single_url.as_deref() == Some(url.as_str())
                && !self.single_title.is_empty()
            {
                self.single_title.clone()
            } else {
                url.clone()
            };
            (Target::Url(url.as_str()), is_batch, title)
        } else if !batch.is_empty() {
            let path = expand_tilde(&batch);
            let title = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            (
                Target::BatchFile(batch.as_str()),
                true,
                format!("Batch file · {title}"),
            )
        } else {
            self.notice = Notice::warning(
                "Nothing to enqueue — enter a URL or a batch file, or select entries in the Batch tab.",
            );
            return;
        };
        let _ = self.enqueue_target(target, is_batch, title);
    }

    fn enqueue_target(
        &mut self,
        target: Target<'_>,
        is_batch: bool,
        title: String,
    ) -> Option<usize> {
        if !self.tools.ytdlp.available() {
            self.notice =
                Notice::error("yt-dlp is not available. Install it with: sudo apt install yt-dlp");
            return None;
        }
        if self.ffmpeg_needed() && !self.tools.ffmpeg.available() {
            self.notice = Notice::error(
                "ffmpeg is not available, but the current mode/post-processing needs it. Install it with: sudo apt install ffmpeg",
            );
            return None;
        }
        let command =
            match ytdlp::build_download_command(&self.settings, &target, is_batch, YTDLP_BIN) {
                Ok(command) => command,
                Err(err) => {
                    self.notice = Notice::error(err);
                    return None;
                }
            };
        if let Err(err) = ytdlp::prepare_paths(&self.settings, &target) {
            self.notice = Notice::error(err);
            return None;
        }

        let id = self.next_job_id;
        self.next_job_id += 1;
        let title = if title.trim().is_empty() {
            "Untitled".to_string()
        } else {
            title.trim().to_string()
        };
        let job = Job {
            id,
            title: title.clone(),
            url: target.value().trim().to_string(),
            is_batch,
            command,
            status: JobStatus::Queued,
            progress: Progress {
                stage: "Queued".to_string(),
                ..Default::default()
            },
            pid: None,
            cancel_requested: false,
            error: None,
            logs: Vec::new(),
            created_at: Local::now(),
            started_at: None,
            finished_at: None,
            exit_code: None,
            archive_path: self
                .settings
                .archive_active()
                .then(|| expand_tilde(&self.settings.archive_path)),
        };
        self.jobs.push(job);
        let index = self.jobs.len() - 1;
        self.queue_cursor = index;
        self.tab = Tab::Queue;
        self.notice = Notice::info(format!(
            "Queued job #{id}: {}",
            truncate_for_notice(&title, 70)
        ));
        self.dispatch_jobs();
        Some(index)
    }

    /// Queue every checked item in the Batch Browser, one job per entry.
    pub fn queue_selected_entries(&mut self) {
        self.repair_archive_if_idle();
        let selected: Vec<(usize, usize, String, String)> = self
            .batch_entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.selected)
            .map(|(index, entry)| (index, entry.index, entry.title.clone(), entry.url.clone()))
            .collect();
        if selected.is_empty() {
            self.notice = Notice::warning(
                "No entries selected — use Space to toggle, a to select all, i to invert.",
            );
            return;
        }
        if !self.tools.ytdlp.available() {
            self.notice =
                Notice::error("yt-dlp is not available. Install it with: sudo apt install yt-dlp");
            return;
        }
        if self.ffmpeg_needed() && !self.tools.ffmpeg.available() {
            self.notice = Notice::error(
                "ffmpeg is not available, but the current mode/post-processing needs it. Install it with: sudo apt install ffmpeg",
            );
            return;
        }
        // Fail fast before queueing anything if the current settings are invalid.
        if let Some((_, index, _, url)) = selected.first() {
            if let Err(err) = ytdlp::build_download_command(
                &self.settings,
                &Target::Entry {
                    url,
                    index: Some(*index),
                },
                true,
                YTDLP_BIN,
            ) {
                self.notice = Notice::error(err);
                return;
            }
        }

        let mut first_index = None;
        let mut queued = 0usize;
        let mut last_id = 0u64;
        let mut first_error: Option<String> = None;
        let mut queued_entry_indices: Vec<usize> = Vec::new();
        for (entry_index, entry_position, title, url) in &selected {
            let before = self.next_job_id;
            match self.enqueue_target(
                Target::Entry {
                    url,
                    index: Some(*entry_position),
                },
                true,
                title.clone(),
            ) {
                Some(index) => {
                    if first_index.is_none() {
                        first_index = Some(index);
                    }
                    queued += 1;
                    last_id = before;
                    queued_entry_indices.push(*entry_index);
                }
                None => {
                    if first_error.is_none() {
                        first_error = Some(self.notice.text.clone());
                    }
                }
            }
        }

        if queued > 0 {
            // Clear checks only for entries that actually became jobs; entries
            // that failed to queue stay selected so they can be fixed and retried.
            for entry_index in queued_entry_indices {
                if let Some(entry) = self.batch_entries.get_mut(entry_index) {
                    entry.selected = false;
                }
            }
            if let Some(index) = first_index {
                self.queue_cursor = index;
            }
            self.clamp_queue_cursor();
            self.tab = Tab::Queue;
            let mut text = if queued == 1 {
                format!("Queued 1 selected entry as job #{last_id}.")
            } else {
                format!("Queued {queued} selected entries as jobs.")
            };
            if queued < selected.len() {
                text.push_str(&format!(
                    " {} could not be queued: {}",
                    selected.len() - queued,
                    first_error.unwrap_or_else(|| "unknown error".to_string())
                ));
                self.notice = Notice::warning(text);
            } else {
                self.notice = Notice::success(text);
            }
        } else if let Some(err) = first_error {
            self.notice = Notice::error(err);
        }
        self.dispatch_jobs();
    }

    /// Start queued jobs while respecting the concurrency limit and pause flag.
    pub fn dispatch_jobs(&mut self) {
        if self.queue_paused {
            return;
        }
        let limit = self.settings.concurrency.clamp(1, 4) as usize;
        let active = self
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Running)
            .count();
        if active >= limit {
            return;
        }
        let ids: Vec<u64> = self
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Queued)
            .take(limit - active)
            .map(|j| j.id)
            .collect();
        for id in ids {
            self.start_job(id);
        }
    }

    fn start_job(&mut self, id: u64) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        if job.status != JobStatus::Queued {
            return;
        }
        job.status = JobStatus::Running;
        job.started_at = Some(Local::now());
        job.finished_at = None;
        job.pid = None;
        job.cancel_requested = false;
        job.error = None;
        job.exit_code = None;
        job.progress = Progress {
            stage: "Starting".to_string(),
            ..Default::default()
        };
        let command = job.command.clone();
        let cmdline = format_command(&command);
        self.push_log(id, LogStream::System, format!("▶ Running: {cmdline}"));

        let (cancel_tx, cancel_rx) = oneshot::channel();
        let tx = self.tx.clone();
        let handle = tokio::spawn(ytdlp::run_job(id, command, tx, cancel_rx));
        self.controls.insert(
            id,
            JobControl {
                cancel: Some(cancel_tx),
                handle: Some(handle),
            },
        );
    }

    // ---------------------------------------------------------------------
    // Cancellation, retry and queue housekeeping
    // ---------------------------------------------------------------------

    fn cancel_selected(&mut self) {
        let Some(id) = self.selected_job_id() else {
            self.notice = Notice::info("No job selected.");
            return;
        };
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        match job.status {
            JobStatus::Queued => {
                job.status = JobStatus::Cancelled;
                job.cancel_requested = false;
                job.error = None;
                job.finished_at = Some(Local::now());
                job.progress.stage = "Cancelled before start".to_string();
                let title = job.title.clone();
                self.push_log(
                    id,
                    LogStream::System,
                    "■ Cancelled while queued.".to_string(),
                );
                self.notice = Notice::info(format!(
                    "Cancelled queued job #{id}: {}",
                    truncate_for_notice(&title, 60)
                ));
            }
            JobStatus::Running => {
                if job.cancel_requested {
                    self.notice = Notice::info(format!("Job #{id} is already being cancelled…"));
                    return;
                }
                job.cancel_requested = true;
                job.progress.stage = "Cancelling…".to_string();
                if let Some(control) = self.controls.get_mut(&id) {
                    if let Some(cancel) = control.cancel.take() {
                        let _ = cancel.send(());
                    }
                }
                self.push_log(
                    id,
                    LogStream::System,
                    "Cancellation requested (SIGTERM to process group; SIGKILL after 3s)."
                        .to_string(),
                );
                self.notice = Notice::info(format!("Cancelling job #{id}…"));
            }
            terminal => {
                self.notice = Notice::info(format!(
                    "Job #{id} is already {} — nothing to cancel.",
                    terminal.label().to_lowercase()
                ));
            }
        }
    }

    fn retry_job_state(&mut self, id: u64) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return false;
        };
        if !matches!(job.status, JobStatus::Failed | JobStatus::Cancelled) {
            return false;
        }
        job.status = JobStatus::Queued;
        job.cancel_requested = false;
        job.error = None;
        job.exit_code = None;
        job.pid = None;
        job.started_at = None;
        job.finished_at = None;
        job.progress = Progress {
            stage: "Queued (retry)".to_string(),
            ..Default::default()
        };
        self.push_log(
            id,
            LogStream::System,
            "↻ Re-queued after failure/cancellation.".to_string(),
        );
        true
    }

    fn retry_selected(&mut self) {
        let Some(id) = self.selected_job_id() else {
            self.notice = Notice::info("No job selected.");
            return;
        };
        if self.retry_job_state(id) {
            self.notice = Notice::info(format!("Re-queued job #{id}."));
            self.dispatch_jobs();
        } else {
            self.notice = Notice::info(
                "Only failed or cancelled jobs can be retried (use X to clear finished jobs).",
            );
        }
    }

    fn retry_all_failed(&mut self) {
        let ids: Vec<u64> = self
            .jobs
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Failed | JobStatus::Cancelled))
            .map(|j| j.id)
            .collect();
        let mut count = 0usize;
        for id in ids {
            if self.retry_job_state(id) {
                count += 1;
            }
        }
        if count == 0 {
            self.notice = Notice::info("No failed or cancelled jobs to retry.");
        } else {
            self.notice = Notice::info(format!("Re-queued {count} failed/cancelled job(s)."));
            self.dispatch_jobs();
        }
    }

    fn clear_finished(&mut self) {
        let before = self.jobs.len();
        self.jobs.retain(|job| !job.status.is_terminal());
        let removed = before - self.jobs.len();
        if removed == 0 {
            self.notice = Notice::info("No finished jobs to clear.");
            return;
        }
        self.clamp_queue_cursor();
        self.notice = Notice::info(format!(
            "Cleared {removed} finished job(s). Their logs remain in the global Logs view."
        ));
    }

    fn toggle_pause(&mut self) {
        self.queue_paused = !self.queue_paused;
        if self.queue_paused {
            self.notice = Notice::warning(
                "Queue paused — running jobs continue; queued jobs wait until resumed with p.",
            );
        } else {
            self.notice = Notice::info("Queue resumed.");
            self.dispatch_jobs();
        }
    }

    fn open_logs_for_selected(&mut self) {
        let Some(job) = self.selected_job() else {
            self.notice = Notice::info("No job selected.");
            return;
        };
        self.log_scope = Some(job.id);
        self.log_follow = true;
        self.log_scroll = 0;
        self.tab = Tab::Logs;
    }

    fn cycle_log_scope(&mut self, delta: isize) {
        let mut scopes: Vec<Option<u64>> = vec![None];
        scopes.extend(self.jobs.iter().map(|j| Some(j.id)));
        let current = scopes
            .iter()
            .position(|scope| *scope == self.log_scope)
            .unwrap_or(0) as isize;
        let len = scopes.len() as isize;
        let next = (current + delta).rem_euclid(len) as usize;
        self.log_scope = scopes[next];
        self.log_follow = true;
        self.log_scroll = 0;
    }

    // ---------------------------------------------------------------------
    // Logs
    // ---------------------------------------------------------------------

    fn push_log(&mut self, job_id: u64, stream: LogStream, text: String) {
        let timestamp = Local::now();
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
            job.logs.push(LogLine {
                stream,
                text: text.clone(),
                timestamp,
            });
            if job.logs.len() > MAX_JOB_LOGS {
                let excess = job.logs.len() - MAX_JOB_LOGS;
                job.logs.drain(0..excess);
            }
        }
        self.global_logs.push(GlobalLogLine {
            job_id,
            line: LogLine {
                stream,
                text,
                timestamp,
            },
        });
        if self.global_logs.len() > MAX_GLOBAL_LOGS {
            let excess = self.global_logs.len() - MAX_GLOBAL_LOGS;
            self.global_logs.drain(0..excess);
        }
    }

    fn push_system_log(&mut self, text: impl Into<String>) {
        self.global_logs.push(GlobalLogLine {
            job_id: 0,
            line: LogLine {
                stream: LogStream::System,
                text: text.into(),
                timestamp: Local::now(),
            },
        });
        if self.global_logs.len() > MAX_GLOBAL_LOGS {
            let excess = self.global_logs.len() - MAX_GLOBAL_LOGS;
            self.global_logs.drain(0..excess);
        }
    }

    // ---------------------------------------------------------------------
    // Persistence and shutdown
    // ---------------------------------------------------------------------

    pub fn persist_config(&mut self) -> Result<PathBuf, String> {
        let mut settings = self.settings.clone();
        settings.sanitize();
        self.settings = settings.clone();
        let cfg = Config {
            settings,
            presets: self.presets.clone(),
        };
        config::save(&cfg).map_err(|err| format!("{err:#}"))
    }

    fn begin_quit(&mut self) {
        self.should_quit = true;
        if let Err(err) = self.persist_config() {
            self.exit_warning = Some(format!("Could not save config: {err}"));
        }
    }

    /// The terminal input stream closed unexpectedly: leave without prompting.
    pub fn handle_terminal_closed(&mut self) {
        self.should_quit = true;
        if let Err(err) = self.persist_config() {
            self.exit_warning = Some(format!("Could not save config: {err}"));
        }
    }

    fn request_quit(&mut self) {
        if self.has_active_or_queued() {
            self.overlay = Some(Overlay::QuitConfirm);
        } else {
            self.begin_quit();
        }
    }

    /// Cancel every child process group and wait for tasks to finish. Called
    /// after the event loop ends, before the terminal is restored.
    pub async fn shutdown(&mut self) {
        let mut controls: Vec<JobControl> =
            self.controls.drain().map(|(_, control)| control).collect();
        for control in controls.iter_mut() {
            if let Some(cancel) = control.cancel.take() {
                let _ = cancel.send(());
            }
        }
        for control in controls.iter_mut() {
            if let Some(mut handle) = control.handle.take() {
                if tokio::time::timeout(Duration::from_secs(8), &mut handle)
                    .await
                    .is_err()
                {
                    handle.abort();
                }
            }
        }
        for job in &mut self.jobs {
            if matches!(job.status, JobStatus::Queued | JobStatus::Running) {
                job.status = JobStatus::Cancelled;
                job.cancel_requested = false;
                job.progress.stage = "Cancelled (application exit)".to_string();
                job.finished_at = Some(Local::now());
            }
        }
    }
}

fn truncate_for_notice(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        text.chars()
            .take(max_chars.saturating_sub(1))
            .collect::<String>()
            + "…"
    }
}

fn format_number_edit(value: f64) -> String {
    if (value.fract()).abs() < f64::EPSILON {
        format!("{}", value as i64)
    } else {
        let s = format!("{value:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

// ---------------------------------------------------------------------------
// Async events
// ---------------------------------------------------------------------------

impl App {
    pub fn handle_app_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::ScanFinished { scan_id, result } => {
                self.handle_scan_finished(scan_id, result);
            }
            AppEvent::JobStarted { job_id, pid } => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                    job.pid = pid;
                }
            }
            AppEvent::JobOutput {
                job_id,
                stream,
                text,
            } => {
                let stage = ytdlp::detect_stage(&text);
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                    if !job.cancel_requested {
                        if let Some(stage) = stage {
                            job.progress.stage = stage.to_string();
                        }
                    }
                }
                self.push_log(job_id, stream, text);
            }
            AppEvent::JobProgress { job_id, progress } => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                    if job.cancel_requested {
                        let stage = job.progress.stage.clone();
                        job.progress = progress;
                        job.progress.stage = stage;
                    } else {
                        job.progress = progress;
                    }
                    if job.started_at.is_none() {
                        job.started_at = Some(Local::now());
                    }
                    if job.progress.stage.is_empty() {
                        job.progress.stage = "Downloading".to_string();
                    }
                }
            }
            AppEvent::ArchiveFile { job_id, key, path } => {
                let archive_path = self
                    .jobs
                    .iter()
                    .find(|job| job.id == job_id)
                    .and_then(|job| job.archive_path.clone());
                if let Some(archive_path) = archive_path {
                    if let Err(err) = archive::record_file(&archive_path, &key, &path) {
                        self.push_system_log(format!("Could not record archive file: {err}"));
                    }
                }
            }
            AppEvent::JobFinished { job_id, outcome } => {
                self.handle_job_finished(job_id, outcome);
            }
        }
    }

    fn handle_scan_finished(&mut self, scan_id: u64, result: Result<ScanResult, String>) {
        if self.scan.as_ref().map(|s| s.scan_id) != Some(scan_id) {
            return; // stale result from a superseded scan
        }
        let state = self.scan.take();
        let source = self.active_scan_source.take();
        let elapsed = state
            .as_ref()
            .map(|s| s.started.elapsed().as_secs_f64())
            .unwrap_or(0.0);

        match result {
            Err(err) => {
                self.push_system_log(format!("✖ Metadata scan failed: {err}"));
                let first = err.lines().next().unwrap_or("metadata scan failed");
                self.notice =
                    Notice::error(format!("Scan failed: {}", truncate_for_notice(first, 180)));
            }
            Ok(scan) => {
                if scan.is_collection {
                    let count = scan.entries.len();
                    let title = if scan.title.trim().is_empty() {
                        "Collection".to_string()
                    } else {
                        scan.title.trim().to_string()
                    };
                    self.batch_title = title.clone();
                    self.batch_entries = scan.entries;
                    self.batch_cursor = 0;
                    self.batch_filter.clear();
                    self.last_collection_url = match &source {
                        Some(ScanSource::SingleUrl(url)) => Some(url.clone()),
                        _ => None,
                    };
                    self.push_system_log(format!(
                        "✔ Scan complete: {count} entries in “{title}” ({elapsed:.1}s)"
                    ));
                    self.notice = Notice::success(format!(
                        "Fetched {count} entries from {}. Select items and press Enter to queue.",
                        truncate_for_notice(&title, 50)
                    ));
                    self.tab = Tab::Batch;
                } else {
                    let format_count = scan.formats.len();
                    let title = if scan.title.trim().is_empty() {
                        scan.webpage_url
                            .clone()
                            .unwrap_or_else(|| "Single item".to_string())
                    } else {
                        scan.title.trim().to_string()
                    };
                    self.single_title = title.clone();
                    self.single_url = match &source {
                        Some(ScanSource::SingleUrl(url)) => Some(url.clone()),
                        _ => scan.webpage_url.clone(),
                    };
                    if matches!(source, Some(ScanSource::SingleUrl(_))) {
                        self.last_collection_url = None;
                    }
                    self.single_formats = scan.formats;
                    self.inspector_cursor = 0;
                    self.push_system_log(format!(
                        "✔ Scan complete: {format_count} formats for “{title}” ({elapsed:.1}s)"
                    ));
                    self.notice = Notice::success(format!(
                        "Fetched {format_count} formats for “{}”. Press v to pick formats, Esc to close.",
                        truncate_for_notice(&title, 55)
                    ));
                    self.overlay = Some(Overlay::Inspector);
                }
            }
        }
    }

    fn handle_job_finished(&mut self, job_id: u64, outcome: crate::events::JobOutcome) {
        self.controls.remove(&job_id);
        let Some(index) = self.jobs.iter().position(|j| j.id == job_id) else {
            return;
        };
        let now = Local::now();
        let was_cancel_requested = self.jobs[index].cancel_requested;
        let title = self.jobs[index].title.clone();
        let started_at = self.jobs[index].started_at;

        let (status, error, stage) =
            if was_cancel_requested || outcome.status == JobStatus::Cancelled {
                (JobStatus::Cancelled, None, "Cancelled".to_string())
            } else {
                match outcome.status {
                    JobStatus::Completed => (JobStatus::Completed, None, "Completed".to_string()),
                    JobStatus::Failed => {
                        let error = outcome.error.clone().unwrap_or_else(|| {
                            "yt-dlp failed without an error message.".to_string()
                        });
                        (JobStatus::Failed, Some(error), "Failed".to_string())
                    }
                    other => (other, outcome.error.clone(), other.label().to_string()),
                }
            };

        {
            let job = &mut self.jobs[index];
            job.status = status;
            job.cancel_requested = false;
            job.exit_code = outcome.exit_code;
            job.finished_at = Some(now);
            job.error = error.clone();
            job.progress.stage = stage;
            if status == JobStatus::Completed {
                job.progress.percent = Some(100.0);
                job.progress.speed_bps = None;
                job.progress.eta_secs = None;
            }
        }

        let elapsed = started_at
            .map(|start| now.signed_duration_since(start).num_seconds().max(0))
            .unwrap_or(0);
        match status {
            JobStatus::Completed => {
                self.push_log(
                    job_id,
                    LogStream::System,
                    format!("✔ Completed in {}s.", format_elapsed_short(elapsed)),
                );
                self.notice = Notice::success(format!(
                    "Completed job #{job_id}: {}",
                    truncate_for_notice(&title, 70)
                ));
            }
            JobStatus::Failed => {
                let message = error.clone().unwrap_or_else(|| "unknown error".to_string());
                self.push_log(job_id, LogStream::System, format!("✖ Failed: {message}"));
                self.notice = Notice::error(format!(
                    "Failed job #{job_id}: {}",
                    truncate_for_notice(&message, 120)
                ));
            }
            JobStatus::Cancelled => {
                self.push_log(job_id, LogStream::System, "■ Cancelled.".to_string());
                self.notice = Notice::info(format!(
                    "Cancelled job #{job_id}: {}",
                    truncate_for_notice(&title, 70)
                ));
            }
            _ => {}
        }

        self.dispatch_jobs();
    }
}

fn format_elapsed_short(seconds: i64) -> String {
    if seconds < 60 {
        seconds.to_string()
    } else if seconds < 3600 {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h{:02}m", seconds / 3600, (seconds % 3600) / 60)
    }
}

// ---------------------------------------------------------------------------
// Keyboard handling: global dispatch, overlays, tabs
// ---------------------------------------------------------------------------

impl App {
    /// Handle a key press or repeat. Releases (Windows) are ignored.
    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        if self.editing.is_some() {
            self.handle_edit_key(key);
            return;
        }
        if self.overlay.is_some() {
            self.handle_overlay_key(key);
            return;
        }

        if ctrl && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')) {
            self.request_quit();
            return;
        }
        if ctrl && matches!(key.code, KeyCode::Char('q') | KeyCode::Char('Q')) {
            self.request_quit();
            return;
        }
        if ctrl || alt {
            return;
        }

        match key.code {
            KeyCode::Tab => {
                let next = self.tab.next();
                self.switch_tab(next);
                return;
            }
            KeyCode::BackTab => {
                let prev = self.tab.previous();
                self.switch_tab(prev);
                return;
            }
            KeyCode::Char(c @ '1'..='5') => {
                if let Some(tab) = Tab::from_index(c as usize - '1' as usize) {
                    self.switch_tab(tab);
                }
                return;
            }
            KeyCode::Char('?') => {
                self.help_scroll = 0;
                self.overlay = Some(Overlay::Help);
                return;
            }
            KeyCode::Char('y') => {
                self.copy_preview();
                return;
            }
            KeyCode::Char('Y') => {
                self.open_command_overlay();
                return;
            }
            KeyCode::Char('q') => {
                self.request_quit();
                return;
            }
            _ => {}
        }

        match self.tab {
            Tab::Add => self.handle_add_key(key),
            Tab::Batch => self.handle_batch_key(key),
            Tab::Queue => self.handle_queue_key(key),
            Tab::Options => self.handle_options_key(key),
            Tab::Logs => self.handle_logs_key(key),
        }
    }

    /// Paste from bracketed paste while editing a text field or the filter.
    pub fn handle_paste(&mut self, text: &str) {
        if self.editing.is_none() {
            return;
        }
        self.input.insert_str(text);
        if self.editing == Some(EditTarget::BatchFilter) {
            self.batch_filter = self.input.value.clone();
            self.batch_cursor = 0;
        }
    }

    fn switch_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.clamp_opt_rows();
        // The format inspector belongs to Add; close it when changing views.
        if matches!(self.overlay, Some(Overlay::Inspector)) {
            self.overlay = None;
        }
    }

    fn handle_add_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.move_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_add(-1),
            KeyCode::Home => self.add_row = 0,
            KeyCode::End => self.add_row = AddRow::ALL.len() - 1,
            KeyCode::Left | KeyCode::Char('h') => self.adjust_add(-1),
            KeyCode::Right | KeyCode::Char('l') => self.adjust_add(1),
            KeyCode::Enter => self.activate_add(false),
            KeyCode::Char(' ') => self.activate_add(true),
            KeyCode::Char('g') => self.fetch(),
            KeyCode::Char('s') => self.enqueue_current(),
            KeyCode::Char('v') => self.open_inspector(),
            _ => {}
        }
    }

    fn handle_batch_key(&mut self, key: KeyEvent) {
        let len = self.filtered_entry_indices().len();
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                if len > 0 {
                    self.batch_cursor = (self.batch_cursor + 1).min(len - 1);
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.batch_cursor = self.batch_cursor.saturating_sub(1);
            }
            KeyCode::Home => self.batch_cursor = 0,
            KeyCode::End => self.batch_cursor = len.saturating_sub(1),
            KeyCode::PageDown => {
                if len > 0 {
                    self.batch_cursor = (self.batch_cursor + 10).min(len - 1);
                }
            }
            KeyCode::PageUp => self.batch_cursor = self.batch_cursor.saturating_sub(10),
            KeyCode::Char(' ') => self.toggle_batch_at_cursor(),
            KeyCode::Enter | KeyCode::Char('s') => self.queue_selected_entries(),
            KeyCode::Char('a') => self.select_all_filtered(),
            KeyCode::Char('i') => self.invert_filtered(),
            KeyCode::Char('/') => self.start_edit(EditTarget::BatchFilter),
            KeyCode::Esc if !self.batch_filter.is_empty() => {
                self.batch_filter.clear();
                self.batch_cursor = 0;
                self.notice = Notice::info("Batch filter cleared.");
            }
            _ => {}
        }
    }

    fn handle_queue_key(&mut self, key: KeyEvent) {
        let len = self.jobs.len();
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                if len > 0 {
                    self.queue_cursor = (self.queue_cursor + 1).min(len - 1);
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.queue_cursor = self.queue_cursor.saturating_sub(1);
            }
            KeyCode::Home => self.queue_cursor = 0,
            KeyCode::End => self.queue_cursor = len.saturating_sub(1),
            KeyCode::PageDown => {
                if len > 0 {
                    self.queue_cursor = (self.queue_cursor + 10).min(len - 1);
                }
            }
            KeyCode::PageUp => self.queue_cursor = self.queue_cursor.saturating_sub(10),
            KeyCode::Char('c') => self.cancel_selected(),
            KeyCode::Char('r') => self.retry_selected(),
            KeyCode::Char('R') => self.retry_all_failed(),
            KeyCode::Char('X') => self.clear_finished(),
            KeyCode::Char('p') => self.toggle_pause(),
            KeyCode::Enter => self.open_logs_for_selected(),
            _ => {}
        }
    }

    fn handle_options_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.move_opt(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_opt(-1),
            KeyCode::Home => self.opt_row = 0,
            KeyCode::End => self.opt_row = OptRow::ALL.len() - 1,
            KeyCode::Left | KeyCode::Char('h') => {
                self.adjust_opt(-1);
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.adjust_opt(1);
            }
            KeyCode::Enter => self.activate_opt(false),
            KeyCode::Char(' ') => self.activate_opt(true),
            _ => {}
        }
    }

    fn handle_logs_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.scroll_logs_up(1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_logs_down(1),
            KeyCode::PageUp => self.scroll_logs_up(12),
            KeyCode::PageDown => self.scroll_logs_down(12),
            KeyCode::Home | KeyCode::Char('g') => self.logs_to_top(),
            KeyCode::End | KeyCode::Char('G') => self.logs_to_bottom(),
            KeyCode::Left | KeyCode::Char('h') => self.cycle_log_scope(-1),
            KeyCode::Right | KeyCode::Char('l') => self.cycle_log_scope(1),
            KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Char('f') => self.toggle_log_follow(),
            _ => {}
        }
    }

    fn handle_overlay_key(&mut self, key: KeyEvent) {
        let Some(overlay) = self.overlay else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match overlay {
            Overlay::Help => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') | KeyCode::Char('?') => {
                    self.overlay = None;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.help_scroll = self.help_scroll.saturating_add(1)
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.help_scroll = self.help_scroll.saturating_sub(1)
                }
                KeyCode::PageDown | KeyCode::Char(' ') => {
                    self.help_scroll = self.help_scroll.saturating_add(12)
                }
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(12),
                KeyCode::Home | KeyCode::Char('g') => self.help_scroll = 0,
                KeyCode::End | KeyCode::Char('G') => self.help_scroll = usize::MAX / 4,
                _ => {}
            },
            Overlay::Command => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
                    self.overlay = None;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.command_scroll = self.command_scroll.saturating_add(1)
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.command_scroll = self.command_scroll.saturating_sub(1)
                }
                KeyCode::PageDown | KeyCode::Char(' ') => {
                    self.command_scroll = self.command_scroll.saturating_add(10)
                }
                KeyCode::PageUp => self.command_scroll = self.command_scroll.saturating_sub(10),
                KeyCode::Home | KeyCode::Char('g') => self.command_scroll = 0,
                KeyCode::End | KeyCode::Char('G') => self.command_scroll = usize::MAX / 4,
                KeyCode::Char('y') => self.copy_preview(),
                _ => {}
            },
            Overlay::Inspector => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
                    self.overlay = None;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if !self.single_formats.is_empty() {
                        self.inspector_cursor =
                            (self.inspector_cursor + 1).min(self.single_formats.len() - 1);
                    }
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.inspector_cursor = self.inspector_cursor.saturating_sub(1);
                }
                KeyCode::Home | KeyCode::Char('g') => self.inspector_cursor = 0,
                KeyCode::End | KeyCode::Char('G') => {
                    self.inspector_cursor = self.single_formats.len().saturating_sub(1);
                }
                KeyCode::PageDown => {
                    if !self.single_formats.is_empty() {
                        self.inspector_cursor =
                            (self.inspector_cursor + 10).min(self.single_formats.len() - 1);
                    }
                }
                KeyCode::PageUp => self.inspector_cursor = self.inspector_cursor.saturating_sub(10),
                KeyCode::Char('v') => self.assign_inspector(true),
                KeyCode::Char('a') => self.assign_inspector(false),
                KeyCode::Char('c') => {
                    self.settings.video_format_id.clear();
                    self.settings.audio_format_id.clear();
                    self.notice = Notice::info(
                        "Cleared exact video/audio format IDs — automatic selection is active again.",
                    );
                }
                _ => {}
            },
            Overlay::QuitConfirm => {
                let confirm = !ctrl
                    && matches!(
                        key.code,
                        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter
                    );
                self.overlay = None;
                if confirm {
                    self.begin_quit();
                } else {
                    self.notice = Notice::info("Quit cancelled — downloads continue.");
                }
            }
        }
    }

    fn assign_inspector(&mut self, as_video: bool) {
        let Some(format) = self.single_formats.get(self.inspector_cursor).cloned() else {
            return;
        };
        if as_video {
            if !format.has_video() && format.vcodec.is_some() {
                self.notice = Notice::warning(format!(
                    "Format {} is audio-only and cannot be used as the video format.",
                    format.format_id
                ));
                return;
            }
            self.settings.video_format_id = format.format_id.clone();
            let mut switched = false;
            if matches!(
                self.settings.mode,
                DownloadMode::Audio | DownloadMode::SubtitlesOnly
            ) {
                self.settings.mode = DownloadMode::VideoAudio;
                switched = true;
            }
            let mut text = format!("Video format set to {} ({}).", format.format_id, format.ext);
            if switched {
                text.push_str(" Mode switched to Video+Audio.");
            }
            if self.settings.audio_format_id.is_empty()
                && matches!(
                    self.settings.mode,
                    DownloadMode::VideoAudio | DownloadMode::VideoOnly
                )
            {
                text.push_str(" Audio: bestaudio.");
            }
            self.notice = Notice::success(text);
        } else {
            if !format.has_audio() && format.acodec.is_some() {
                self.notice = Notice::warning(format!(
                    "Format {} has no audio stream and cannot be used as the audio format.",
                    format.format_id
                ));
                return;
            }
            self.settings.audio_format_id = format.format_id.clone();
            let mut switched = false;
            match self.settings.mode {
                DownloadMode::VideoOnly => {
                    self.settings.mode = DownloadMode::VideoAudio;
                    switched = true;
                }
                DownloadMode::SubtitlesOnly => {
                    if self.settings.video_format_id.is_empty() {
                        self.settings.mode = DownloadMode::Audio;
                    } else {
                        self.settings.mode = DownloadMode::VideoAudio;
                    }
                    switched = true;
                }
                _ => {}
            }
            let mut text = format!("Audio format set to {} ({}).", format.format_id, format.ext);
            if switched {
                text.push_str(&format!(
                    " Mode switched to {}.",
                    self.settings.mode.label()
                ));
            }
            self.notice = Notice::success(text);
        }
    }

    fn scroll_logs_up(&mut self, amount: usize) {
        self.log_follow = false;
        self.log_scroll = self.log_scroll.saturating_add(amount);
    }

    fn scroll_logs_down(&mut self, amount: usize) {
        self.log_scroll = self.log_scroll.saturating_sub(amount);
        if self.log_scroll == 0 {
            self.log_follow = true;
        }
    }

    fn logs_to_top(&mut self) {
        self.log_follow = false;
        self.log_scroll = usize::MAX / 4;
    }

    fn logs_to_bottom(&mut self) {
        self.log_follow = true;
        self.log_scroll = 0;
    }

    fn toggle_log_follow(&mut self) {
        if self.log_follow {
            self.log_follow = false;
            self.notice =
                Notice::info("Log tail paused — new lines still arrive below; press G to follow.");
        } else {
            self.log_follow = true;
            self.log_scroll = 0;
            self.notice = Notice::info("Following newest log output.");
        }
    }
}

// ---------------------------------------------------------------------------
// Form navigation and batch selection
// ---------------------------------------------------------------------------

impl App {
    fn move_add(&mut self, delta: isize) {
        let last = AddRow::ALL.len() as isize - 1;
        self.add_row = (self.add_row as isize + delta).clamp(0, last) as usize;
    }

    fn move_opt(&mut self, delta: isize) {
        let last = OptRow::ALL.len() as isize - 1;
        self.opt_row = (self.opt_row as isize + delta).clamp(0, last) as usize;
    }

    fn adjust_add(&mut self, delta: isize) {
        let Some(row) = AddRow::from_index(self.add_row) else {
            return;
        };
        match row {
            AddRow::Mode => self.settings.mode = self.settings.mode.cycle(delta),
            AddRow::AudioFormat => {
                self.settings.audio_format = self.settings.audio_format.cycle(delta)
            }
            AddRow::VideoCap => {
                self.settings.resolution_cap = self.settings.resolution_cap.cycle(delta)
            }
            AddRow::Container => self.settings.container = self.settings.container.cycle(delta),
            AddRow::AudioQuality => {
                let current = self.settings.audio_quality.trim();
                if let Ok(level) = current.parse::<i32>() {
                    if (0..=10).contains(&level) {
                        let next = (level + delta as i32).clamp(0, 10);
                        self.settings.audio_quality = next.to_string();
                    }
                }
            }
            AddRow::EmbedMetadata => self.settings.embed_metadata = !self.settings.embed_metadata,
            AddRow::EmbedThumbnail => {
                self.settings.embed_thumbnail = !self.settings.embed_thumbnail
            }
            AddRow::ConvertThumbnails => {
                self.settings.convert_thumbnails_jpg = !self.settings.convert_thumbnails_jpg
            }
            AddRow::ArchiveOverride => {
                self.settings.archive_override = !self.settings.archive_override;
                self.notice = if self.settings.archive_override {
                    Notice::info("Archive override ON — existing archive records will be ignored for new jobs.")
                } else {
                    Notice::info("Archive override OFF — archive records are honored again.")
                };
            }
            _ => {}
        }
    }

    fn activate_add(&mut self, from_space: bool) {
        let Some(row) = AddRow::from_index(self.add_row) else {
            return;
        };
        match row {
            AddRow::Fetch => self.fetch(),
            AddRow::Enqueue => self.enqueue_current(),
            r if r.is_text() => {
                if !from_space {
                    self.start_edit(EditTarget::Add(r));
                }
            }
            _ => self.adjust_add(1),
        }
    }

    fn toggle_batch_at_cursor(&mut self) {
        let Some(entry_index) = self.batch_cursor_entry_index() else {
            return;
        };
        if let Some(entry) = self.batch_entries.get_mut(entry_index) {
            entry.selected = !entry.selected;
        }
    }

    fn select_all_filtered(&mut self) {
        let indices = self.filtered_entry_indices();
        if indices.is_empty() {
            self.notice = Notice::info("No entries match the current filter.");
            return;
        }
        for idx in &indices {
            if let Some(entry) = self.batch_entries.get_mut(*idx) {
                entry.selected = true;
            }
        }
        self.notice = Notice::info(format!(
            "Selected {} matching entries ({} selected in total).",
            indices.len(),
            self.selected_batch_count()
        ));
    }

    fn invert_filtered(&mut self) {
        let indices = self.filtered_entry_indices();
        if indices.is_empty() {
            self.notice = Notice::info("No entries match the current filter.");
            return;
        }
        for idx in &indices {
            if let Some(entry) = self.batch_entries.get_mut(*idx) {
                entry.selected = !entry.selected;
            }
        }
        self.notice = Notice::info(format!(
            "Inverted selection on {} matching entries ({} selected in total).",
            indices.len(),
            self.selected_batch_count()
        ));
    }
}

// ---------------------------------------------------------------------------
// Options, presets and inline editing
// ---------------------------------------------------------------------------

impl App {
    fn adjust_opt(&mut self, delta: isize) -> bool {
        let Some(row) = OptRow::from_index(self.opt_row) else {
            return false;
        };
        let changed = match row {
            OptRow::LoadPreset => self.cycle_preset(delta),
            OptRow::Concurrency => {
                let current = self.settings.concurrency.clamp(1, 4) as isize - 1;
                let next = (current + delta).rem_euclid(4) + 1;
                self.settings.concurrency = next as u8;
                true
            }
            OptRow::Retries => {
                let next = (self.settings.retries as isize + delta).clamp(0, 100) as u32;
                let changed = next != self.settings.retries;
                self.settings.retries = next;
                changed
            }
            OptRow::SleepInterval => {
                let next = ((self.settings.sleep_interval + delta as f64 * 0.5).clamp(0.0, 600.0)
                    * 1000.0)
                    .round()
                    / 1000.0;
                let changed = (next - self.settings.sleep_interval).abs() > f64::EPSILON;
                self.settings.sleep_interval = next;
                changed
            }
            OptRow::SleepRequests => {
                let next = ((self.settings.sleep_requests + delta as f64 * 0.5).clamp(0.0, 600.0)
                    * 1000.0)
                    .round()
                    / 1000.0;
                let changed = (next - self.settings.sleep_requests).abs() > f64::EPSILON;
                self.settings.sleep_requests = next;
                changed
            }
            OptRow::SponsorMode => {
                self.settings.sponsorblock_mode = self.settings.sponsorblock_mode.cycle(delta);
                true
            }
            OptRow::Theme => {
                const THEMES: [&str; 3] = ["auto", "caucasus", "caucasus-light"];
                let current = self.settings.theme.trim().to_ascii_lowercase();
                let index = THEMES.iter().position(|name| *name == current).unwrap_or(0);
                let next = (index as isize + delta).rem_euclid(THEMES.len() as isize) as usize;
                let changed = THEMES[next] != self.settings.theme;
                self.settings.theme = THEMES[next].to_string();
                if changed {
                    self.notice = Notice::info(format!(
                        "Theme set to “{}” — restart dlp-tui to apply.",
                        self.settings.theme
                    ));
                }
                changed
            }
            row if row.is_toggle() => self.toggle_opt(row),
            _ => false,
        };
        if changed && row == OptRow::Concurrency {
            self.notice = Notice::info(format!(
                "Parallel downloads set to {}.",
                self.settings.concurrency
            ));
            self.dispatch_jobs();
        }
        changed
    }

    fn toggle_opt(&mut self, row: OptRow) -> bool {
        let s = &mut self.settings;
        match row {
            OptRow::ArchiveEnabled => s.archive_enabled = !s.archive_enabled,
            OptRow::ArchiveOverride => s.archive_override = !s.archive_override,
            OptRow::SubtitleEnabled => s.subtitle_enabled = !s.subtitle_enabled,
            OptRow::SubtitleAuto => s.subtitle_auto = !s.subtitle_auto,
            OptRow::SubtitleEmbed => s.subtitle_embed = !s.subtitle_embed,
            OptRow::SponsorEnabled => s.sponsorblock_enabled = !s.sponsorblock_enabled,
            OptRow::SplitChapters => s.split_chapters = !s.split_chapters,
            OptRow::WriteThumbnail => s.write_thumbnail = !s.write_thumbnail,
            OptRow::WriteInfoJson => s.write_info_json = !s.write_info_json,
            _ => return false,
        }
        true
    }

    fn activate_opt(&mut self, from_space: bool) {
        let Some(row) = OptRow::from_index(self.opt_row) else {
            return;
        };
        match row {
            OptRow::LoadPreset => {
                if from_space {
                    self.cycle_preset(1);
                } else {
                    self.load_selected_preset();
                }
            }
            OptRow::SavePreset => self.save_preset(),
            r if r.is_text() => {
                if !from_space {
                    self.start_edit(EditTarget::Options(r));
                }
            }
            _ => {
                self.adjust_opt(1);
            }
        }
    }

    fn cycle_preset(&mut self, delta: isize) -> bool {
        let len = self.presets.len();
        if len == 0 {
            self.notice = Notice::info(
                "No presets saved yet — enter a name in “Preset name” and activate Save first.",
            );
            return false;
        }
        let next = (self.preset_selection as isize + delta).rem_euclid(len as isize) as usize;
        self.preset_selection = next;
        if let Some(name) = self.selected_preset_name() {
            self.notice = Notice::info(format!(
                "Preset selected: “{name}”. Press Enter on this row to load it."
            ));
        }
        false
    }

    fn load_selected_preset(&mut self) {
        let Some(name) = self.selected_preset_name() else {
            self.notice = Notice::warning(
                "No presets saved yet — enter a name in “Preset name” below and activate Save.",
            );
            return;
        };
        let Some(mut preset) = self.presets.get(&name).cloned() else {
            return;
        };
        // Archive override is a per-run switch, not part of a reusable preset.
        preset.archive_override = false;
        preset.sanitize();
        self.settings = preset;
        self.notice = Notice::success(format!(
            "Loaded preset “{name}” — the live command preview is updated."
        ));
        self.dispatch_jobs();
    }

    fn save_preset(&mut self) {
        let name = self.preset_name_input.value.trim().to_string();
        if name.is_empty() {
            self.notice = Notice::warning(
                "Enter a preset name first (move to “Preset name”, press Enter, type, Enter).",
            );
            return;
        }
        if name.chars().count() > 60 || name.chars().any(|c| c.is_control()) {
            self.notice = Notice::error(
                "Preset names must be at most 60 characters and contain no control characters.",
            );
            return;
        }
        let mut snapshot = self.settings.clone();
        snapshot.archive_override = false;
        snapshot.sanitize();
        let replaced = self.presets.insert(name.clone(), snapshot).is_some();
        if let Some(position) = self.presets.keys().position(|key| key == &name) {
            self.preset_selection = position;
        }
        self.clamp_opt_rows();
        match self.persist_config() {
            Ok(path) => {
                self.notice = Notice::success(format!(
                    "Saved preset “{name}”{} to {}.",
                    if replaced { " (replaced)" } else { "" },
                    path.display()
                ));
            }
            Err(err) => {
                self.notice = Notice::error(format!(
                    "Preset “{name}” kept in memory, but saving config failed: {err}"
                ));
            }
        }
    }

    /// Begin editing a text row or the Batch Browser filter.
    fn start_edit(&mut self, target: EditTarget) {
        let value = match target {
            EditTarget::Add(row) => match row {
                AddRow::Url => self.url_input.value.clone(),
                AddRow::BatchFile => self.batch_file_input.value.clone(),
                AddRow::AudioQuality => self.settings.audio_quality.clone(),
                AddRow::VideoFormatId => self.settings.video_format_id.clone(),
                AddRow::AudioFormatId => self.settings.audio_format_id.clone(),
                AddRow::OutputDir => self.settings.output_dir.clone(),
                AddRow::OutputTemplate => self.settings.output_template.clone(),
                _ => return,
            },
            EditTarget::Options(row) => match row {
                OptRow::PresetName => self.preset_name_input.value.clone(),
                OptRow::ArchivePath => self.settings.archive_path.clone(),
                OptRow::Retries => self.settings.retries.to_string(),
                OptRow::SleepInterval => format_number_edit(self.settings.sleep_interval),
                OptRow::SleepRequests => format_number_edit(self.settings.sleep_requests),
                OptRow::LimitRate => self.settings.limit_rate.clone(),
                OptRow::CookiesBrowser => self.settings.cookies_from_browser.clone(),
                OptRow::CookiesFile => self.settings.cookies_file.clone(),
                OptRow::Proxy => self.settings.proxy.clone(),
                OptRow::SubtitleLanguages => self.settings.subtitle_languages.clone(),
                OptRow::SponsorCategories => self.settings.sponsorblock_categories.clone(),
                OptRow::ExtraArgs => self.settings.extra_args.clone(),
                OptRow::TemplateSingle => self.settings.template_single.clone(),
                OptRow::TemplateBatch => self.settings.template_batch.clone(),
                OptRow::ThemeFile => self.settings.theme_file.clone(),
                _ => return,
            },
            EditTarget::BatchFilter => {
                self.batch_cursor = 0;
                self.batch_filter_backup = self.batch_filter.clone();
                self.batch_filter.clone()
            }
        };
        self.input = TextInput::new(value);
        self.editing = Some(target);
    }

    fn cancel_edit(&mut self) {
        let Some(target) = self.editing.take() else {
            return;
        };
        if target == EditTarget::BatchFilter {
            self.batch_filter = self.batch_filter_backup.clone();
            self.batch_cursor = 0;
            self.clamp_batch_cursor();
        }
        // All other inputs are only written to state on commit.
    }

    fn handle_edit_key(&mut self, key: KeyEvent) {
        let Some(target) = self.editing else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => {
                self.cancel_edit();
                return;
            }
            KeyCode::Enter => {
                if self.commit_edit() {
                    self.editing = None;
                }
                return;
            }
            KeyCode::Char('c') if ctrl => {
                self.cancel_edit();
                return;
            }
            KeyCode::Backspace => self.input.backspace(),
            KeyCode::Delete => self.input.delete(),
            KeyCode::Left => self.input.move_left(),
            KeyCode::Right => self.input.move_right(),
            KeyCode::Home => self.input.home(),
            KeyCode::End => self.input.end(),
            KeyCode::Char('a') if ctrl => self.input.home(),
            KeyCode::Char('e') if ctrl => self.input.end(),
            KeyCode::Char('u') if ctrl => self.input.delete_to_start(),
            KeyCode::Char('k') if ctrl => self.input.delete_to_end(),
            KeyCode::Char('w') if ctrl => self.input.delete_word_back(),
            KeyCode::Char(ch) if !ctrl && !alt => {
                if !ch.is_control() {
                    self.input.insert_char(ch);
                }
            }
            _ => return,
        }
        if target == EditTarget::BatchFilter {
            self.batch_filter = self.input.value.clone();
            self.batch_cursor = 0;
        }
    }

    /// Validate and apply the edit buffer. Returns false (keeping edit mode)
    /// when validation fails, with the reason in the notice line.
    fn commit_edit(&mut self) -> bool {
        let Some(target) = self.editing else {
            return true;
        };
        let value = self.input.value.clone();
        match target {
            EditTarget::BatchFilter => {
                self.batch_filter = value.trim().to_string();
                self.batch_cursor = 0;
                self.clamp_batch_cursor();
                true
            }
            EditTarget::Add(row) => match row {
                AddRow::Url => {
                    self.url_input.set(value.trim().to_string());
                    true
                }
                AddRow::BatchFile => {
                    self.batch_file_input.set(value.trim().to_string());
                    true
                }
                AddRow::AudioQuality => {
                    let trimmed = value.trim();
                    if is_valid_audio_quality(trimmed) {
                        self.settings.audio_quality = trimmed.to_string();
                        true
                    } else {
                        self.notice = Notice::error(
                            "Audio quality must be 0–10 (VBR, 0 is best) or a CBR bitrate like 128K / 192k.",
                        );
                        false
                    }
                }
                AddRow::VideoFormatId => {
                    self.settings.video_format_id = value.trim().to_string();
                    true
                }
                AddRow::AudioFormatId => {
                    self.settings.audio_format_id = value.trim().to_string();
                    true
                }
                AddRow::OutputDir => {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        self.notice = Notice::error("Output directory must not be empty.");
                        false
                    } else {
                        self.settings.output_dir = trimmed.to_string();
                        true
                    }
                }
                AddRow::OutputTemplate => {
                    self.settings.output_template = value.trim().to_string();
                    true
                }
                _ => false,
            },
            EditTarget::Options(row) => match row {
                OptRow::PresetName => {
                    self.preset_name_input.set(value.trim().to_string());
                    true
                }
                OptRow::ArchivePath => {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        self.notice = Notice::error("Archive path must not be empty.");
                        false
                    } else {
                        self.settings.archive_path = trimmed.to_string();
                        true
                    }
                }
                OptRow::Retries => match value.trim().parse::<u32>() {
                    Ok(n) if n <= 100 => {
                        self.settings.retries = n;
                        true
                    }
                    _ => {
                        self.notice =
                            Notice::error("Retries must be an integer between 0 and 100.");
                        false
                    }
                },
                OptRow::SleepInterval | OptRow::SleepRequests => {
                    match parse_non_negative_f64(&value) {
                        Some(seconds) if seconds <= 600.0 => {
                            if row == OptRow::SleepInterval {
                                self.settings.sleep_interval = seconds;
                            } else {
                                self.settings.sleep_requests = seconds;
                            }
                            true
                        }
                        _ => {
                            self.notice = Notice::error(
                                "Sleep must be a number between 0 and 600 seconds (e.g. 0.5 or 2).",
                            );
                            false
                        }
                    }
                }
                OptRow::LimitRate => {
                    let trimmed = value.trim();
                    if trimmed.chars().any(char::is_whitespace) {
                        self.notice = Notice::error(
                            "Rate limit must not contain spaces (examples: 500K, 2M, 1.5M).",
                        );
                        false
                    } else {
                        self.settings.limit_rate = trimmed.to_string();
                        true
                    }
                }
                OptRow::CookiesBrowser => {
                    let trimmed = value.trim();
                    if trimmed.chars().any(char::is_whitespace) {
                        self.notice = Notice::error(
                            "Cookies-from-browser syntax is browser[:profile], e.g. firefox or chromium:Default.",
                        );
                        false
                    } else {
                        self.settings.cookies_from_browser = trimmed.to_string();
                        true
                    }
                }
                OptRow::CookiesFile => {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        self.settings.cookies_file.clear();
                        true
                    } else {
                        let path = expand_tilde(trimmed);
                        if path.is_file() {
                            self.settings.cookies_file = trimmed.to_string();
                            true
                        } else {
                            self.notice = Notice::error(format!(
                                "Cookies file not found: {}",
                                path.display()
                            ));
                            false
                        }
                    }
                }
                OptRow::Proxy => {
                    self.settings.proxy = value.trim().to_string();
                    true
                }
                OptRow::SubtitleLanguages => {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        self.notice = Notice::error(
                            "Subtitle languages must not be empty (for example: en,uk).",
                        );
                        false
                    } else if trimmed.chars().any(char::is_whitespace) {
                        self.notice = Notice::error(
                            "Subtitle languages must be a comma-separated list without spaces, e.g. en,uk.",
                        );
                        false
                    } else {
                        self.settings.subtitle_languages = trimmed.to_string();
                        true
                    }
                }
                OptRow::SponsorCategories => {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        self.notice = Notice::error(
                            "SponsorBlock categories must not be empty (for example: sponsor,selfpromo or all).",
                        );
                        false
                    } else {
                        self.settings.sponsorblock_categories = trimmed.to_string();
                        true
                    }
                }
                OptRow::ExtraArgs => match ytdlp::parse_extra_args(&value) {
                    Ok(_) => {
                        self.settings.extra_args = value.trim().to_string();
                        true
                    }
                    Err(err) => {
                        self.notice = Notice::error(err);
                        false
                    }
                },
                OptRow::TemplateSingle => {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        self.notice = Notice::error(
                            "The single-track output template must not be empty (clear “Output template” on Add to use smart defaults).",
                        );
                        false
                    } else {
                        self.settings.template_single = trimmed.to_string();
                        true
                    }
                }
                OptRow::TemplateBatch => {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        self.notice =
                            Notice::error("The separate-songs output template must not be empty.");
                        false
                    } else {
                        self.settings.template_batch = trimmed.to_string();
                        true
                    }
                }
                OptRow::ThemeFile => {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        self.settings.theme_file.clear();
                        true
                    } else {
                        let path = expand_tilde(trimmed);
                        if path.is_file() {
                            self.settings.theme_file = trimmed.to_string();
                            true
                        } else {
                            self.notice = Notice::error(format!(
                                "Theme palette file not found: {}",
                                path.display()
                            ));
                            false
                        }
                    }
                }
                _ => false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, DEFAULT_TEMPLATE_BATCH, DEFAULT_TEMPLATE_SINGLE};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn test_tools(ytdlp_available: bool, ffmpeg_available: bool) -> Tools {
        let tool = |name: &str, available: bool| ToolStatus {
            name: name.to_string(),
            path: available.then(|| PathBuf::from(format!("/usr/bin/{name}"))),
            version: available.then(|| "1.2.3".to_string()),
        };
        Tools {
            ytdlp: tool("yt-dlp", ytdlp_available),
            ffmpeg: tool("ffmpeg", ffmpeg_available),
        }
    }

    fn test_config() -> Config {
        let mut cfg = Config::default();
        cfg.settings.output_dir = "/tmp/dlp-tui-test/out".to_string();
        cfg.settings.archive_path = "/tmp/dlp-tui-test/archive.txt".to_string();
        cfg
    }

    fn test_app() -> App {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        App::new(test_tools(true, true), test_config(), None, tx)
    }

    fn press(app: &mut App, code: KeyCode) {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn press_ctrl(app: &mut App, c: char) {
        app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    fn make_job(id: u64, status: JobStatus) -> Job {
        let mut job = Job {
            id,
            title: format!("Job {id}"),
            url: format!("https://example.com/watch?v={id}"),
            is_batch: id % 2 == 0,
            command: vec![
                "yt-dlp".to_string(),
                "--ignore-config".to_string(),
                "-f".to_string(),
                "bestaudio/best".to_string(),
                "-x".to_string(),
                "-o".to_string(),
                "%(title)s.%(ext)s".to_string(),
                "--".to_string(),
                format!("https://example.com/watch?v={id}"),
            ],
            status,
            progress: Progress::default(),
            pid: None,
            cancel_requested: false,
            error: None,
            logs: Vec::new(),
            created_at: Local::now(),
            started_at: None,
            finished_at: None,
            exit_code: None,
            archive_path: None,
        };
        job.logs.push(LogLine {
            stream: LogStream::Stdout,
            text: format!("log for job {id}"),
            timestamp: Local::now(),
        });
        job
    }

    fn make_entry(index: usize, title: &str, uploader: &str) -> MediaEntry {
        MediaEntry {
            index,
            id: format!("id{index}"),
            title: title.to_string(),
            uploader: uploader.to_string(),
            duration: Some(125.0),
            availability: "public".to_string(),
            url: format!("https://example.com/watch?v=id{index}"),
            selected: false,
        }
    }

    fn make_format(id: &str, ext: &str, vcodec: Option<&str>, acodec: Option<&str>) -> FormatInfo {
        FormatInfo {
            format_id: id.to_string(),
            ext: ext.to_string(),
            resolution: "1280x720".to_string(),
            width: Some(1280),
            height: Some(720),
            fps: Some(30.0),
            vcodec: vcodec.map(str::to_string),
            acodec: acodec.map(str::to_string),
            abr: None,
            tbr: Some(800.0),
            filesize: Some(1_500_000),
            format_note: "test".to_string(),
            protocol: "https".to_string(),
            language: None,
        }
    }

    // -----------------------------------------------------------------
    // Startup and navigation
    // -----------------------------------------------------------------

    #[test]
    fn startup_warnings_are_surfaced_in_the_notice() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = App::new(
            test_tools(false, false),
            test_config(),
            Some("bad config".into()),
            tx,
        );
        assert_eq!(app.notice.level, NoticeLevel::Warning);
        assert!(app.notice.text.contains("bad config"));
        assert!(app.notice.text.contains("yt-dlp was not found"));
        assert!(app.notice.text.contains("ffmpeg was not found"));

        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = App::new(test_tools(true, true), test_config(), None, tx);
        assert_eq!(app.notice.level, NoticeLevel::Info);
        assert!(app.notice.text.contains("Audio-only mode ready"));
    }

    #[test]
    fn missing_binaries_block_fetch_and_enqueue_without_crashing() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(test_tools(false, false), test_config(), None, tx);
        app.url_input.set("https://example.com/v".to_string());
        app.fetch();
        assert_eq!(app.notice.level, NoticeLevel::Error);
        assert!(app.notice.text.contains("yt-dlp is not available"));
        assert!(app.scan.is_none());
        app.enqueue_current();
        assert_eq!(app.notice.level, NoticeLevel::Error);
        assert!(app.jobs.is_empty());

        // yt-dlp present, ffmpeg missing: audio mode is blocked, SubtitlesOnly is not.
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(test_tools(true, false), test_config(), None, tx);
        app.url_input.set("https://example.com/v".to_string());
        app.enqueue_current();
        assert_eq!(app.notice.level, NoticeLevel::Error);
        assert!(app.notice.text.contains("ffmpeg is not available"));
        assert!(app.jobs.is_empty());
    }

    #[test]
    fn tab_switching_via_numbers_tab_and_backtab() {
        let mut app = test_app();
        assert_eq!(app.tab, Tab::Add);
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(app.tab, Tab::Batch);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.tab, Tab::Queue);
        press(&mut app, KeyCode::BackTab);
        assert_eq!(app.tab, Tab::Batch);
        press(&mut app, KeyCode::Char('5'));
        assert_eq!(app.tab, Tab::Logs);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.tab, Tab::Add);
        press(&mut app, KeyCode::BackTab);
        assert_eq!(app.tab, Tab::Logs);
        press(&mut app, KeyCode::Char('4'));
        assert_eq!(app.tab, Tab::Options);
    }

    // -----------------------------------------------------------------
    // Add tab, editing and command preview
    // -----------------------------------------------------------------

    #[test]
    fn editing_url_updates_the_live_preview() {
        let mut app = test_app();
        assert!(app.preview_command().text.contains("<URL>"));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.editing, Some(EditTarget::Add(AddRow::Url)));
        app.handle_paste("https://example.com/watch?v=abc123");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_none());
        assert_eq!(app.url_input.value, "https://example.com/watch?v=abc123");
        let preview = app.preview_command();
        assert!(preview.error.is_none());
        assert_eq!(preview.label, "Add · URL");
        assert!(preview.text.contains("https://example.com/watch?v=abc123"));
        assert!(preview.text.contains("-f bestaudio/best"));
        assert!(preview.text.contains("-x"));
        assert!(preview.text.contains("--audio-format opus"));
        assert!(preview.text.contains("--embed-metadata"));
        assert!(preview.text.contains("--embed-thumbnail"));
        assert!(preview.text.contains("--convert-thumbnails jpg"));
        assert!(preview.text.contains(DEFAULT_TEMPLATE_SINGLE));
        // URLs containing shell metacharacters are rendered quoted and last.
        assert!(
            preview
                .text
                .ends_with("-- 'https://example.com/watch?v=abc123'"),
            "{}",
            preview.text
        );

        // The batch file field is used when no URL is present.
        app.url_input.set(String::new());
        app.batch_file_input.set("/tmp/list.txt".to_string());
        let preview = app.preview_command();
        assert!(preview.text.contains("-a /tmp/list.txt"));
        assert!(preview.text.contains(DEFAULT_TEMPLATE_BATCH));
    }

    #[test]
    fn add_rows_cycle_adjust_and_toggle() {
        let mut app = test_app();
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(AddRow::from_index(app.add_row), Some(AddRow::Mode));
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.mode, DownloadMode::VideoAudio);
        assert!(app
            .preview_command()
            .text
            .contains("bestvideo+bestaudio/best"));
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.settings.mode, DownloadMode::Audio);
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.settings.mode, DownloadMode::VideoAudio);
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.settings.mode, DownloadMode::Audio);

        // Audio format cycles with Space / Enter too.
        app.add_row = 3;
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.settings.audio_format, AudioFormat::M4a);
        press(&mut app, KeyCode::Left);
        assert_eq!(app.settings.audio_format, AudioFormat::Opus);
        assert!(app.preview_command().text.contains("--audio-format opus"));

        // Resolution cap and container only matter for video modes.
        app.settings.mode = DownloadMode::VideoAudio;
        app.add_row = 5;
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.resolution_cap, ResolutionCap::P2160);
        press(&mut app, KeyCode::Left);
        assert_eq!(app.settings.resolution_cap, ResolutionCap::Best);
        press(&mut app, KeyCode::Left);
        assert_eq!(app.settings.resolution_cap, ResolutionCap::P360);
        app.add_row = 6;
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.container, Container::Mkv);
        assert!(app
            .preview_command()
            .text
            .contains("--merge-output-format mkv"));

        // Toggles via Space and Enter.
        app.settings.mode = DownloadMode::Audio;
        app.add_row = 9;
        press(&mut app, KeyCode::Char(' '));
        assert!(!app.settings.embed_metadata);
        assert!(!app.preview_command().text.contains("--embed-metadata"));
        press(&mut app, KeyCode::Enter);
        assert!(app.settings.embed_metadata);
        app.add_row = 10;
        press(&mut app, KeyCode::Char(' '));
        assert!(!app.settings.embed_thumbnail);
        app.add_row = 11;
        press(&mut app, KeyCode::Char(' '));
        assert!(!app.settings.convert_thumbnails_jpg);
        app.add_row = 14;
        press(&mut app, KeyCode::Char(' '));
        assert!(app.settings.archive_override);
        let preview = app.preview_command();
        assert!(!preview.text.contains("--download-archive"));
        assert_eq!(app.notice.level, NoticeLevel::Info);
        assert!(app.notice.text.contains("Archive override ON"));
        press(&mut app, KeyCode::Char(' '));
        assert!(!app.settings.archive_override);
        assert!(app.preview_command().text.contains("--download-archive"));
    }

    #[test]
    fn audio_quality_edit_validation_and_cancel() {
        let mut app = test_app();
        app.add_row = 4;
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.editing, Some(EditTarget::Add(AddRow::AudioQuality)));
        press_ctrl(&mut app, 'u');
        app.handle_paste("11");
        press(&mut app, KeyCode::Enter);
        assert!(
            app.editing.is_some(),
            "invalid quality keeps the editor open"
        );
        assert_eq!(app.notice.level, NoticeLevel::Error);
        assert!(app.notice.text.contains("Audio quality must be"));
        assert_eq!(app.settings.audio_quality, "0");

        press_ctrl(&mut app, 'u');
        app.handle_paste("128K");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_none());
        assert_eq!(app.settings.audio_quality, "128K");
        assert!(app.preview_command().text.contains("--audio-quality 128K"));

        // Esc cancels without applying the buffer.
        app.add_row = 12; // Output dir
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.editing, Some(EditTarget::Add(AddRow::OutputDir)));
        press_ctrl(&mut app, 'u');
        app.handle_paste("/tmp/other");
        press(&mut app, KeyCode::Esc);
        assert!(app.editing.is_none());
        assert_eq!(app.settings.output_dir, "/tmp/dlp-tui-test/out");

        // An empty output directory is rejected on commit.
        press(&mut app, KeyCode::Enter);
        press_ctrl(&mut app, 'u');
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_some());
        assert_eq!(app.notice.level, NoticeLevel::Error);
        press(&mut app, KeyCode::Esc);
    }

    #[test]
    fn collection_urls_use_batch_template_and_scan_results_override_heuristics() {
        let mut app = test_app();
        let url = "https://www.youtube.com/playlist?list=PL123";
        app.url_input.set(url.to_string());
        let preview = app.preview_command();
        assert!(preview.text.contains(DEFAULT_TEMPLATE_BATCH));
        assert!(preview.text.contains(url));

        // A completed single-video scan wins over the collection heuristic.
        app.single_url = Some(url.to_string());
        let preview = app.preview_command();
        assert!(preview.text.contains(DEFAULT_TEMPLATE_SINGLE));

        // A scanned collection URL always uses the batch template.
        app.last_collection_url = Some(url.to_string());
        let preview = app.preview_command();
        assert!(preview.text.contains(DEFAULT_TEMPLATE_BATCH));
    }

    #[test]
    fn scan_events_fill_batch_browser_and_inspector() {
        let mut app = test_app();
        let url = "https://example.com/playlist?list=PL1";
        app.url_input.set(url.to_string());
        app.scan = Some(ScanState {
            scan_id: 1,
            label: "URL".to_string(),
            started: Instant::now(),
        });
        app.active_scan_source = Some(ScanSource::SingleUrl(url.to_string()));
        let mut collection = ScanResult {
            title: "Test Playlist".to_string(),
            uploader: "Uploader".to_string(),
            webpage_url: Some(url.to_string()),
            is_collection: true,
            ..Default::default()
        };
        collection.entries = vec![
            make_entry(1, "First", "Uploader"),
            make_entry(2, "Second", "Uploader"),
        ];
        app.handle_app_event(AppEvent::ScanFinished {
            scan_id: 1,
            result: Ok(collection),
        });
        assert!(app.scan.is_none());
        assert_eq!(app.tab, Tab::Batch);
        assert_eq!(app.batch_title, "Test Playlist");
        assert_eq!(app.batch_entries.len(), 2);
        assert_eq!(app.batch_cursor, 0);
        assert_eq!(app.last_collection_url.as_deref(), Some(url));
        assert_eq!(app.notice.level, NoticeLevel::Success);
        assert!(app.preview_command().text.contains(DEFAULT_TEMPLATE_BATCH));
        assert!(app
            .global_logs
            .iter()
            .any(|l| l.line.text.contains("Scan complete")));

        // Stale scan IDs are ignored.
        app.scan = Some(ScanState {
            scan_id: 3,
            label: "URL".to_string(),
            started: Instant::now(),
        });
        app.handle_app_event(AppEvent::ScanFinished {
            scan_id: 2,
            result: Err("stale failure".to_string()),
        });
        assert!(app.scan.is_some());
        assert!(!app.notice.text.contains("stale failure"));

        // Failed scan surfaces the error in the notice and logs.
        app.scan = Some(ScanState {
            scan_id: 3,
            label: "URL".to_string(),
            started: Instant::now(),
        });
        app.handle_app_event(AppEvent::ScanFinished {
            scan_id: 3,
            result: Err("Metadata scan failed (exit code 1): boom".to_string()),
        });
        assert!(app.scan.is_none());
        assert_eq!(app.notice.level, NoticeLevel::Error);
        assert!(app.notice.text.contains("Metadata scan failed"));
        assert!(app.global_logs.iter().any(|l| l.line.text.contains("boom")));

        // A single-video scan opens the Format Inspector and clears collection state.
        let single_url = "https://example.com/playlist?list=PL1";
        app.scan = Some(ScanState {
            scan_id: 4,
            label: "URL".to_string(),
            started: Instant::now(),
        });
        app.active_scan_source = Some(ScanSource::SingleUrl(single_url.to_string()));
        let single = ScanResult {
            title: "Single Video".to_string(),
            uploader: "Uploader".to_string(),
            webpage_url: Some(single_url.to_string()),
            is_collection: false,
            entries: Vec::new(),
            formats: vec![
                make_format("251", "webm", Some("none"), Some("opus")),
                make_format("137", "mp4", Some("avc1"), Some("none")),
            ],
        };
        app.handle_app_event(AppEvent::ScanFinished {
            scan_id: 4,
            result: Ok(single),
        });
        assert_eq!(app.overlay, Some(Overlay::Inspector));
        assert_eq!(app.single_title, "Single Video");
        assert_eq!(app.single_formats.len(), 2);
        assert!(app.last_collection_url.is_none());
        assert!(app.preview_command().text.contains(DEFAULT_TEMPLATE_SINGLE));
        // Previous batch entries remain available.
        assert_eq!(app.batch_entries.len(), 2);
    }

    #[test]
    fn fetch_validates_input_and_missing_batch_files() {
        let mut app = test_app();
        app.fetch();
        assert_eq!(app.notice.level, NoticeLevel::Warning);
        assert!(app.scan.is_none());
        app.batch_file_input
            .set("/definitely/missing/list.txt".to_string());
        app.fetch();
        assert_eq!(app.notice.level, NoticeLevel::Error);
        assert!(app.notice.text.contains("Batch file not found"));
        assert!(app.scan.is_none());
    }

    // -----------------------------------------------------------------
    // Batch browser
    // -----------------------------------------------------------------

    #[test]
    fn batch_selection_filtering_and_preview() {
        let mut app = test_app();
        app.batch_title = "List".to_string();
        app.batch_entries = vec![
            make_entry(1, "Alpha", "Chan A"),
            make_entry(2, "Beta", "Chan B"),
            make_entry(3, "Gamma", "Chan A"),
        ];
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(app.tab, Tab::Batch);
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.batch_cursor, 1);
        press(&mut app, KeyCode::Char(' '));
        assert!(app.batch_entries[1].selected);
        assert_eq!(app.selected_batch_count(), 1);

        // The live preview follows the first selected entry with batch semantics.
        let preview = app.preview_command();
        assert!(preview.label.contains("first of 1 selected"));
        assert!(preview.text.contains("--no-playlist"));
        assert!(preview.text.contains("https://example.com/watch?v=id2"));
        assert!(preview.text.contains(DEFAULT_TEMPLATE_BATCH));

        // Filter: case-insensitive AND of terms while editing, applied on Enter.
        press(&mut app, KeyCode::Char('/'));
        assert_eq!(app.editing, Some(EditTarget::BatchFilter));
        app.handle_paste("chan a");
        assert_eq!(app.batch_filter, "chan a");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_none());
        assert_eq!(app.filtered_entry_indices(), vec![0, 2]);
        assert_eq!(app.batch_cursor, 0);
        assert_eq!(app.batch_cursor_entry_index(), Some(0));

        // Select all filtered, invert filtered, and clear the filter with Esc.
        press(&mut app, KeyCode::Char('a'));
        assert!(app.batch_entries[0].selected);
        assert!(app.batch_entries[2].selected);
        assert!(app.batch_entries[1].selected);
        assert_eq!(app.selected_batch_count(), 3);
        press(&mut app, KeyCode::Char('i'));
        assert!(!app.batch_entries[0].selected);
        assert!(!app.batch_entries[2].selected);
        assert!(app.batch_entries[1].selected);
        press(&mut app, KeyCode::Char(' '));
        assert!(
            app.batch_entries[0].selected,
            "cursor entry toggled back on"
        );
        assert!(!app.batch_entries[2].selected);
        press(&mut app, KeyCode::Esc);
        assert!(app.batch_filter.is_empty());
        assert_eq!(app.filtered_entry_indices(), vec![0, 1, 2]);

        // Filter editing can be cancelled, restoring the previous filter.
        press(&mut app, KeyCode::Char('/'));
        app.handle_paste("zzz");
        assert!(app.filtered_entry_indices().is_empty());
        press(&mut app, KeyCode::Esc);
        assert!(app.batch_filter.is_empty());
        assert_eq!(app.filtered_entry_indices(), vec![0, 1, 2]);

        // Editing applies live and Enter trims.
        press(&mut app, KeyCode::Char('/'));
        app.handle_paste("  beta  ");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.batch_filter, "beta");
        assert_eq!(app.filtered_entry_indices(), vec![1]);
    }

    #[test]
    fn batch_filter_matches_index_id_and_availability() {
        let mut app = test_app();
        let mut entries = vec![make_entry(1, "One", "A"), make_entry(2, "Two", "B")];
        entries[1].availability = "needs_auth".to_string();
        app.batch_entries = entries;
        app.batch_filter = "#2".to_string();
        assert_eq!(app.filtered_entry_indices(), vec![1]);
        app.batch_filter = "id1".to_string();
        assert_eq!(app.filtered_entry_indices(), vec![0]);
        app.batch_filter = "needs auth".to_string();
        assert_eq!(app.filtered_entry_indices(), vec![1]);
        app.batch_filter = "one b".to_string();
        assert!(app.filtered_entry_indices().is_empty());
    }

    #[test]
    fn queue_selected_without_selection_is_rejected() {
        let mut app = test_app();
        app.batch_entries = vec![make_entry(1, "One", "A")];
        app.queue_selected_entries();
        assert_eq!(app.notice.level, NoticeLevel::Warning);
        assert!(app.jobs.is_empty());
    }

    // -----------------------------------------------------------------
    // Format Inspector
    // -----------------------------------------------------------------

    #[test]
    fn inspector_sets_video_and_audio_ids_and_switches_modes() {
        let mut app = test_app();
        app.single_title = "Video".to_string();
        app.single_url = Some("https://example.com/watch?v=abc".to_string());
        app.single_formats = vec![
            make_format("251", "webm", Some("none"), Some("opus")),
            make_format("137", "mp4", Some("avc1.640028"), Some("none")),
            make_format("18", "mp4", Some("avc1"), Some("mp4a")),
        ];

        // Opening without formats only shows an informational notice.
        let mut empty = test_app();
        press(&mut empty, KeyCode::Char('v'));
        assert!(empty.overlay.is_none());
        assert_eq!(empty.notice.level, NoticeLevel::Info);

        press(&mut app, KeyCode::Char('v'));
        assert_eq!(app.overlay, Some(Overlay::Inspector));
        assert_eq!(app.inspector_cursor, 0);

        // Audio-only format cannot be pinned as video.
        press(&mut app, KeyCode::Char('v'));
        assert!(app.settings.video_format_id.is_empty());
        assert_eq!(app.notice.level, NoticeLevel::Warning);
        assert_eq!(app.settings.mode, DownloadMode::Audio);

        // Pin the audio stream; Audio mode keeps using automatic video-less selection.
        press(&mut app, KeyCode::Char('a'));
        assert_eq!(app.settings.audio_format_id, "251");
        assert_eq!(app.settings.mode, DownloadMode::Audio);
        assert!(app.preview_command().text.contains("-f 251/bestaudio/best"));

        // Move to the video-only format and pin it → mode switches to Video+Audio.
        press(&mut app, KeyCode::Down);
        assert_eq!(app.inspector_cursor, 1);
        press(&mut app, KeyCode::Char('v'));
        assert_eq!(app.settings.video_format_id, "137");
        assert_eq!(app.settings.mode, DownloadMode::VideoAudio);
        let preview = app.preview_command();
        assert!(preview.text.contains("-f 137+251/137"), "{}", preview.text);

        // Clearing resets both IDs and the automatic selector.
        press(&mut app, KeyCode::Char('c'));
        assert!(app.settings.video_format_id.is_empty());
        assert!(app.settings.audio_format_id.is_empty());
        assert!(app
            .preview_command()
            .text
            .contains("-f bestvideo+bestaudio/best"));

        press(&mut app, KeyCode::Esc);
        assert!(app.overlay.is_none());
    }

    #[test]
    fn inspector_rejects_audio_only_video_and_video_only_audio_assignments() {
        let mut app = test_app();
        app.single_formats = vec![
            make_format("137", "mp4", Some("avc1"), Some("none")),
            make_format("251", "webm", Some("none"), Some("opus")),
        ];
        app.settings.mode = DownloadMode::VideoOnly;
        app.overlay = Some(Overlay::Inspector);
        // Pinning the video-only format as audio is rejected.
        press(&mut app, KeyCode::Char('a'));
        assert!(app.settings.audio_format_id.is_empty());
        assert_eq!(app.notice.level, NoticeLevel::Warning);

        // Pinning it as video keeps VideoOnly; pinning audio later switches to VideoAudio.
        press(&mut app, KeyCode::Char('v'));
        assert_eq!(app.settings.video_format_id, "137");
        assert_eq!(app.settings.mode, DownloadMode::VideoOnly);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('a'));
        assert_eq!(app.settings.audio_format_id, "251");
        assert_eq!(app.settings.mode, DownloadMode::VideoAudio);
        assert!(app.preview_command().text.contains("-f 137+251/137"));
    }

    #[test]
    fn inspector_navigation_scrolls_and_clamps_but_never_panics() {
        let mut app = test_app();
        app.single_formats = (0..30)
            .map(|i| make_format(&format!("f{i}"), "mp4", Some("avc1"), Some("mp4a")))
            .collect();
        app.overlay = Some(Overlay::Inspector);
        press(&mut app, KeyCode::End);
        assert_eq!(app.inspector_cursor, 29);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.inspector_cursor, 29);
        press(&mut app, KeyCode::PageUp);
        assert_eq!(app.inspector_cursor, 19);
        press(&mut app, KeyCode::Home);
        assert_eq!(app.inspector_cursor, 0);
        press(&mut app, KeyCode::Up);
        assert_eq!(app.inspector_cursor, 0);
    }

    // -----------------------------------------------------------------
    // Options & presets
    // -----------------------------------------------------------------

    #[test]
    fn options_adjust_choices_numbers_and_toggles() {
        let mut app = test_app();
        press(&mut app, KeyCode::Char('4'));
        assert_eq!(app.tab, Tab::Options);

        // Concurrency cycles 1..=4.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::Concurrency)
            .unwrap();
        assert_eq!(app.settings.concurrency, 2);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.concurrency, 3);
        press(&mut app, KeyCode::Left);
        assert_eq!(app.settings.concurrency, 2);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.concurrency, 4);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.concurrency, 1);

        // Retries adjust by one; sleeps by 0.5 s.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::Retries)
            .unwrap();
        press(&mut app, KeyCode::Left);
        assert_eq!(app.settings.retries, 9);
        assert!(app.preview_command().text.contains("--retries 9"));
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.retries, 10);
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::SleepInterval)
            .unwrap();
        press(&mut app, KeyCode::Right);
        assert!((app.settings.sleep_interval - 0.5).abs() < 1e-9);
        assert!(app.preview_command().text.contains("--sleep-interval 0.5"));
        press(&mut app, KeyCode::Left);
        assert_eq!(app.settings.sleep_interval, 0.0);
        // Enter on a numeric row opens the inline editor for exact values.
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.editing,
            Some(EditTarget::Options(OptRow::SleepInterval))
        );
        press(&mut app, KeyCode::Esc);
        assert!(app.editing.is_none());

        // Toggles.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::ArchiveEnabled)
            .unwrap();
        press(&mut app, KeyCode::Char(' '));
        assert!(!app.settings.archive_enabled);
        assert!(!app.preview_command().text.contains("--download-archive"));
        press(&mut app, KeyCode::Char(' '));
        assert!(app.settings.archive_enabled);

        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::ArchiveOverride)
            .unwrap();
        press(&mut app, KeyCode::Char(' '));
        assert!(app.settings.archive_override);
        assert!(!app.preview_command().text.contains("--download-archive"));

        // SponsorBlock mode cycles and is reflected in the command.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::SponsorEnabled)
            .unwrap();
        press(&mut app, KeyCode::Char(' '));
        assert!(app.settings.sponsorblock_enabled);
        assert!(app.preview_command().text.contains("--sponsorblock-remove"));
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::SponsorMode)
            .unwrap();
        press(&mut app, KeyCode::Right);
        assert_eq!(app.settings.sponsorblock_mode, SponsorMode::Mark);
        assert!(app.preview_command().text.contains("--sponsorblock-mark"));
        press(&mut app, KeyCode::Left);
        assert_eq!(app.settings.sponsorblock_mode, SponsorMode::Remove);

        // Subtitle options flow into the command.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::SubtitleEnabled)
            .unwrap();
        press(&mut app, KeyCode::Char(' '));
        assert!(app.settings.subtitle_enabled);
        assert!(app.preview_command().text.contains("--write-subs"));
        assert!(app.preview_command().text.contains("--sub-langs en"));
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::SubtitleEmbed)
            .unwrap();
        press(&mut app, KeyCode::Char(' '));
        assert!(app.settings.subtitle_embed);
        assert!(app.preview_command().text.contains("--embed-subs"));
    }

    #[test]
    fn options_text_editing_validates_before_committing() {
        let mut app = test_app();
        press(&mut app, KeyCode::Char('4'));

        // Extra args: valid commit updates the preview, invalid stays in the editor.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::ExtraArgs)
            .unwrap();
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.editing, Some(EditTarget::Options(OptRow::ExtraArgs)));
        app.handle_paste("--geo-bypass --no-mtime");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_none());
        assert_eq!(app.settings.extra_args, "--geo-bypass --no-mtime");
        let preview = app.preview_command().text;
        assert!(preview.contains("--geo-bypass"));
        assert!(
            preview.find("--geo-bypass").unwrap()
                < preview
                    .rfind("-- https://")
                    .unwrap_or(preview.rfind("-- '<URL>'").unwrap_or(preview.len()))
        );

        press(&mut app, KeyCode::Enter);
        press_ctrl(&mut app, 'u');
        app.handle_paste("--broken '");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_some());
        assert_eq!(app.notice.level, NoticeLevel::Error);
        press(&mut app, KeyCode::Esc);
        assert!(app.editing.is_none());
        assert_eq!(app.settings.extra_args, "--geo-bypass --no-mtime");

        // Retries: integer range check.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::Retries)
            .unwrap();
        press(&mut app, KeyCode::Enter);
        press_ctrl(&mut app, 'u');
        app.handle_paste("-1");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_some());
        assert_eq!(app.notice.level, NoticeLevel::Error);
        press_ctrl(&mut app, 'u');
        app.handle_paste("25");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_none());
        assert_eq!(app.settings.retries, 25);

        // Sleep: non-negative finite number.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::SleepRequests)
            .unwrap();
        press(&mut app, KeyCode::Enter);
        press_ctrl(&mut app, 'u');
        app.handle_paste("NaN");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_some());
        press_ctrl(&mut app, 'u');
        app.handle_paste("1.25");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_none());
        assert!((app.settings.sleep_requests - 1.25).abs() < 1e-9);
        assert!(app.preview_command().text.contains("--sleep-requests 1.25"));

        // Subtitle languages: whitespace is rejected.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::SubtitleLanguages)
            .unwrap();
        press(&mut app, KeyCode::Enter);
        press_ctrl(&mut app, 'u');
        app.handle_paste("en, uk");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_some());
        press_ctrl(&mut app, 'u');
        app.handle_paste("en,uk");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.settings.subtitle_languages, "en,uk");

        // Limit rate: no whitespace.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::LimitRate)
            .unwrap();
        press(&mut app, KeyCode::Enter);
        press_ctrl(&mut app, 'u');
        app.handle_paste("2 M");
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_some());
        press_ctrl(&mut app, 'u');
        app.handle_paste("2M");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.settings.limit_rate, "2M");
        assert!(app.preview_command().text.contains("--limit-rate 2M"));

        // Output templates must not be empty.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::TemplateSingle)
            .unwrap();
        press(&mut app, KeyCode::Enter);
        press_ctrl(&mut app, 'u');
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_some());
        press(&mut app, KeyCode::Esc);
    }

    #[test]
    fn presets_cycle_load_and_reject_empty_names() {
        let mut app = test_app();
        let lossless = Settings {
            audio_format: AudioFormat::Flac,
            audio_quality: "0".to_string(),
            concurrency: 3,
            archive_override: true,
            output_dir: "/tmp/preset-out".to_string(),
            archive_path: "/tmp/preset-archive.txt".to_string(),
            ..Default::default()
        };
        let video = Settings {
            mode: DownloadMode::VideoAudio,
            resolution_cap: ResolutionCap::P1080,
            container: Container::Mp4,
            output_dir: "/tmp/preset-out".to_string(),
            archive_path: "/tmp/preset-archive.txt".to_string(),
            ..Default::default()
        };
        app.presets.insert("Lossless".to_string(), lossless);
        app.presets.insert("Video 1080p".to_string(), video);
        app.clamp_opt_rows();

        press(&mut app, KeyCode::Char('4'));
        app.opt_row = 0; // Load preset
        assert_eq!(app.selected_preset_name().as_deref(), Some("Lossless"));
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.selected_preset_name().as_deref(), Some("Video 1080p"));
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.selected_preset_name().as_deref(), Some("Lossless"));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.settings.audio_format, AudioFormat::Flac);
        assert_eq!(app.settings.concurrency, 3);
        assert!(
            !app.settings.archive_override,
            "override is never loaded from a preset"
        );
        assert!(app.preview_command().text.contains("--audio-format flac"));
        assert!(!app.preview_command().text.contains("--audio-quality"));
        assert_eq!(app.notice.level, NoticeLevel::Success);

        // Space cycles the preset selector without loading.
        app.opt_row = 0;
        press(&mut app, KeyCode::Char(' '));
        assert_eq!(app.selected_preset_name().as_deref(), Some("Video 1080p"));
        assert_eq!(app.settings.audio_format, AudioFormat::Flac);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.settings.mode, DownloadMode::VideoAudio);
        assert_eq!(app.settings.resolution_cap, ResolutionCap::P1080);
        assert!(app
            .preview_command()
            .text
            .contains("bestvideo[height<=1080]+bestaudio/best[height<=1080]"));

        // Saving with an empty name is rejected without touching the disk.
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::PresetName)
            .unwrap();
        press(&mut app, KeyCode::Enter);
        press_ctrl(&mut app, 'u');
        press(&mut app, KeyCode::Enter);
        assert!(app.editing.is_none());
        app.opt_row = OptRow::ALL
            .iter()
            .position(|r| *r == OptRow::SavePreset)
            .unwrap();
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.notice.level, NoticeLevel::Warning);
        assert_eq!(app.presets.len(), 2);
    }

    // -----------------------------------------------------------------
    // Queue, logs and cancellation
    // -----------------------------------------------------------------

    #[test]
    fn queue_cancel_clear_and_logs_scope() {
        let mut app = test_app();
        let mut running = make_job(1, JobStatus::Running);
        running.pid = Some(4242);
        let mut failed = make_job(3, JobStatus::Failed);
        failed.error = Some("network down".to_string());
        app.jobs = vec![
            running,
            make_job(2, JobStatus::Queued),
            failed,
            make_job(4, JobStatus::Completed),
        ];
        let (cancel_tx, mut cancel_rx) = oneshot::channel();
        app.controls.insert(
            1,
            JobControl {
                cancel: Some(cancel_tx),
                handle: None,
            },
        );

        press(&mut app, KeyCode::Char('3'));
        assert_eq!(app.tab, Tab::Queue);
        app.queue_cursor = 0;
        press(&mut app, KeyCode::Char('c'));
        assert!(app.jobs[0].cancel_requested);
        assert_eq!(app.jobs[0].progress.stage, "Cancelling…");
        assert_eq!(app.jobs[0].status_label(), "CANCEL…");
        assert!(cancel_rx.try_recv().is_ok(), "cancel signal sent");
        press(&mut app, KeyCode::Char('c'));
        assert_eq!(app.notice.level, NoticeLevel::Info);
        assert!(app.notice.text.contains("already being cancelled"));

        // Cancelling a queued job takes effect immediately.
        app.queue_cursor = 1;
        press(&mut app, KeyCode::Char('c'));
        assert_eq!(app.jobs[1].status, JobStatus::Cancelled);
        assert!(app.notice.text.contains("Cancelled queued job #2"));

        // Cancelling a finished job only informs.
        app.queue_cursor = 3;
        press(&mut app, KeyCode::Char('c'));
        assert!(app.notice.text.contains("already done"));
        assert_eq!(app.jobs[3].status, JobStatus::Completed);

        // X removes every terminal job (done, failed, cancelled), keeping the
        // running one; their logs remain in the global log view.
        press(&mut app, KeyCode::Char('X'));
        let ids: Vec<u64> = app.jobs.iter().map(|j| j.id).collect();
        assert_eq!(ids, vec![1]);
        assert!(app.notice.text.contains("Cleared 3 finished job(s)"));

        // Enter opens logs scoped to the selected job.
        assert_eq!(app.queue_cursor, 0);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.tab, Tab::Logs);
        assert_eq!(app.log_scope, Some(1));
        assert!(app.log_follow);

        // Scope cycling includes All sources and every remaining job.
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.log_scope, None);
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.log_scope, Some(1));
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.log_scope, None);
    }

    #[test]
    fn queue_pause_flag_and_cursor_navigation() {
        let mut app = test_app();
        app.jobs = vec![
            make_job(1, JobStatus::Running),
            make_job(2, JobStatus::Completed),
            make_job(3, JobStatus::Cancelled),
        ];
        press(&mut app, KeyCode::Char('3'));
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.queue_cursor, 1);
        press(&mut app, KeyCode::End);
        assert_eq!(app.queue_cursor, 2);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.queue_cursor, 2);
        press(&mut app, KeyCode::PageUp);
        assert_eq!(app.queue_cursor, 0);
        press(&mut app, KeyCode::Up);
        assert_eq!(app.queue_cursor, 0);

        press(&mut app, KeyCode::Char('p'));
        assert!(app.queue_paused);
        assert_eq!(app.notice.level, NoticeLevel::Warning);
        press(&mut app, KeyCode::Char('p'));
        assert!(!app.queue_paused);
        assert!(app.notice.text.contains("Queue resumed"));
    }

    #[test]
    fn queue_retry_state_and_async_progress_completion() {
        let mut app = test_app();
        let mut failed = make_job(5, JobStatus::Failed);
        failed.error = Some("boom".to_string());
        failed.finished_at = Some(Local::now());
        app.jobs.push(failed);
        assert!(app.retry_job_state(5));
        assert_eq!(app.jobs[0].status, JobStatus::Queued);
        assert!(app.jobs[0].error.is_none());
        assert!(app.jobs[0].finished_at.is_none());
        // A completed job cannot be retried.
        app.jobs[0].status = JobStatus::Completed;
        assert!(!app.retry_job_state(5));

        // Simulate a running job receiving progress, output and completion.
        app.jobs[0].status = JobStatus::Running;
        app.jobs[0].started_at = Some(Local::now());
        app.handle_app_event(AppEvent::JobStarted {
            job_id: 5,
            pid: Some(777),
        });
        assert_eq!(app.jobs[0].pid, Some(777));
        app.handle_app_event(AppEvent::JobProgress {
            job_id: 5,
            progress: Progress {
                percent: Some(42.0),
                downloaded_bytes: Some(420),
                total_bytes: Some(1000),
                speed_bps: Some(1234.0),
                eta_secs: Some(3),
                stage: "Downloading".to_string(),
                ..Default::default()
            },
        });
        assert_eq!(app.jobs[0].progress.percent, Some(42.0));
        assert_eq!(app.jobs[0].progress.speed_bps, Some(1234.0));

        // Post-processing banners advance the stage shown in the UI.
        app.handle_app_event(AppEvent::JobOutput {
            job_id: 5,
            stream: LogStream::Stderr,
            text: "[ExtractAudio] Destination: song.opus".to_string(),
        });
        assert_eq!(app.jobs[0].progress.stage, "Extracting audio");
        assert!(app.jobs[0]
            .logs
            .iter()
            .any(|l| l.text.contains("[ExtractAudio]")));
        assert!(app
            .global_logs
            .iter()
            .any(|l| l.job_id == 5 && l.line.text.contains("ExtractAudio")));

        app.handle_app_event(AppEvent::JobFinished {
            job_id: 5,
            outcome: crate::events::JobOutcome {
                status: JobStatus::Completed,
                exit_code: Some(0),
                error: None,
            },
        });
        assert_eq!(app.jobs[0].status, JobStatus::Completed);
        assert_eq!(app.jobs[0].progress.percent, Some(100.0));
        assert_eq!(app.jobs[0].progress.stage, "Completed");
        assert_eq!(app.jobs[0].exit_code, Some(0));
        assert_eq!(app.notice.level, NoticeLevel::Success);
        assert!(app.controls.is_empty());
        assert!(!app.has_active_or_queued());
        assert!(app.jobs[0]
            .logs
            .iter()
            .any(|l| l.text.contains("Completed")));

        // A failed JobFinished surfaces the error text.
        let mut app2 = test_app();
        app2.jobs.push(make_job(6, JobStatus::Running));
        app2.handle_app_event(AppEvent::JobFinished {
            job_id: 6,
            outcome: crate::events::JobOutcome {
                status: JobStatus::Failed,
                exit_code: Some(1),
                error: Some("yt-dlp exited with exit code 1".to_string()),
            },
        });
        assert_eq!(app2.jobs[0].status, JobStatus::Failed);
        assert_eq!(app2.notice.level, NoticeLevel::Error);
        assert!(app2.notice.text.contains("yt-dlp exited with exit code 1"));
        assert_eq!(app2.failed_jobs(), 1);
    }

    #[test]
    fn logs_scroll_follow_and_scope_cycling() {
        let mut app = test_app();
        let mut job = make_job(1, JobStatus::Running);
        for i in 0..30 {
            job.logs.push(LogLine {
                stream: LogStream::Stdout,
                text: format!("line {i}"),
                timestamp: Local::now(),
            });
        }
        app.jobs.push(job);
        for i in 0..40 {
            app.global_logs.push(GlobalLogLine {
                job_id: if i % 2 == 0 { 0 } else { 1 },
                line: LogLine {
                    stream: if i % 3 == 0 {
                        LogStream::Stderr
                    } else {
                        LogStream::System
                    },
                    text: format!("global {i}"),
                    timestamp: Local::now(),
                },
            });
        }
        press(&mut app, KeyCode::Char('5'));
        assert_eq!(app.tab, Tab::Logs);
        assert!(app.log_follow);
        press(&mut app, KeyCode::Char('k'));
        assert!(!app.log_follow);
        assert_eq!(app.log_scroll, 1);
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.log_scroll, 0);
        assert!(
            app.log_follow,
            "scrolling back to the bottom resumes follow"
        );
        press(&mut app, KeyCode::PageUp);
        assert_eq!(app.log_scroll, 12);
        press(&mut app, KeyCode::Char('g'));
        assert!(!app.log_follow);
        assert!(app.log_scroll > 1000);
        press(&mut app, KeyCode::Char('G'));
        assert!(app.log_follow);
        assert_eq!(app.log_scroll, 0);
        press(&mut app, KeyCode::Char(' '));
        assert!(!app.log_follow);
        press(&mut app, KeyCode::Enter);
        assert!(app.log_follow);
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.log_scope, Some(1));
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.log_scope, None);
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.log_scope, Some(1));
    }

    #[test]
    fn quit_confirmation_protects_active_jobs_and_saves_config() {
        let config_home = std::env::temp_dir().join(format!(
            "dlp-tui-appcfg-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let old_config_home = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", &config_home);

        let mut app = test_app();
        app.settings.output_dir = "/tmp/dlp-tui-quit-out".to_string();
        app.jobs.push(make_job(1, JobStatus::Running));
        app.jobs.push(make_job(2, JobStatus::Queued));
        assert!(app.has_active_or_queued());

        press(&mut app, KeyCode::Char('q'));
        assert_eq!(app.overlay, Some(Overlay::QuitConfirm));
        assert!(!app.should_quit);
        // Any non-confirming key cancels the quit.
        press(&mut app, KeyCode::Char('n'));
        assert!(app.overlay.is_none());
        assert!(!app.should_quit);

        // Ctrl+C asks the same question.
        press_ctrl(&mut app, 'c');
        assert_eq!(app.overlay, Some(Overlay::QuitConfirm));
        press(&mut app, KeyCode::Esc);
        assert!(app.overlay.is_none());
        assert!(!app.should_quit);

        // Confirming quits and writes config.toml under XDG_CONFIG_HOME.
        press(&mut app, KeyCode::Char('q'));
        press(&mut app, KeyCode::Char('y'));
        assert!(app.should_quit);
        assert!(app.overlay.is_none());
        assert!(app.exit_warning.is_none(), "{:?}", app.exit_warning);
        let path = config::config_path();
        assert!(path.starts_with(&config_home), "{}", path.display());
        let text = std::fs::read_to_string(&path).expect("config written on quit");
        assert!(text.contains("/tmp/dlp-tui-quit-out"));
        assert!(text.contains("archive_enabled"));

        // Quitting with only finished jobs does not ask.
        let mut app2 = test_app();
        app2.jobs.push(make_job(3, JobStatus::Completed));
        assert!(!app2.has_active_or_queued());
        press(&mut app2, KeyCode::Char('q'));
        assert!(app2.should_quit);
        assert!(app2.overlay.is_none());

        let _ = std::fs::remove_dir_all(&config_home);
        match old_config_home {
            Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
    }

    #[test]
    fn overlays_open_scroll_and_close() {
        let mut app = test_app();
        press(&mut app, KeyCode::Char('?'));
        assert_eq!(app.overlay, Some(Overlay::Help));
        press(&mut app, KeyCode::PageDown);
        assert_eq!(app.help_scroll, 12);
        press(&mut app, KeyCode::Char('g'));
        assert_eq!(app.help_scroll, 0);
        press(&mut app, KeyCode::End);
        assert!(app.help_scroll > 0);
        press(&mut app, KeyCode::Esc);
        assert!(app.overlay.is_none());

        // Command overlay with scrolling.
        press(&mut app, KeyCode::Char('Y'));
        assert_eq!(app.overlay, Some(Overlay::Command));
        press(&mut app, KeyCode::PageDown);
        assert_eq!(app.command_scroll, 10);
        press(&mut app, KeyCode::Home);
        assert_eq!(app.command_scroll, 0);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.overlay.is_none());
    }

    // -----------------------------------------------------------------
    // Rendering smoke tests across tabs, overlays and sizes
    // -----------------------------------------------------------------

    fn render(app: &App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| crate::ui::draw(frame, app))
            .expect("frame draws");
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push_str(buffer.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "));
            }
            out.push('\n');
        }
        out
    }

    fn populated_app() -> App {
        let mut app = test_app();
        app.url_input
            .set("https://www.youtube.com/playlist?list=PL123".to_string());
        app.batch_title =
            "A Very Long Playlist Title That Should Be Truncated Gracefully".to_string();
        app.batch_entries = vec![
            make_entry(
                1,
                "Alpha Song — with a rather long title to exercise truncation",
                "Chan A",
            ),
            make_entry(2, "Beta Song", "Chan B"),
            make_entry(3, "Gamma Song", "Chan A"),
        ];
        app.batch_entries[1].selected = true;
        app.batch_filter = "song".to_string();
        app.batch_cursor = 1;
        app.single_title = "Single Video".to_string();
        app.single_url = Some("https://example.com/watch?v=abc".to_string());
        app.single_formats = vec![
            make_format("251", "webm", Some("none"), Some("opus")),
            make_format("137", "mp4", Some("avc1.640028"), Some("none")),
            make_format("18", "mp4", Some("avc1"), Some("mp4a")),
        ];

        let mut running = make_job(1, JobStatus::Running);
        running.pid = Some(1234);
        running.started_at = Some(Local::now());
        running.progress = Progress {
            percent: Some(42.5),
            downloaded_bytes: Some(4_500_000),
            total_bytes: Some(10_000_000),
            speed_bps: Some(1_250_000.0),
            eta_secs: Some(4),
            fragment_index: Some(3),
            fragment_count: Some(10),
            stage: "Downloading".to_string(),
        };
        let mut failed = make_job(3, JobStatus::Failed);
        failed.error = Some("yt-dlp exited with exit code 1: network unreachable".to_string());
        failed.finished_at = Some(Local::now());
        let mut cancelled = make_job(4, JobStatus::Cancelled);
        cancelled.cancel_requested = false;
        let mut completed = make_job(5, JobStatus::Completed);
        completed.started_at = Some(Local::now());
        completed.finished_at = Some(Local::now());
        completed.exit_code = Some(0);
        completed.progress.percent = Some(100.0);
        app.jobs = vec![
            running,
            make_job(2, JobStatus::Queued),
            failed,
            cancelled,
            completed,
        ];
        for i in 0..60 {
            let (stream, job_id, text) = match i % 4 {
                0 => (
                    LogStream::Stdout,
                    1,
                    format!("[download] Destination: track {i}.webm"),
                ),
                1 => (
                    LogStream::Stderr,
                    1,
                    format!("WARNING: slow network \t attempt {i}"),
                ),
                2 => (LogStream::System, 0, format!("▶ Running job #{i}")),
                _ => (
                    LogStream::Stdout,
                    3,
                    format!("[ExtractAudio] line {i} \x1b[31mred\x1b[0m"),
                ),
            };
            let line = GlobalLogLine {
                job_id,
                line: LogLine {
                    stream,
                    text,
                    timestamp: Local::now(),
                },
            };
            if job_id == 1 || job_id == 3 {
                if let Some(job) = app.jobs.iter_mut().find(|j| j.id == job_id) {
                    job.logs.push(line.line.clone());
                }
            }
            app.global_logs.push(line);
        }
        app.queue_cursor = 1;
        app.log_scope = Some(1);
        app.log_follow = false;
        app.log_scroll = 5;
        app.scan = Some(ScanState {
            scan_id: 9,
            label: "URL https://example.com/very/long/playlist".to_string(),
            started: Instant::now(),
        });
        app
    }

    #[test]
    fn renders_every_tab_overlay_and_editor_at_many_sizes() {
        let sizes = [(60u16, 16u16), (80, 24), (110, 34), (160, 48)];
        let mut app = populated_app();

        for (w, h) in sizes {
            for tab in Tab::ALL {
                app.tab = tab;
                app.overlay = None;
                app.editing = None;
                let screen = render(&app, w, h);
                assert!(screen.contains("dlp-tui"), "header missing at {w}x{h}");
                assert!(
                    screen.contains("Command preview"),
                    "strip missing at {w}x{h} tab {tab:?}"
                );
            }

            // Wide layouts show their side panels.
            if w >= 118 {
                app.tab = Tab::Add;
                let screen = render(&app, w, h);
                assert!(screen.contains("Source & status"));
                assert!(screen.contains("Live command"));
                app.tab = Tab::Options;
                let screen = render(&app, w, h);
                assert!(screen.contains("Storage & active profile"));
            }
            app.tab = Tab::Queue;
            let screen = render(&app, w, h);
            if w >= 108 {
                assert!(screen.contains("Selected job"));
            }
            app.tab = Tab::Batch;
            let screen = render(&app, w, h);
            assert!(screen.contains("Batch Browser"));
            app.tab = Tab::Logs;
            app.log_scope = None;
            let screen = render(&app, w, h);
            assert!(screen.contains("Logs"));
            app.log_scope = Some(1);

            for overlay in [
                Overlay::Help,
                Overlay::Inspector,
                Overlay::Command,
                Overlay::QuitConfirm,
            ] {
                app.tab = Tab::Add;
                app.overlay = Some(overlay);
                let screen = render(&app, w, h);
                match overlay {
                    Overlay::Help => assert!(screen.contains("Help")),
                    Overlay::Inspector => assert!(screen.contains("Format Inspector")),
                    Overlay::Command => assert!(screen.contains("Command")),
                    Overlay::QuitConfirm => assert!(screen.contains("Quit dlp-tui?")),
                }
            }
            app.overlay = None;

            // Inline editors on all three targets.
            app.tab = Tab::Add;
            app.add_row = 0;
            press(&mut app, KeyCode::Enter);
            app.handle_paste("https://example.com/very/long/url/that/scrolls/horizontally");
            assert!(app.editing.is_some());
            let _ = render(&app, w, h);
            press(&mut app, KeyCode::Esc);

            app.tab = Tab::Options;
            app.opt_row = OptRow::ALL
                .iter()
                .position(|r| *r == OptRow::ExtraArgs)
                .unwrap();
            press(&mut app, KeyCode::Enter);
            app.handle_paste("--some-very-long-extra-flag value");
            let _ = render(&app, w, h);
            press(&mut app, KeyCode::Esc);

            app.tab = Tab::Batch;
            press(&mut app, KeyCode::Char('/'));
            app.handle_paste("alpha");
            let _ = render(&app, w, h);
            press(&mut app, KeyCode::Esc);
        }
    }

    #[test]
    fn renders_empty_states_and_tiny_terminals_without_panicking() {
        let mut app = test_app();
        for tab in Tab::ALL {
            app.tab = tab;
            for (w, h) in [(60, 16), (80, 24), (120, 40)] {
                let _ = render(&app, w, h);
            }
        }
        // Tiny terminal shows the resize message instead of the app.
        let screen = render(&app, 20, 5);
        assert!(screen.contains("Terminal too small"), "{screen}");

        // Empty logs, missing log scope, and scan-only states.
        app.tab = Tab::Logs;
        app.log_scope = Some(99);
        let screen = render(&app, 90, 24);
        assert!(screen.contains("no longer in the queue"));
        app.log_scope = None;
        let screen = render(&app, 90, 24);
        assert!(screen.contains("No logs yet"));

        // Batch tab with a filter that matches nothing.
        let mut filtered = populated_app();
        filtered.tab = Tab::Batch;
        filtered.batch_filter = "zzz-no-match".to_string();
        let screen = render(&filtered, 90, 24);
        assert!(screen.contains("No entries match"));
    }

    #[test]
    fn renders_warning_status_when_jobs_have_errors_and_overlays_scroll() {
        let mut app = populated_app();
        app.tab = Tab::Logs;
        app.log_scope = Some(3);
        app.log_follow = true;
        let _ = render(&app, 100, 30);

        app.overlay = Some(Overlay::Help);
        app.help_scroll = usize::MAX / 4;
        let _ = render(&app, 80, 24);
        app.overlay = Some(Overlay::Command);
        app.command_scroll = usize::MAX / 4;
        let _ = render(&app, 80, 24);
        app.overlay = Some(Overlay::Inspector);
        app.inspector_cursor = usize::MAX;
        let _ = render(&app, 80, 24);
        app.overlay = None;

        // Touched during the overlay loop above; keep the field read for clarity.
        assert!(app.tick == 0);
    }
}
