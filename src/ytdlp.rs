//! yt-dlp integration: argv builders, metadata scanning, progress parsing and
//! cancellable child processes with streamed stdout/stderr.
//!
//! The UI never shells out through `sh -c`: commands are assembled as argv
//! vectors and spawned directly, so the preview is exact and injection-safe.

use crate::archive::{FILE_MARKER, FILE_PRINT_TEMPLATE};
use crate::config::{
    expand_tilde, is_valid_audio_quality, Settings, DEFAULT_TEMPLATE_BATCH, DEFAULT_TEMPLATE_SINGLE,
};
use crate::events::{AppEvent, EventTx, JobOutcome};
use crate::types::*;
use crate::util::summarize_stderr;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::oneshot;

pub const YTDLP_BIN: &str = "yt-dlp";
pub const FFMPEG_BIN: &str = "ffmpeg";
pub const PROGRESS_MARKER: &str = "DLP_PROGRESS|";

/// Custom progress template. yt-dlp prints one line per update because of
/// `--newline`; numeric fields are locale-independent and easy to parse.
pub const PROGRESS_TEMPLATE: &str = "download:DLP_PROGRESS|%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(progress.fragment_index)s|%(progress.fragment_count)s";

/// What a generated command should operate on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    /// The URL typed on the Add tab: playlists are allowed to expand.
    Url(&'a str),
    /// One entry picked in the Batch Browser: never expand an enclosing playlist.
    /// `index` is the entry's position in the scanned collection; it is injected
    /// as `playlist_index` so batch output templates stay meaningful even though
    /// the entry is downloaded as an individual, `--no-playlist` video.
    Entry { url: &'a str, index: Option<usize> },
    /// A `.txt` batch file passed through `-a`.
    BatchFile(&'a str),
}

impl<'a> Target<'a> {
    pub fn value(&self) -> &'a str {
        match self {
            Target::Url(v) | Target::Entry { url: v, .. } | Target::BatchFile(v) => v,
        }
    }
}

/// Split raw extra flags with POSIX shell-word rules.
pub fn parse_extra_args(extra: &str) -> Result<Vec<String>, String> {
    let trimmed = extra.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    shell_words::split(trimmed).map_err(|err| format!("Invalid extra flags: {err}"))
}

fn push_pair(args: &mut Vec<String>, flag: &str, value: &str) {
    args.push(flag.to_string());
    args.push(value.to_string());
}

fn push_network_args(args: &mut Vec<String>, settings: &Settings) {
    let browser = settings.cookies_from_browser.trim();
    if !browser.is_empty() {
        push_pair(args, "--cookies-from-browser", browser);
    }
    let cookies_file = settings.cookies_file.trim();
    if !cookies_file.is_empty() {
        let path = expand_tilde(cookies_file);
        push_pair(args, "--cookies", &path.to_string_lossy());
    }
    let proxy = settings.proxy.trim();
    if !proxy.is_empty() {
        push_pair(args, "--proxy", proxy);
    }
}

fn push_target_tail(args: &mut Vec<String>, target: &Target<'_>) -> Result<(), String> {
    match target {
        Target::Url(url) => {
            let url = url.trim();
            if url.is_empty() {
                return Err("A URL is required.".to_string());
            }
            args.push("--".to_string());
            args.push(url.to_string());
        }
        Target::Entry { url, .. } => {
            let url = url.trim();
            if url.is_empty() {
                return Err("The selected entry has no download URL.".to_string());
            }
            args.push("--no-playlist".to_string());
            args.push("--".to_string());
            args.push(url.to_string());
        }
        Target::BatchFile(path) => {
            let raw = path.trim();
            if raw.is_empty() {
                return Err("A batch file path is required.".to_string());
            }
            let expanded = expand_tilde(raw);
            push_pair(args, "-a", &expanded.to_string_lossy());
        }
    }
    Ok(())
}

/// Validate paths and create output/archive directories before queueing.
/// Nothing is created by the command builders themselves.
pub fn prepare_paths(settings: &Settings, target: &Target<'_>) -> Result<(), String> {
    match target {
        Target::BatchFile(path) => {
            let raw = path.trim();
            if raw.is_empty() {
                return Err("A batch file path is required.".to_string());
            }
            let expanded = expand_tilde(raw);
            if !expanded.is_file() {
                return Err(format!("Batch file not found: {}", expanded.display()));
            }
        }
        Target::Url(url) | Target::Entry { url, .. } => {
            if url.trim().is_empty() {
                return Err("A URL is required.".to_string());
            }
        }
    }

    let output_dir = expand_tilde(&settings.output_dir);
    if settings.output_dir.trim().is_empty() {
        return Err("Output directory must not be empty.".to_string());
    }
    std::fs::create_dir_all(&output_dir).map_err(|err| {
        format!(
            "Cannot create output directory {}: {err}",
            output_dir.display()
        )
    })?;

    if settings.archive_active() {
        let archive = expand_tilde(&settings.archive_path);
        if settings.archive_path.trim().is_empty() {
            return Err("Archive path must not be empty while the archive is enabled.".to_string());
        }
        if let Some(parent) = archive.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    format!(
                        "Cannot create archive directory {}: {err}",
                        parent.display()
                    )
                })?;
            }
        }
    }

    let cookies_file = settings.cookies_file.trim();
    if !cookies_file.is_empty() {
        let path = expand_tilde(cookies_file);
        if !path.is_file() {
            return Err(format!("Cookies file not found: {}", path.display()));
        }
    }
    Ok(())
}

fn validate_common(settings: &Settings, extra: &[String]) -> Result<(), String> {
    if !settings.sleep_interval.is_finite() || settings.sleep_interval < 0.0 {
        return Err("Sleep interval must be a non-negative number.".to_string());
    }
    if !settings.sleep_requests.is_finite() || settings.sleep_requests < 0.0 {
        return Err("Sleep before requests must be a non-negative number.".to_string());
    }
    if settings.archive_active() && settings.archive_path.trim().is_empty() {
        return Err("Archive path must not be empty while the archive is enabled.".to_string());
    }
    if settings.output_dir.trim().is_empty() {
        return Err("Output directory must not be empty.".to_string());
    }
    let _ = extra;
    Ok(())
}

/// Build the complete argv for one download job (argv[0] is the program).
///
/// `is_batch` selects the smart album/playlist output template.
pub fn build_download_command(
    settings: &Settings,
    target: &Target<'_>,
    is_batch: bool,
    program: &str,
) -> Result<Vec<String>, String> {
    let extra = parse_extra_args(&settings.extra_args)?;
    validate_common(settings, &extra)?;
    let mut args: Vec<String> = vec![program.to_string(), "--ignore-config".to_string()];
    let quality = settings.audio_quality.trim();
    let mode = settings.mode;
    let downloadable = mode != DownloadMode::SubtitlesOnly;

    if mode == DownloadMode::Audio
        && settings.audio_format.uses_quality()
        && !is_valid_audio_quality(quality)
    {
        return Err("Audio quality must be 0–10 (VBR) or a bitrate like 128K / 192k.".to_string());
    }

    // Subtitles requested for a downloadable job (embedding implies writing).
    let want_manual_subs = if downloadable {
        settings.subtitle_enabled || settings.subtitle_embed
    } else {
        settings.subtitle_enabled
    };
    let want_any_subs = want_manual_subs || settings.subtitle_auto;
    if want_any_subs && settings.subtitle_languages.trim().is_empty() {
        return Err("Subtitle languages must not be empty (for example: en,uk).".to_string());
    }

    let sponsor_active = downloadable
        && settings.sponsorblock_enabled
        && !settings.sponsorblock_categories.trim().is_empty();

    // In Subtitles/Meta Only mode with no explicit side output selected, fall
    // back to writing the info JSON so the job produces something useful.
    let subs_meta_fallback = mode == DownloadMode::SubtitlesOnly
        && !settings.subtitle_enabled
        && !settings.subtitle_auto
        && !settings.write_thumbnail
        && !settings.write_info_json;

    match mode {
        DownloadMode::Audio => {
            // An exact audio format ID picked in the inspector replaces the
            // automatic bestaudio choice (and falls back safely if it vanishes).
            let audio_id = settings.audio_format_id.trim();
            let audio_selector = if audio_id.is_empty() {
                "bestaudio/best".to_string()
            } else {
                format!("{audio_id}/bestaudio/best")
            };
            push_pair(&mut args, "-f", &audio_selector);
            args.push("-x".to_string());
            if let Some(format) = settings.audio_format.arg() {
                push_pair(&mut args, "--audio-format", format);
                if settings.audio_format.uses_quality() {
                    push_pair(&mut args, "--audio-quality", quality);
                }
            }
            if settings.embed_metadata {
                args.push("--embed-metadata".to_string());
            }
            if settings.embed_thumbnail {
                args.push("--embed-thumbnail".to_string());
            }
            if settings.convert_thumbnails_jpg {
                push_pair(&mut args, "--convert-thumbnails", "jpg");
            }
        }
        DownloadMode::VideoAudio => {
            let video_id = settings.video_format_id.trim();
            let audio_id = settings.audio_format_id.trim();
            let cap = match settings.resolution_cap.height() {
                Some(h) => format!("[height<={h}]"),
                None => String::new(),
            };
            let format = if !video_id.is_empty() {
                let audio = if audio_id.is_empty() {
                    "bestaudio"
                } else {
                    audio_id
                };
                format!("{video_id}+{audio}/{video_id}")
            } else if !audio_id.is_empty() {
                format!("bestvideo{cap}+{audio_id}/best{cap}")
            } else {
                format!("bestvideo{cap}+bestaudio/best{cap}")
            };
            push_pair(&mut args, "-f", &format);
            if let Some(container) = settings.container.arg() {
                push_pair(&mut args, "--merge-output-format", container);
            }
        }
        DownloadMode::VideoOnly => {
            let video_id = settings.video_format_id.trim();
            let cap = match settings.resolution_cap.height() {
                Some(h) => format!("[height<={h}]"),
                None => String::new(),
            };
            let format = if video_id.is_empty() {
                format!("bestvideo{cap}")
            } else {
                video_id.to_string()
            };
            push_pair(&mut args, "-f", &format);
            if let Some(container) = settings.container.arg() {
                push_pair(&mut args, "--remux-video", container);
            }
        }
        DownloadMode::SubtitlesOnly => {
            args.push("--skip-download".to_string());
        }
    }

    // Subtitle sidecar downloads apply to every mode; in downloadable modes an
    // explicit language list is only passed when subtitles are actually wanted.
    if want_manual_subs {
        args.push("--write-subs".to_string());
    }
    if settings.subtitle_auto {
        args.push("--write-auto-subs".to_string());
    }
    if want_any_subs {
        push_pair(&mut args, "--sub-langs", settings.subtitle_languages.trim());
    }
    if downloadable {
        if settings.subtitle_embed {
            args.push("--embed-subs".to_string());
        }
        if sponsor_active {
            args.push(settings.sponsorblock_mode.flag().to_string());
            args.push(settings.sponsorblock_categories.trim().to_string());
        }
        if settings.split_chapters {
            args.push("--split-chapters".to_string());
        }
    }
    if settings.write_thumbnail {
        args.push("--write-thumbnail".to_string());
    }
    if settings.write_info_json || subs_meta_fallback {
        args.push("--write-info-json".to_string());
    }

    // Reliable, machine-readable progress. `--print` implies quiet mode, so
    // pair it with `--progress` to keep the progress template alive; the print
    // marker reports the final media path for archive verification.
    args.push("--newline".to_string());
    push_pair(&mut args, "--color", "never");
    args.push("--progress".to_string());
    // Keep normal stage output in the Logs view while retaining the marker.
    args.push("--no-quiet".to_string());
    push_pair(&mut args, "--print", FILE_PRINT_TEMPLATE);
    push_pair(&mut args, "--progress-template", PROGRESS_TEMPLATE);
    push_pair(&mut args, "--retries", &settings.retries.to_string());
    push_pair(
        &mut args,
        "--fragment-retries",
        &settings.retries.to_string(),
    );
    if settings.sleep_interval > 0.0 {
        push_pair(
            &mut args,
            "--sleep-interval",
            &settings.sleep_interval.to_string(),
        );
    }
    if settings.sleep_requests > 0.0 {
        push_pair(
            &mut args,
            "--sleep-requests",
            &settings.sleep_requests.to_string(),
        );
    }
    let limit_rate = settings.limit_rate.trim();
    if !limit_rate.is_empty() {
        push_pair(&mut args, "--limit-rate", limit_rate);
    }
    push_network_args(&mut args, settings);

    let output_dir = expand_tilde(&settings.output_dir);
    push_pair(&mut args, "-P", &output_dir.to_string_lossy());

    let raw_template = settings.effective_template(is_batch);
    let template = if raw_template.trim().is_empty() {
        if is_batch {
            DEFAULT_TEMPLATE_BATCH
        } else {
            DEFAULT_TEMPLATE_SINGLE
        }
    } else {
        raw_template.trim()
    };
    push_pair(&mut args, "-o", template);

    if settings.archive_active() {
        let archive = expand_tilde(&settings.archive_path);
        push_pair(&mut args, "--download-archive", &archive.to_string_lossy());
    }

    // Batch-browser entries are fetched with --no-playlist, so yt-dlp has no
    // playlist_index for template fields such as %(playlist_index)02d. Inject
    // the position from the scan so the batch template gets 01, 02, ... instead
    // of NA / 0. Raw flags come later and may still override this.
    if let Target::Entry {
        index: Some(index), ..
    } = target
    {
        push_pair(
            &mut args,
            "--parse-metadata",
            &format!("{index}:playlist_index"),
        );
    }

    // Escape hatch: raw flags go right before the target so they can override
    // earlier generated options under yt-dlp's last-one-wins parsing.
    args.extend(extra);
    push_target_tail(&mut args, target)?;
    Ok(args)
}

/// Build the metadata scan command (`--flat-playlist --dump-single-json`).
/// Auth/network options and raw extra flags are included so private or
/// authenticated sources can be inspected as well.
pub fn build_scan_command(
    settings: &Settings,
    target: &Target<'_>,
    program: &str,
) -> Result<Vec<String>, String> {
    let extra = parse_extra_args(&settings.extra_args)?;
    let mut args: Vec<String> = vec![
        program.to_string(),
        "--ignore-config".to_string(),
        "--flat-playlist".to_string(),
        "--dump-single-json".to_string(),
        "--no-warnings".to_string(),
        "--color".to_string(),
        "never".to_string(),
    ];
    push_network_args(&mut args, settings);
    args.extend(extra);
    match target {
        Target::Entry { url, .. } => {
            // Scanning is normally done on the Add tab, but keep behavior sane.
            args.push("--no-playlist".to_string());
            args.push("--".to_string());
            args.push(url.trim().to_string());
        }
        _ => push_target_tail(&mut args, target)?,
    }
    Ok(args)
}

/// Make sure `~/.local/bin` is on `PATH` before probing tools or spawning
/// children. Desktop launchers often omit it, while the current upstream
/// `yt-dlp` and its JavaScript runtime (`deno`) are commonly installed there.
pub fn ensure_user_bin_in_path() {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let bin = home.join(".local/bin");
    if !bin.is_dir() {
        return;
    }
    let current = std::env::var_os("PATH").unwrap_or_default();
    if let Some(updated) = prepend_path_dir(&bin, &current) {
        std::env::set_var("PATH", updated);
    }
}

fn prepend_path_dir(dir: &Path, current: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    let mut paths: Vec<PathBuf> = std::env::split_paths(current).collect();
    if paths.iter().any(|existing| existing == dir) {
        return None;
    }
    paths.insert(0, dir.to_path_buf());
    std::env::join_paths(paths).ok()
}

/// Find a JavaScript runtime supported by recent `yt-dlp` builds. YouTube
/// extraction and some audio formats fail with HTTP 403 when none is present.
pub fn find_js_runtime() -> Option<(&'static str, PathBuf)> {
    const RUNTIMES: [&str; 5] = ["deno", "node", "bun", "qjs", "quickjs"];
    RUNTIMES
        .iter()
        .find_map(|name| find_in_path(name).map(|path| (*name, path)))
}

/// Locate an executable on `PATH` (or accept an explicit path).
pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    if path.components().count() > 1 {
        return path.is_file().then(|| path.to_path_buf());
    }
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Probe `name --version` without failing startup if the binary is absent.
pub async fn detect_tool(name: &str) -> ToolStatus {
    let path = find_in_path(name);
    let version = if let Some(binary) = &path {
        let fut = Command::new(binary)
            .arg("--version")
            .stdin(Stdio::null())
            .output();
        match tokio::time::timeout(Duration::from_secs(5), fut).await {
            Ok(Ok(output)) => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                stdout
                    .lines()
                    .chain(stderr.lines())
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(|line| {
                        if let Some(rest) = line.strip_prefix("ffmpeg version ") {
                            rest.split_whitespace().next().unwrap_or(line).to_string()
                        } else if let Some(rest) = line.strip_prefix("yt-dlp version ") {
                            rest.split_whitespace().next().unwrap_or(line).to_string()
                        } else {
                            line.to_string()
                        }
                    })
            }
            _ => None,
        }
    } else {
        None
    };
    ToolStatus {
        name: name.to_string(),
        path,
        version,
    }
}

// ---------------------------------------------------------------------------
// Metadata scan and JSON parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum ScanSource {
    SingleUrl(String),
    BatchFile,
}

/// Run a metadata scan and report the parsed result through the event channel.
pub async fn run_scan(command: Vec<String>, scan_id: u64, source: ScanSource, tx: EventTx) {
    let result = execute_scan(&command, &source).await;
    let _ = tx.send(AppEvent::ScanFinished { scan_id, result });
}

async fn execute_scan(command: &[String], source: &ScanSource) -> Result<ScanResult, String> {
    if command.is_empty() {
        return Err("Empty scan command.".to_string());
    }
    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = cmd
        .output()
        .await
        .map_err(|err| format!("Could not run {}: {err}", command[0]))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() {
            summarize_stderr(&stdout, 6)
        } else {
            summarize_stderr(&stderr, 6)
        };
        return Err(format!(
            "Metadata scan failed ({}): {detail}",
            status_label(output.status.code())
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let source = source.clone();
    tokio::task::spawn_blocking(move || parse_scan_output(&stdout, &source))
        .await
        .map_err(|err| format!("Metadata parser task failed: {err}"))?
}

fn status_label(code: Option<i32>) -> String {
    match code {
        Some(c) => format!("exit code {c}"),
        None => "terminated by signal".to_string(),
    }
}

/// Parse one or more JSON documents from `stdout`. `yt-dlp -a file -J` emits a
/// separate JSON document per input URL, so plain `serde_json::from_str` on the
/// whole stream is not enough.
fn extract_json_values(stdout: &str) -> Result<Vec<Value>, String> {
    let mut rest = stdout.trim_start();
    let mut values = Vec::new();
    while !rest.is_empty() {
        let Some(start) = rest.find('{') else {
            break;
        };
        rest = &rest[start..];
        let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
        match stream.next() {
            Some(Ok(value)) => {
                let consumed = stream.byte_offset();
                rest = rest[consumed..].trim_start();
                values.push(value);
            }
            Some(Err(err)) => {
                return Err(format!("Could not parse yt-dlp JSON output: {err}"));
            }
            None => break,
        }
    }
    if values.is_empty() {
        return Err("yt-dlp returned no JSON metadata.".to_string());
    }
    Ok(values)
}

/// Turn raw `-J` output into either a single item (with formats) or a batch.
pub fn parse_scan_output(stdout: &str, source: &ScanSource) -> Result<ScanResult, String> {
    let values = extract_json_values(stdout)?;
    let batch_source = matches!(source, ScanSource::BatchFile);
    let single_source_url = match source {
        ScanSource::SingleUrl(url) => Some(url.as_str()),
        ScanSource::BatchFile => None,
    };

    let mut result = ScanResult::default();
    let mut collected: Vec<MediaEntry> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut saw_container = false;
    let mut saw_single = false;
    let mut single_formats: Vec<FormatInfo> = Vec::new();

    for value in values {
        let Some(obj) = value.as_object() else {
            continue;
        };
        let parent_url = str_field(obj, "webpage_url")
            .or_else(|| str_field(obj, "original_url"))
            .or(single_source_url);
        let parent_uploader = str_field(obj, "uploader")
            .or_else(|| str_field(obj, "channel"))
            .or_else(|| str_field(obj, "album_artist"))
            .or_else(|| str_field(obj, "creator"));
        let parent_title = str_field(obj, "title").or_else(|| str_field(obj, "playlist_title"));

        if let Some(entries) = obj.get("entries").and_then(Value::as_array) {
            saw_container = true;
            if result.title.is_empty() {
                if let Some(title) = parent_title {
                    result.title = title.to_string();
                }
            }
            if result.uploader.is_empty() {
                if let Some(uploader) = parent_uploader {
                    result.uploader = uploader.to_string();
                }
            }
            if result.webpage_url.is_none() {
                result.webpage_url = parent_url.map(str::to_string);
            }
            collect_container_entries(
                obj,
                entries,
                parent_uploader,
                parent_url,
                &mut collected,
                &mut seen_ids,
                0,
            );
        } else if obj.contains_key("formats") || obj.contains_key("title") || obj.contains_key("id")
        {
            saw_single = true;
            if batch_source {
                let index = collected.len() + 1;
                collected.push(parse_entry(obj, obj, parent_uploader, parent_url, index));
            } else {
                if result.title.is_empty() {
                    result.title = parent_title.unwrap_or_default().to_string();
                }
                if result.uploader.is_empty() {
                    result.uploader = parent_uploader.unwrap_or_default().to_string();
                }
                if result.webpage_url.is_none() {
                    result.webpage_url = parent_url.map(str::to_string);
                }
                single_formats = parse_formats(obj);
            }
        }
    }

    if batch_source || saw_container {
        result.entries = collected;
        result.formats.clear();
        result.is_collection = true;
    } else if saw_single {
        result.formats = single_formats;
        result.is_collection = false;
    } else {
        return Err(
            "yt-dlp returned metadata in an unexpected shape (no formats and no entries)."
                .to_string(),
        );
    }

    if result.is_collection {
        if result.entries.is_empty() {
            return Err(
                "No downloadable entries were found (the collection may be empty, private or unavailable — or yt-dlp may be outdated; run 'yt-dlp --version' and update it)."
                    .to_string(),
            );
        }
        if result.title.is_empty() {
            result.title = format!("Batch ({} entries)", result.entries.len());
        }
    } else if result.formats.is_empty() {
        return Err(
            "No formats were reported for this URL. It may require authentication or may not be a media page."
                .to_string(),
        );
    }
    Ok(result)
}

fn str_field<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    let value = map.get(key)?.as_str()?.trim();
    if value.is_empty() || value == "NA" || value == "None" {
        None
    } else {
        Some(value)
    }
}

fn id_field(map: &Map<String, Value>, key: &str) -> Option<String> {
    match map.get(key)? {
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn u64_field(map: &Map<String, Value>, key: &str) -> Option<u64> {
    match map.get(key)? {
        Value::Number(n) => n.as_u64().or_else(|| {
            n.as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v.round() as u64)
        }),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn f64_field(map: &Map<String, Value>, key: &str) -> Option<f64> {
    match map.get(key)? {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn url_origin(url: &str) -> Option<&str> {
    let scheme_end = url.find("://")? + 3;
    let rest = &url[scheme_end..];
    let host_end = rest.find('/').map(|i| scheme_end + i).unwrap_or(url.len());
    Some(&url[..host_end])
}

fn resolve_entry_url(
    entry: &Map<String, Value>,
    parent: &Map<String, Value>,
    fallback_parent_url: Option<&str>,
    entry_id: &str,
) -> String {
    for key in ["webpage_url", "original_url", "url"] {
        if let Some(value) = str_field(entry, key) {
            if value.starts_with("http://") || value.starts_with("https://") {
                return value.to_string();
            }
        }
    }
    let extractor = str_field(entry, "ie_key")
        .or_else(|| str_field(entry, "extractor_key"))
        .or_else(|| str_field(parent, "extractor_key"))
        .or_else(|| str_field(parent, "ie_key"))
        .unwrap_or("");
    let raw_url = str_field(entry, "url").unwrap_or("");
    if extractor.to_ascii_lowercase().contains("youtube") && !entry_id.is_empty() {
        return format!("https://www.youtube.com/watch?v={entry_id}");
    }
    let base = fallback_parent_url.or_else(|| str_field(parent, "webpage_url"));
    if let Some(base) = base {
        if raw_url.starts_with('/') {
            if let Some(origin) = url_origin(base) {
                return format!("{origin}{raw_url}");
            }
        }
    }
    if !raw_url.is_empty() {
        return raw_url.to_string();
    }
    entry_id.to_string()
}

/// Flatten a container's entries into downloadable media rows.
///
/// yt-dlp reports a channel/artist root as nested tab playlists (Videos,
/// Shorts, Live, Releases, ...). `--flat-playlist` flattens each tab, not the
/// tabs themselves, so a recursive walk is required or the browser would show
/// tab URLs as if they were individual media entries. Nested containers with
/// no entries are skipped; duplicate video IDs across tabs are collapsed.
fn collect_container_entries(
    container: &Map<String, Value>,
    entries: &[Value],
    inherited_uploader: Option<&str>,
    fallback_url: Option<&str>,
    collected: &mut Vec<MediaEntry>,
    seen_ids: &mut HashSet<String>,
    depth: usize,
) {
    const MAX_DEPTH: usize = 8;
    if depth > MAX_DEPTH {
        return;
    }
    let container_uploader = str_field(container, "uploader")
        .or_else(|| str_field(container, "channel"))
        .or_else(|| str_field(container, "album_artist"))
        .or_else(|| str_field(container, "artist"))
        .or_else(|| str_field(container, "creator"))
        .or(inherited_uploader);
    let container_url = str_field(container, "webpage_url")
        .or_else(|| str_field(container, "original_url"))
        .or(fallback_url);
    for entry in entries {
        // Flat playlists contain `null` for deleted/private entries.
        let Some(entry_obj) = entry.as_object() else {
            continue;
        };
        if let Some(nested) = entry_obj.get("entries").and_then(Value::as_array) {
            collect_container_entries(
                entry_obj,
                nested,
                container_uploader,
                container_url,
                collected,
                seen_ids,
                depth + 1,
            );
            continue;
        }
        let id = id_field(entry_obj, "id").unwrap_or_default();
        if !id.is_empty() && !seen_ids.insert(id) {
            continue;
        }
        let index = collected.len() + 1;
        collected.push(parse_entry(
            entry_obj,
            container,
            container_uploader,
            container_url,
            index,
        ));
    }
}

fn parse_entry(
    entry: &Map<String, Value>,
    parent: &Map<String, Value>,
    parent_uploader: Option<&str>,
    fallback_url: Option<&str>,
    index: usize,
) -> MediaEntry {
    let id = id_field(entry, "id").unwrap_or_default();
    let title = str_field(entry, "title")
        .map(str::to_string)
        .unwrap_or_else(|| {
            if id.is_empty() {
                "Untitled".to_string()
            } else {
                id.clone()
            }
        });
    let uploader = str_field(entry, "uploader")
        .or_else(|| str_field(entry, "channel"))
        .or_else(|| str_field(entry, "artist"))
        .or_else(|| str_field(entry, "creator"))
        .or(parent_uploader)
        .unwrap_or("Unknown")
        .to_string();
    let duration = f64_field(entry, "duration");
    let availability = str_field(entry, "availability")
        .or_else(|| str_field(entry, "live_status"))
        .or_else(|| str_field(parent, "availability"))
        .unwrap_or("unknown")
        .to_string();
    let url = resolve_entry_url(entry, parent, fallback_url, &id);
    MediaEntry {
        index,
        id,
        title,
        uploader,
        duration,
        availability,
        url,
        selected: false,
    }
}

fn parse_formats(obj: &Map<String, Value>) -> Vec<FormatInfo> {
    let mut formats = Vec::new();
    let Some(items) = obj.get("formats").and_then(Value::as_array) else {
        return formats;
    };
    for item in items {
        let Some(fmt) = item.as_object() else {
            continue;
        };
        let Some(format_id) = id_field(fmt, "format_id") else {
            continue;
        };
        formats.push(FormatInfo {
            format_id,
            ext: str_field(fmt, "ext").unwrap_or("?").to_string(),
            resolution: str_field(fmt, "resolution").unwrap_or("").to_string(),
            width: u64_field(fmt, "width"),
            height: u64_field(fmt, "height"),
            fps: f64_field(fmt, "fps"),
            vcodec: str_field(fmt, "vcodec").map(str::to_string),
            acodec: str_field(fmt, "acodec").map(str::to_string),
            abr: f64_field(fmt, "abr"),
            tbr: f64_field(fmt, "tbr"),
            filesize: u64_field(fmt, "filesize").or_else(|| u64_field(fmt, "filesize_approx")),
            format_note: str_field(fmt, "format_note").unwrap_or("").to_string(),
            protocol: str_field(fmt, "protocol").unwrap_or("").to_string(),
            language: str_field(fmt, "language").map(str::to_string),
        });
    }
    formats
}

// ---------------------------------------------------------------------------
// Progress parsing
// ---------------------------------------------------------------------------

fn progress_value(raw: Option<&str>) -> Option<&str> {
    let value = raw?.trim();
    if value.is_empty()
        || value.eq_ignore_ascii_case("na")
        || value.eq_ignore_ascii_case("none")
        || value.eq_ignore_ascii_case("null")
    {
        None
    } else {
        Some(value)
    }
}

fn progress_u64(raw: Option<&str>) -> Option<u64> {
    let value = progress_value(raw)?;
    value.parse::<u64>().ok().or_else(|| {
        value
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| v.round() as u64)
    })
}

fn progress_f64(raw: Option<&str>) -> Option<f64> {
    let value = progress_value(raw)?;
    value
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// Decode a stdout segment produced by `PROGRESS_TEMPLATE`.
///
/// Returns `None` when the line is ordinary output (no marker), and `Some`
/// even for a malformed marker line so raw protocol noise is never logged.
pub fn parse_progress_line(line: &str) -> Option<Progress> {
    let marker_at = line.find(PROGRESS_MARKER)?;
    let rest = &line[marker_at + PROGRESS_MARKER.len()..];
    let fields: Vec<&str> = rest.split('|').collect();
    let at = |index: usize| -> Option<&str> { fields.get(index).copied() };

    let raw_status = progress_value(at(0)).unwrap_or("").to_string();
    let downloaded = progress_u64(at(1));
    let total = progress_u64(at(2)).or_else(|| progress_u64(at(3)));
    let speed = progress_f64(at(4));
    let eta = progress_u64(at(5));
    let fragment_index = progress_u64(at(6));
    let fragment_count = progress_u64(at(7));

    let mut percent = match (downloaded, total) {
        (Some(done), Some(all)) if all > 0 => {
            Some(((done as f64 / all as f64) * 100.0).clamp(0.0, 100.0))
        }
        _ => None,
    };
    if percent.is_none() {
        if let (Some(done), Some(all)) = (fragment_index, fragment_count) {
            if all > 0 {
                percent = Some(((done as f64 / all as f64) * 100.0).clamp(0.0, 100.0));
            }
        }
    }

    let lower = raw_status.to_ascii_lowercase();
    let stage = match lower.as_str() {
        "downloading" | "" => "Downloading".to_string(),
        "finished" => {
            percent = Some(100.0);
            "Download finished".to_string()
        }
        "error" => "Download error".to_string(),
        other => other.to_string(),
    };

    Some(Progress {
        percent,
        downloaded_bytes: downloaded,
        total_bytes: total,
        speed_bps: speed,
        eta_secs: eta,
        fragment_index,
        fragment_count,
        stage,
    })
}

/// Recognize yt-dlp post-processor banners in log lines to show a live stage.
pub fn detect_stage(text: &str) -> Option<&'static str> {
    let t = text.trim_start();
    if !t.starts_with('[') {
        return None;
    }
    const PREFIXES: &[(&str, &str)] = &[
        ("[ExtractAudio]", "Extracting audio"),
        ("[Merger]", "Merging formats"),
        ("[Metadata]", "Embedding metadata"),
        ("[EmbedThumbnail]", "Embedding thumbnail"),
        ("[ThumbnailsConvertor]", "Converting thumbnail"),
        ("[EmbedSubtitle]", "Embedding subtitles"),
        ("[SubtitlesConvertor]", "Converting subtitles"),
        ("[SponsorBlock]", "SponsorBlock"),
        ("[ModifyChapters]", "Removing sponsor segments"),
        ("[SplitChapters]", "Splitting chapters"),
        ("[MoveFiles]", "Moving files"),
        ("[VideoRemuxer]", "Remuxing video"),
        ("[VideoConvertor]", "Converting video"),
        ("[FixupM3u8]", "Remuxing"),
        ("[FixupTimestamp]", "Fixing timestamps"),
        ("[FixupDuration]", "Fixing duration"),
        ("[download] Destination:", "Downloading"),
        ("[info] Writing video metadata as JSON", "Writing info JSON"),
        ("[info] Writing video thumbnail", "Writing thumbnail"),
        ("[info] Downloading", "Downloading"),
    ];
    PREFIXES
        .iter()
        .find(|(prefix, _)| t.starts_with(prefix))
        .map(|(_, stage)| *stage)
}

// ---------------------------------------------------------------------------
// Child process execution
// ---------------------------------------------------------------------------

/// Stream one pipe line by line. Progress protocol lines are decoded and sent
/// as `JobProgress`; everything else becomes a `JobOutput` log event.
async fn read_stream<R: AsyncRead + Unpin>(job_id: u64, stream: R, kind: LogStream, tx: EventTx) {
    let mut reader = BufReader::new(stream);
    let mut buf: Vec<u8> = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) => break,
            Ok(_) => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                let text = String::from_utf8_lossy(&buf);
                // `--newline` separates updates with '\n', but handle stray
                // carriage-return-separated progress on the same chunk too.
                for segment in text.split('\r') {
                    if segment.trim().is_empty() {
                        continue;
                    }
                    if let Some(rest) = segment.strip_prefix(FILE_MARKER) {
                        let mut parts = rest.splitn(3, '|');
                        if let (Some(extractor), Some(id), Some(path)) =
                            (parts.next(), parts.next(), parts.next())
                        {
                            let extractor = extractor.trim();
                            let id = id.trim();
                            let path = path.trim();
                            if !extractor.is_empty() && !id.is_empty() && !path.is_empty() {
                                let _ = tx.send(AppEvent::ArchiveFile {
                                    job_id,
                                    key: format!("{extractor} {id}"),
                                    path: path.to_string(),
                                });
                            }
                        }
                        continue;
                    }
                    if let Some(progress) = parse_progress_line(segment) {
                        if tx.send(AppEvent::JobProgress { job_id, progress }).is_err() {
                            return;
                        }
                    } else if tx
                        .send(AppEvent::JobOutput {
                            job_id,
                            stream: kind,
                            text: segment.to_string(),
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            }
            Err(err) => {
                let _ = tx.send(AppEvent::JobOutput {
                    job_id,
                    stream: LogStream::System,
                    text: format!("Failed reading {} stream: {err}", kind.label()),
                });
                break;
            }
        }
    }
}

/// Send SIGTERM to the child's process group, wait up to 3 s, then escalate to
/// SIGKILL. Because the child is started with `process_group(0)`, yt-dlp and
/// every helper it spawns (ffmpeg, atomicparsley, ...) share the same group.
async fn terminate_process_group(child: &mut Child, pid: Option<u32>) -> Option<i32> {
    #[cfg(unix)]
    if let Some(pid) = pid {
        unsafe {
            libc::kill(-(pid as i32), libc::SIGTERM);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;

    match tokio::time::timeout(Duration::from_secs(3), child.wait()).await {
        Ok(Ok(status)) => {
            // Clean up any straggler in the group after the leader exited.
            #[cfg(unix)]
            if let Some(pid) = pid {
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGKILL);
                }
            }
            status.code()
        }
        Ok(Err(_)) => None,
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = pid {
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGKILL);
                }
            }
            let _ = child.start_kill();
            match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
                Ok(Ok(status)) => status.code(),
                _ => None,
            }
        }
    }
}

async fn join_reader(handle: Option<tokio::task::JoinHandle<()>>) {
    if let Some(mut handle) = handle {
        if tokio::time::timeout(Duration::from_secs(3), &mut handle)
            .await
            .is_err()
        {
            handle.abort();
        }
    }
}

/// Spawn one yt-dlp job, stream its output, and honor cancellation by killing
/// the entire process group. All outcomes are delivered as `AppEvent`s.
pub async fn run_job(
    job_id: u64,
    command: Vec<String>,
    tx: EventTx,
    mut cancel_rx: oneshot::Receiver<()>,
) {
    if command.is_empty() {
        let _ = tx.send(AppEvent::JobFinished {
            job_id,
            outcome: JobOutcome {
                status: JobStatus::Failed,
                exit_code: None,
                error: Some("Generated command is empty.".to_string()),
            },
        });
        return;
    }

    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            let _ = tx.send(AppEvent::JobFinished {
                job_id,
                outcome: JobOutcome {
                    status: JobStatus::Failed,
                    exit_code: None,
                    error: Some(format!("Could not start {}: {err}", command[0])),
                },
            });
            return;
        }
    };
    let pid = child.id();
    let _ = tx.send(AppEvent::JobStarted { job_id, pid });

    let stdout_handle = child
        .stdout
        .take()
        .map(|out| tokio::spawn(read_stream(job_id, out, LogStream::Stdout, tx.clone())));
    let stderr_handle = child
        .stderr
        .take()
        .map(|err| tokio::spawn(read_stream(job_id, err, LogStream::Stderr, tx.clone())));

    enum WaitOutcome {
        Exited(std::io::Result<std::process::ExitStatus>),
        Cancelled,
    }

    // The wait future is scoped so the borrow of `child` ends before the
    // cancellation branch is allowed to reap/kill it.
    let wait_outcome = {
        let wait = child.wait();
        tokio::pin!(wait);
        tokio::select! {
            biased;
            _ = &mut cancel_rx => WaitOutcome::Cancelled,
            result = &mut wait => WaitOutcome::Exited(result),
        }
    };

    let (status, exit_code, error) = match wait_outcome {
        WaitOutcome::Cancelled => {
            let code = terminate_process_group(&mut child, pid).await;
            (JobStatus::Cancelled, code, None)
        }
        WaitOutcome::Exited(Ok(exit_status)) => {
            let code = exit_status.code();
            if exit_status.success() {
                (JobStatus::Completed, code, None)
            } else {
                (
                    JobStatus::Failed,
                    code,
                    Some(format!("yt-dlp exited with {}", status_label(code))),
                )
            }
        }
        WaitOutcome::Exited(Err(err)) => (
            JobStatus::Failed,
            None,
            Some(format!("Failed while waiting for yt-dlp: {err}")),
        ),
    };

    // Pipes close once the process (group) is gone; don't let a misbehaving
    // grandchild hold the UI's completion event hostage.
    join_reader(stdout_handle).await;
    join_reader(stderr_handle).await;

    let _ = tx.send(AppEvent::JobFinished {
        job_id,
        outcome: JobOutcome {
            status,
            exit_code,
            error,
        },
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::format_command;

    fn base_settings() -> Settings {
        Settings {
            output_dir: "/tmp/dlp-out".to_string(),
            archive_path: "/tmp/dlp-archive/archive.txt".to_string(),
            ..Default::default()
        }
    }

    fn pair_index(args: &[String], flag: &str, value: &str) -> Option<usize> {
        args.windows(2).position(|w| w[0] == flag && w[1] == value)
    }

    fn flag_index(args: &[String], flag: &str) -> Option<usize> {
        args.iter().position(|a| a == flag)
    }

    fn build(settings: &Settings, target: Target<'_>, is_batch: bool) -> Vec<String> {
        build_download_command(settings, &target, is_batch, "yt-dlp").expect("command builds")
    }

    #[test]
    fn default_audio_command_is_audio_first() {
        let s = base_settings();
        let cmd = build(&s, Target::Url("https://example.com/watch?v=1"), false);
        assert_eq!(cmd[0], "yt-dlp");
        assert_eq!(cmd[1], "--ignore-config");
        assert!(pair_index(&cmd, "-f", "bestaudio/best").is_some());
        assert!(flag_index(&cmd, "-x").is_some());
        assert!(pair_index(&cmd, "--audio-format", "opus").is_some());
        assert!(pair_index(&cmd, "--audio-quality", "0").is_some());
        assert!(flag_index(&cmd, "--embed-metadata").is_some());
        assert!(flag_index(&cmd, "--embed-thumbnail").is_some());
        assert!(pair_index(&cmd, "--convert-thumbnails", "jpg").is_some());
        assert!(pair_index(&cmd, "-P", "/tmp/dlp-out").is_some());
        assert!(pair_index(&cmd, "-o", DEFAULT_TEMPLATE_SINGLE).is_some());
        assert!(pair_index(&cmd, "--download-archive", "/tmp/dlp-archive/archive.txt").is_some());
        assert!(pair_index(&cmd, "--color", "never").is_some());
        assert!(pair_index(&cmd, "--progress-template", PROGRESS_TEMPLATE).is_some());
        assert!(pair_index(&cmd, "--print", FILE_PRINT_TEMPLATE).is_some());
        assert!(flag_index(&cmd, "--progress").is_some());
        assert!(flag_index(&cmd, "--no-quiet").is_some());
        assert!(flag_index(&cmd, "--newline").is_some());
        assert!(pair_index(&cmd, "--retries", "10").is_some());
        assert!(pair_index(&cmd, "--fragment-retries", "10").is_some());
        assert_eq!(
            &cmd[cmd.len() - 2..],
            &["--", "https://example.com/watch?v=1"]
        );
        // Defaults must not add video merging, subtitles, SponsorBlock or sleeps.
        for absent in [
            "--merge-output-format",
            "--remux-video",
            "--write-subs",
            "--embed-subs",
            "--sponsorblock-remove",
            "--sponsorblock-mark",
            "--split-chapters",
            "--sleep-interval",
            "--sleep-requests",
            "--limit-rate",
        ] {
            assert!(flag_index(&cmd, absent).is_none(), "unexpected {absent}");
        }
        assert!(!cmd.iter().any(|a| a == "-a"));
    }

    #[test]
    fn batch_uses_album_template_and_custom_override_wins() {
        let mut s = base_settings();
        let cmd = build(&s, Target::Url("https://example.com/playlist?list=X"), true);
        assert!(pair_index(&cmd, "-o", DEFAULT_TEMPLATE_BATCH).is_some());

        s.output_template = "custom/%(title)s.%(ext)s".to_string();
        let cmd = build(&s, Target::Url("https://example.com/watch?v=1"), false);
        assert!(pair_index(&cmd, "-o", "custom/%(title)s.%(ext)s").is_some());

        s.output_template.clear();
        s.template_single = "singles/%(title)s.%(ext)s".to_string();
        s.template_batch = "albums/%(album)s/%(title)s.%(ext)s".to_string();
        let single = build(&s, Target::Url("https://example.com/watch?v=1"), false);
        let batch = build(&s, Target::Url("https://example.com/playlist?list=X"), true);
        assert!(pair_index(&single, "-o", "singles/%(title)s.%(ext)s").is_some());
        assert!(pair_index(&batch, "-o", "albums/%(album)s/%(title)s.%(ext)s").is_some());
    }

    #[test]
    fn audio_formats_and_quality_rules() {
        let mut s = base_settings();

        s.audio_format = AudioFormat::M4a;
        s.audio_quality = "192K".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--audio-format", "m4a").is_some());
        assert!(pair_index(&cmd, "--audio-quality", "192K").is_some());

        s.audio_format = AudioFormat::Mp3;
        s.audio_quality = "320k".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--audio-format", "mp3").is_some());
        assert!(pair_index(&cmd, "--audio-quality", "320k").is_some());

        s.audio_format = AudioFormat::Flac;
        s.audio_quality = "not-a-quality".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--audio-format", "flac").is_some());
        assert!(flag_index(&cmd, "--audio-quality").is_none());
        // Lossless targets do not validate the unused quality field.
        assert!(pair_index(&cmd, "--embed-metadata", "x").is_none());

        s.audio_format = AudioFormat::Wav;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--audio-format", "wav").is_some());
        assert!(flag_index(&cmd, "--audio-quality").is_none());

        s.audio_format = AudioFormat::Best;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "-x").is_some());
        assert!(flag_index(&cmd, "--audio-format").is_none());
        assert!(flag_index(&cmd, "--audio-quality").is_none());

        s.audio_format = AudioFormat::Opus;
        s.audio_quality = "11".to_string();
        assert!(
            build_download_command(&s, &Target::Url("https://x.test/v"), false, "yt-dlp").is_err()
        );
        s.audio_quality = "".to_string();
        assert!(
            build_download_command(&s, &Target::Url("https://x.test/v"), false, "yt-dlp").is_err()
        );
    }

    #[test]
    fn audio_toggles_and_format_ids() {
        let mut s = base_settings();
        s.embed_metadata = false;
        s.embed_thumbnail = false;
        s.convert_thumbnails_jpg = false;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--embed-metadata").is_none());
        assert!(flag_index(&cmd, "--embed-thumbnail").is_none());
        assert!(flag_index(&cmd, "--convert-thumbnails").is_none());

        s.audio_format_id = "251".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "-f", "251/bestaudio/best").is_some());
    }

    #[test]
    fn video_audio_formats_resolution_and_container() {
        let mut s = base_settings();
        s.mode = DownloadMode::VideoAudio;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "-f", "bestvideo+bestaudio/best").is_some());
        assert!(flag_index(&cmd, "-x").is_none());
        assert!(flag_index(&cmd, "--merge-output-format").is_none());

        s.resolution_cap = ResolutionCap::P1080;
        s.container = Container::Mkv;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(
            &cmd,
            "-f",
            "bestvideo[height<=1080]+bestaudio/best[height<=1080]"
        )
        .is_some());
        assert!(pair_index(&cmd, "--merge-output-format", "mkv").is_some());

        s.video_format_id = "137".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "-f", "137+bestaudio/137").is_some());

        s.audio_format_id = "251".to_string();
        s.container = Container::Mp4;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "-f", "137+251/137").is_some());
        assert!(pair_index(&cmd, "--merge-output-format", "mp4").is_some());

        s.video_format_id.clear();
        s.resolution_cap = ResolutionCap::P720;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "-f", "bestvideo[height<=720]+251/best[height<=720]").is_some());
        assert!(parsed_has_no_exact_audio_extension(&cmd));
    }

    fn parsed_has_no_exact_audio_extension(cmd: &[String]) -> bool {
        // VideoAudio merges streams; it must not also run audio extraction.
        !cmd.iter().any(|a| a == "-x" || a == "--audio-format")
    }

    #[test]
    fn video_only_formats_and_remux() {
        let mut s = base_settings();
        s.mode = DownloadMode::VideoOnly;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "-f", "bestvideo").is_some());
        assert!(flag_index(&cmd, "--remux-video").is_none());

        s.resolution_cap = ResolutionCap::P480;
        s.container = Container::Mp4;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "-f", "bestvideo[height<=480]").is_some());
        assert!(pair_index(&cmd, "--remux-video", "mp4").is_some());
        assert!(flag_index(&cmd, "--merge-output-format").is_none());

        s.video_format_id = "248".to_string();
        s.resolution_cap = ResolutionCap::P2160;
        s.container = Container::Webm;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "-f", "248").is_some());
        assert!(pair_index(&cmd, "--remux-video", "webm").is_some());
    }

    #[test]
    fn subtitles_meta_only_mode_and_fallback() {
        let mut s = base_settings();
        s.mode = DownloadMode::SubtitlesOnly;
        // With nothing selected, info JSON is written so the job is useful.
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--skip-download").is_some());
        assert!(flag_index(&cmd, "--write-info-json").is_some());
        assert!(flag_index(&cmd, "-x").is_none());
        assert!(flag_index(&cmd, "--write-subs").is_none());

        s.subtitle_enabled = true;
        s.subtitle_auto = true;
        s.subtitle_languages = "en,uk".to_string();
        s.subtitle_embed = true;
        s.write_thumbnail = true;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--skip-download").is_some());
        assert!(flag_index(&cmd, "--write-subs").is_some());
        assert!(flag_index(&cmd, "--write-auto-subs").is_some());
        assert!(pair_index(&cmd, "--sub-langs", "en,uk").is_some());
        assert!(flag_index(&cmd, "--write-thumbnail").is_some());
        // Embedding and SponsorBlock require media processing, so they are skipped.
        assert!(flag_index(&cmd, "--embed-subs").is_none());
        assert!(flag_index(&cmd, "--write-info-json").is_none());
        assert!(flag_index(&cmd, "--embed-metadata").is_none());

        s.write_thumbnail = false;
        s.write_info_json = true;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--write-info-json").is_some());

        s.subtitle_enabled = false;
        s.subtitle_auto = true;
        s.write_info_json = false;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--write-subs").is_none());
        assert!(flag_index(&cmd, "--write-auto-subs").is_some());
        assert!(pair_index(&cmd, "--sub-langs", "en,uk").is_some());
        assert!(flag_index(&cmd, "--write-info-json").is_none());
    }

    #[test]
    fn subtitles_in_download_modes() {
        let mut s = base_settings();
        s.subtitle_enabled = true;
        s.subtitle_auto = true;
        s.subtitle_languages = "en,uk".to_string();
        s.subtitle_embed = true;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--write-subs").is_some());
        assert!(flag_index(&cmd, "--write-auto-subs").is_some());
        assert!(pair_index(&cmd, "--sub-langs", "en,uk").is_some());
        assert!(flag_index(&cmd, "--embed-subs").is_some());

        // Embedding implies downloading subtitles even when write-subs is off.
        s.subtitle_enabled = false;
        s.subtitle_auto = false;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--write-subs").is_some());
        assert!(pair_index(&cmd, "--sub-langs", "en,uk").is_some());
        assert!(flag_index(&cmd, "--embed-subs").is_some());

        s.subtitle_languages = "  ".to_string();
        s.subtitle_enabled = true;
        assert!(
            build_download_command(&s, &Target::Url("https://x.test/v"), false, "yt-dlp").is_err()
        );
    }

    #[test]
    fn sponsorblock_chapters_and_sidecars() {
        let mut s = base_settings();
        s.sponsorblock_enabled = true;
        s.sponsorblock_categories = "sponsor,selfpromo".to_string();
        s.sponsorblock_mode = SponsorMode::Remove;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--sponsorblock-remove", "sponsor,selfpromo").is_some());
        assert!(flag_index(&cmd, "--sponsorblock-mark").is_none());

        s.sponsorblock_mode = SponsorMode::Mark;
        s.split_chapters = true;
        s.write_thumbnail = true;
        s.write_info_json = true;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--sponsorblock-mark", "sponsor,selfpromo").is_some());
        assert!(flag_index(&cmd, "--split-chapters").is_some());
        assert!(flag_index(&cmd, "--write-thumbnail").is_some());
        assert!(flag_index(&cmd, "--write-info-json").is_some());

        // In Subs/Meta Only mode SponsorBlock and chapter splitting are skipped.
        s.mode = DownloadMode::SubtitlesOnly;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--sponsorblock-mark").is_none());
        assert!(flag_index(&cmd, "--split-chapters").is_none());
    }

    #[test]
    fn network_retry_rate_and_sleep_options() {
        let mut s = base_settings();
        s.cookies_from_browser = "firefox".to_string();
        s.cookies_file = "/tmp/cookies.txt".to_string();
        s.proxy = "socks5://127.0.0.1:1080".to_string();
        s.retries = 3;
        s.sleep_interval = 1.5;
        s.sleep_requests = 2.0;
        s.limit_rate = "2M".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--cookies-from-browser", "firefox").is_some());
        assert!(pair_index(&cmd, "--cookies", "/tmp/cookies.txt").is_some());
        assert!(pair_index(&cmd, "--proxy", "socks5://127.0.0.1:1080").is_some());
        assert!(pair_index(&cmd, "--retries", "3").is_some());
        assert!(pair_index(&cmd, "--fragment-retries", "3").is_some());
        assert!(pair_index(&cmd, "--sleep-interval", "1.5").is_some());
        assert!(pair_index(&cmd, "--sleep-requests", "2").is_some());
        assert!(pair_index(&cmd, "--limit-rate", "2M").is_some());

        s.sleep_interval = 0.0;
        s.sleep_requests = 0.0;
        s.limit_rate.clear();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--sleep-interval").is_none());
        assert!(flag_index(&cmd, "--sleep-requests").is_none());
        assert!(flag_index(&cmd, "--limit-rate").is_none());
    }

    #[test]
    fn archive_flags_follow_enabled_and_override() {
        let mut s = base_settings();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--download-archive", "/tmp/dlp-archive/archive.txt").is_some());

        s.archive_override = true;
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--download-archive").is_none());

        s.archive_override = false;
        s.archive_enabled = false;
        s.archive_path = "  ".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(flag_index(&cmd, "--download-archive").is_none());

        s.archive_enabled = true;
        assert!(
            build_download_command(&s, &Target::Url("https://x.test/v"), false, "yt-dlp").is_err()
        );
    }

    #[test]
    fn extra_flags_are_parsed_appended_and_target_stays_last() {
        let mut s = base_settings();
        s.extra_args = "--geo-bypass --no-mtime --parse-metadata 'title:%(title)s'".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        let geo = flag_index(&cmd, "--geo-bypass").expect("geo-bypass present");
        let metadata =
            pair_index(&cmd, "--parse-metadata", "title:%(title)s").expect("quoted flag kept");
        assert!(flag_index(&cmd, "--no-mtime").is_some());
        let archive =
            pair_index(&cmd, "--download-archive", "/tmp/dlp-archive/archive.txt").unwrap();
        let dashdash = cmd.len() - 2;
        assert!(archive < geo && geo < metadata && metadata < dashdash);
        assert_eq!(cmd[dashdash], "--");
        assert_eq!(cmd[dashdash + 1], "https://x.test/v");

        // Literal shell metacharacters survive without shell interpretation.
        s.extra_args = "--add-header 'X-Test: a;b' --paths \"home:/tmp/a b\"".to_string();
        let cmd = build(&s, Target::Url("https://x.test/v"), false);
        assert!(pair_index(&cmd, "--add-header", "X-Test: a;b").is_some());
        assert!(pair_index(&cmd, "--paths", "home:/tmp/a b").is_some());

        s.extra_args = "--broken 'unterminated".to_string();
        assert!(
            build_download_command(&s, &Target::Url("https://x.test/v"), false, "yt-dlp").is_err()
        );

        // A copy-paste rendering of the argv is readable and safe.
        s.extra_args.clear();
        let rendered = format_command(&build(&s, Target::Url("https://x.test/v"), false));
        assert!(rendered.starts_with("yt-dlp --ignore-config -f bestaudio/best -x"));
        assert!(rendered.ends_with("-- https://x.test/v"), "{rendered}");
    }

    #[test]
    fn targets_entry_batch_and_validation() {
        let mut s = base_settings();

        // Selected batch entries disable playlist expansion.
        let cmd = build(
            &s,
            Target::Entry {
                url: "https://x.test/watch?v=abc",
                index: None,
            },
            true,
        );
        let n = cmd.len();
        assert_eq!(
            &cmd[n - 3..],
            &["--no-playlist", "--", "https://x.test/watch?v=abc"]
        );
        assert!(pair_index(&cmd, "-o", DEFAULT_TEMPLATE_BATCH).is_some());
        // Without an index no metadata injection is added.
        assert!(pair_index(&cmd, "--parse-metadata", "7:playlist_index").is_none());

        // With a scan position the batch template's playlist_index is populated
        // even though the entry is fetched with --no-playlist.
        let cmd = build(
            &s,
            Target::Entry {
                url: "https://x.test/watch?v=abc",
                index: Some(7),
            },
            true,
        );
        let n = cmd.len();
        assert_eq!(
            &cmd[n - 3..],
            &["--no-playlist", "--", "https://x.test/watch?v=abc"]
        );
        assert!(pair_index(&cmd, "--parse-metadata", "7:playlist_index").is_some());
        // The default batch template downloads every entry as a separate song
        // directly under the uploader folder — no album/playlist grouping and
        // no NA path components for individual videos.
        assert_eq!(DEFAULT_TEMPLATE_BATCH, "%(uploader)s/%(title)s.%(ext)s");
        assert_eq!(DEFAULT_TEMPLATE_BATCH, DEFAULT_TEMPLATE_SINGLE);
        assert!(!DEFAULT_TEMPLATE_BATCH.contains("album"));
        assert!(!DEFAULT_TEMPLATE_BATCH.contains("playlist"));
        assert!(!DEFAULT_TEMPLATE_BATCH.contains("track_number"));

        // Batch files are passed through -a (with ~ expansion).
        let cmd = build(&s, Target::BatchFile("~/list.txt"), true);
        let n = cmd.len();
        assert_eq!(cmd[n - 2], "-a");
        let expected = expand_tilde("~/list.txt").to_string_lossy().into_owned();
        assert_eq!(cmd[n - 1], expected);
        assert!(!cmd.iter().any(|a| a == "--"));
        assert!(pair_index(&cmd, "-o", DEFAULT_TEMPLATE_BATCH).is_some());

        assert!(build_download_command(&s, &Target::Url("   "), false, "yt-dlp").is_err());
        assert!(build_download_command(
            &s,
            &Target::Entry {
                url: "",
                index: None
            },
            false,
            "yt-dlp"
        )
        .is_err());
        assert!(build_download_command(&s, &Target::BatchFile("  "), false, "yt-dlp").is_err());
        s.output_dir = "  ".to_string();
        assert!(
            build_download_command(&s, &Target::Url("https://x.test/v"), false, "yt-dlp").is_err()
        );
    }

    #[test]
    fn scan_command_uses_flat_playlist_dump_single_json() {
        let mut s = base_settings();
        s.cookies_from_browser = "chromium".to_string();
        s.proxy = "http://127.0.0.1:8080".to_string();
        s.extra_args = "--playlist-end 50".to_string();
        let cmd = build_scan_command(
            &s,
            &Target::Url("https://x.test/playlist?list=PL1"),
            "yt-dlp",
        )
        .expect("scan command");
        assert_eq!(cmd[0], "yt-dlp");
        assert_eq!(cmd[1], "--ignore-config");
        assert!(flag_index(&cmd, "--flat-playlist").is_some());
        assert!(flag_index(&cmd, "--dump-single-json").is_some());
        assert!(flag_index(&cmd, "--no-warnings").is_some());
        assert!(pair_index(&cmd, "--color", "never").is_some());
        assert!(pair_index(&cmd, "--cookies-from-browser", "chromium").is_some());
        assert!(pair_index(&cmd, "--proxy", "http://127.0.0.1:8080").is_some());
        assert!(pair_index(&cmd, "--playlist-end", "50").is_some());
        // Scan commands must not create files or carry download-only flags.
        for absent in [
            "-P",
            "-o",
            "-x",
            "--download-archive",
            "--progress-template",
        ] {
            assert!(flag_index(&cmd, absent).is_none(), "unexpected {absent}");
        }
        let n = cmd.len();
        assert_eq!(&cmd[n - 2..], &["--", "https://x.test/playlist?list=PL1"]);

        let cmd = build_scan_command(&s, &Target::BatchFile("/tmp/list.txt"), "yt-dlp").unwrap();
        let n = cmd.len();
        assert_eq!(&cmd[n - 2..], &["-a", "/tmp/list.txt"]);
    }

    #[test]
    fn prepare_paths_creates_output_and_archive_dirs_and_checks_inputs() {
        let root = std::env::temp_dir().join(format!(
            "dlp-tui-prepare-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let mut s = base_settings();
        s.output_dir = root.join("out").to_string_lossy().into_owned();
        s.archive_path = root.join("data/archive.txt").to_string_lossy().into_owned();
        prepare_paths(&s, &Target::Url("https://x.test/v")).unwrap();
        assert!(root.join("out").is_dir());
        assert!(root.join("data").is_dir());

        // Archive override / disabled means no archive directory is needed.
        let root2 = root.join("override");
        s.output_dir = root2.join("out").to_string_lossy().into_owned();
        s.archive_path = root2
            .join("data/archive.txt")
            .to_string_lossy()
            .into_owned();
        s.archive_override = true;
        prepare_paths(&s, &Target::Url("https://x.test/v")).unwrap();
        assert!(root2.join("out").is_dir());
        assert!(!root2.join("data").exists());

        // A missing batch file is reported before touching the filesystem.
        let missing = root.join("nope.txt");
        let err = prepare_paths(&s, &Target::BatchFile(&missing.to_string_lossy())).unwrap_err();
        assert!(err.contains("Batch file not found"), "{err}");

        // A missing cookies file is rejected when set.
        s.cookies_file = root
            .join("missing-cookies.txt")
            .to_string_lossy()
            .into_owned();
        let err = prepare_paths(&s, &Target::Url("https://x.test/v")).unwrap_err();
        assert!(err.contains("Cookies file not found"), "{err}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_extra_args_handles_quotes_and_rejects_unbalanced() {
        assert_eq!(parse_extra_args(""), Ok(Vec::new()));
        assert_eq!(
            parse_extra_args("  --a   --b 'c d'  ").unwrap(),
            vec!["--a", "--b", "c d"]
        );
        assert_eq!(parse_extra_args("--x=\"a b\"").unwrap(), vec!["--x=a b"]);
        assert!(parse_extra_args("--x 'oops").is_err());
    }

    // -----------------------------------------------------------------
    // Scan JSON parsing
    // -----------------------------------------------------------------

    #[test]
    fn parse_single_video_json_with_formats() {
        let json = r#"{
            "id": "abc123",
            "title": "Test Video",
            "uploader": "Uploader",
            "webpage_url": "https://example.com/watch?v=abc123",
            "formats": [
                {"format_id": "251", "ext": "webm", "resolution": "audio only", "vcodec": "none", "acodec": "opus", "abr": 160.0, "filesize": 1234567, "format_note": "medium"},
                {"format_id": 137, "ext": "mp4", "width": 1920, "height": 1080, "fps": 30, "vcodec": "avc1.640028", "acodec": "none", "tbr": 4500.5, "filesize_approx": 99999999, "format_note": "1080p"},
                {"ext": "mp4"},
                {"format_id": "18", "ext": "mp4", "resolution": "640x360", "vcodec": "avc1", "acodec": "mp4a"}
            ]
        }"#;
        let result = parse_scan_output(
            json,
            &ScanSource::SingleUrl("https://example.com/watch?v=abc123".into()),
        )
        .unwrap();
        assert!(!result.is_collection);
        assert_eq!(result.title, "Test Video");
        assert_eq!(result.uploader, "Uploader");
        assert_eq!(
            result.webpage_url.as_deref(),
            Some("https://example.com/watch?v=abc123")
        );
        assert_eq!(
            result.formats.len(),
            3,
            "format without format_id is skipped"
        );
        let audio = &result.formats[0];
        assert_eq!(audio.format_id, "251");
        assert_eq!(audio.ext, "webm");
        assert_eq!(audio.resolution_label(), "audio only");
        assert!(audio.has_audio() && !audio.has_video());
        assert_eq!(audio.abr, Some(160.0));
        assert_eq!(audio.filesize, Some(1234567));
        assert_eq!(audio.format_note, "medium");
        let video = &result.formats[1];
        assert_eq!(video.format_id, "137");
        assert_eq!(video.resolution_label(), "1920x1080");
        assert!(video.has_video() && !video.has_audio());
        assert_eq!(video.fps, Some(30.0));
        assert_eq!(video.tbr, Some(4500.5));
        assert_eq!(video.filesize, Some(99999999));
        assert_eq!(video.codecs_label(), "avc1.640028 / -");
        let both = &result.formats[2];
        assert!(both.has_video() && both.has_audio());
        assert_eq!(both.width, None);
        assert_eq!(both.resolution_label(), "640x360");
    }

    #[test]
    fn parse_playlist_json_handles_flat_entries() {
        let json = r#"{
            "id": "PL1",
            "title": "My Playlist",
            "uploader": "Channel Name",
            "webpage_url": "https://www.youtube.com/playlist?list=PL1",
            "entries": [
                {"id": "vid1", "title": "First", "url": "https://www.youtube.com/watch?v=vid1", "duration": 212.5, "availability": "public"},
                null,
                {"id": "vid2", "title": "Second", "ie_key": "Youtube", "url": "vid2", "duration": 60},
                {"id": 3, "url": "/watch?v=rel3", "uploader": "Someone Else"}
            ]
        }"#;
        let result = parse_scan_output(
            json,
            &ScanSource::SingleUrl("https://www.youtube.com/playlist?list=PL1".into()),
        )
        .unwrap();
        assert!(result.is_collection);
        assert_eq!(result.title, "My Playlist");
        assert_eq!(result.uploader, "Channel Name");
        assert_eq!(result.entries.len(), 3);
        let e1 = &result.entries[0];
        assert_eq!(e1.index, 1);
        assert_eq!(e1.id, "vid1");
        assert_eq!(e1.title, "First");
        assert_eq!(e1.uploader, "Channel Name");
        assert_eq!(e1.url, "https://www.youtube.com/watch?v=vid1");
        assert_eq!(e1.duration, Some(212.5));
        assert_eq!(e1.availability, "public");
        assert!(!e1.selected);

        let e2 = &result.entries[1];
        assert_eq!(e2.index, 2);
        assert_eq!(e2.url, "https://www.youtube.com/watch?v=vid2");
        assert_eq!(e2.availability, "unknown");
        assert_eq!(e2.duration_label(), "1:00");

        let e3 = &result.entries[2];
        assert_eq!(e3.index, 3);
        assert_eq!(e3.id, "3");
        assert_eq!(e3.title, "3");
        assert_eq!(e3.uploader, "Someone Else");
        assert_eq!(e3.url, "https://www.youtube.com/watch?v=rel3");
    }

    #[test]
    fn parse_nested_channel_tabs_flattens_media_and_dedupes() {
        let json = r#"{
            "id": "@channel",
            "title": "Channel",
            "uploader": "Channel",
            "webpage_url": "https://music.youtube.com/@channel",
            "availability": "public",
            "entries": [
                {
                    "_type": "playlist",
                    "title": "Channel - Videos",
                    "webpage_url": "https://www.youtube.com/@channel/videos",
                    "availability": "public",
                    "entries": [
                        {"id": "v1", "title": "First", "url": "https://www.youtube.com/watch?v=v1"},
                        {"id": "v2", "title": "Second", "url": "https://www.youtube.com/watch?v=v2"}
                    ]
                },
                {
                    "_type": "playlist",
                    "title": "Channel - Shorts",
                    "webpage_url": "https://www.youtube.com/@channel/shorts",
                    "availability": "public",
                    "entries": [
                        {"id": "v2", "title": "Duplicate", "url": "https://www.youtube.com/watch?v=v2"},
                        {"id": "s1", "title": "Short", "url": "https://www.youtube.com/shorts/s1"}
                    ]
                },
                {"_type": "playlist", "title": "Channel - Empty", "entries": []}
            ]
        }"#;
        let result = parse_scan_output(
            json,
            &ScanSource::SingleUrl("https://music.youtube.com/@channel".into()),
        )
        .unwrap();
        assert!(result.is_collection);
        assert_eq!(result.title, "Channel");
        assert_eq!(result.entries.len(), 3);
        assert_eq!(
            result
                .entries
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            vec!["v1", "v2", "s1"]
        );
        assert_eq!(
            result.entries.iter().map(|e| e.index).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!(result.entries.iter().all(|e| e.uploader == "Channel"));
        assert!(result.entries.iter().all(|e| e.availability == "public"));
        assert_eq!(result.entries[2].title, "Short");
        assert_eq!(result.entries[2].url, "https://www.youtube.com/shorts/s1");
    }

    #[test]
    fn parse_batch_file_output_concatenated_json_documents() {
        // Two single videos separated by whitespace/newlines (as yt-dlp emits).
        let stdout = concat!(
            "{\"id\":\"a\",\"title\":\"Alpha\",\"webpage_url\":\"https://x.test/a\",\"formats\":[{\"format_id\":\"1\"}]}\n",
            "{\"id\":\"b\",\"title\":\"Beta\",\"webpage_url\":\"https://x.test/b\",\"formats\":[{\"format_id\":\"1\"}]}\n"
        );
        let result = parse_scan_output(stdout, &ScanSource::BatchFile).unwrap();
        assert!(result.is_collection);
        assert_eq!(result.entries.len(), 2);
        assert_eq!(result.title, "Batch (2 entries)");
        assert_eq!(result.entries[0].index, 1);
        assert_eq!(result.entries[0].title, "Alpha");
        assert_eq!(result.entries[0].url, "https://x.test/a");
        assert_eq!(result.entries[1].index, 2);
        assert_eq!(result.entries[1].title, "Beta");

        // A playlist document followed by a single video document.
        let stdout = concat!(
            "{\"title\":\"Mix\",\"webpage_url\":\"https://x.test/list\",\"entries\":[",
            "{\"id\":\"p1\",\"title\":\"One\",\"url\":\"https://x.test/p1\"},",
            "{\"id\":\"p2\",\"title\":\"Two\",\"url\":\"https://x.test/p2\"}]}\n",
            "{\"id\":\"s1\",\"title\":\"Solo\",\"url\":\"https://x.test/s1\"}\n"
        );
        let result = parse_scan_output(stdout, &ScanSource::BatchFile).unwrap();
        assert!(result.is_collection);
        assert_eq!(result.title, "Mix");
        assert_eq!(result.entries.len(), 3);
        assert_eq!(
            result.entries.iter().map(|e| e.index).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(result.entries[2].title, "Solo");
        assert_eq!(result.entries[2].url, "https://x.test/s1");
    }

    #[test]
    fn parse_scan_output_reports_unusable_shapes() {
        assert!(parse_scan_output("", &ScanSource::BatchFile).is_err());
        assert!(parse_scan_output("not json at all", &ScanSource::BatchFile).is_err());
        assert!(parse_scan_output("{broken", &ScanSource::BatchFile).is_err());
        assert!(parse_scan_output(
            "{\"title\":\"No formats\"}",
            &ScanSource::SingleUrl("u".into())
        )
        .is_err());
        let empty_playlist = r#"{"title":"Empty","entries":[null, null]}"#;
        let err =
            parse_scan_output(empty_playlist, &ScanSource::SingleUrl("u".into())).unwrap_err();
        assert!(err.contains("No downloadable entries"), "{err}");
        // A batch file whose JSON documents contain only unusable data errors too.
        assert!(parse_scan_output("{\"unrelated\": true}", &ScanSource::BatchFile).is_err());
    }

    // -----------------------------------------------------------------
    // Progress and stage parsing
    // -----------------------------------------------------------------

    #[test]
    fn parses_progress_marker_line() {
        let line = "DLP_PROGRESS|downloading|524288|1048576|NA|131072.0|4|NA|NA";
        let p = parse_progress_line(line).expect("progress marker");
        assert_eq!(p.stage, "Downloading");
        assert_eq!(p.downloaded_bytes, Some(524288));
        assert_eq!(p.total_bytes, Some(1048576));
        assert_eq!(p.speed_bps, Some(131072.0));
        assert_eq!(p.eta_secs, Some(4));
        assert_eq!(p.percent, Some(50.0));
        assert!(!p.stage.is_empty());
    }

    #[test]
    fn progress_uses_estimates_fragments_finished_and_error_statuses() {
        // total_bytes missing → total_bytes_estimate is used.
        let p = parse_progress_line("prefix text DLP_PROGRESS|downloading|50|NA|200|NA|NA|NA|NA")
            .unwrap();
        assert_eq!(p.total_bytes, Some(200));
        assert_eq!(p.percent, Some(25.0));
        assert_eq!(p.speed_bps, None);
        assert_eq!(p.eta_secs, None);

        // No byte totals → fragment progress is used.
        let p = parse_progress_line("DLP_PROGRESS|downloading|NA|NA|NA|NA|NA|3|12").unwrap();
        assert_eq!(p.percent, Some(25.0));
        assert_eq!(p.fragment_index, Some(3));
        assert_eq!(p.fragment_count, Some(12));

        let p = parse_progress_line("DLP_PROGRESS|finished|200|200|NA|NA|NA|NA|NA").unwrap();
        assert_eq!(p.percent, Some(100.0));
        assert_eq!(p.stage, "Download finished");

        let p = parse_progress_line("DLP_PROGRESS|error|NA|NA|NA|NA|NA|NA|NA").unwrap();
        assert_eq!(p.stage, "Download error");
        assert_eq!(p.percent, None);

        // Completely empty fields is still a valid (empty) progress event.
        let p = parse_progress_line("DLP_PROGRESS||||||||").unwrap();
        assert_eq!(p.stage, "Downloading");
        assert_eq!(p.percent, None);

        // Fractions and whitespace are tolerated.
        let p =
            parse_progress_line("DLP_PROGRESS|downloading| 25.0 | 100.0 | NA | NA | NA | NA | NA ")
                .unwrap();
        assert_eq!(p.downloaded_bytes, Some(25));
        assert_eq!(p.total_bytes, Some(100));
        assert_eq!(p.percent, Some(25.0));

        // Ordinary output is not progress, even when it mentions the word.
        assert!(parse_progress_line("[download] Destination: file.webm").is_none());
        assert!(parse_progress_line("   ").is_none());
    }

    #[test]
    fn detects_postprocessing_stages_from_banners() {
        assert_eq!(
            detect_stage("[ExtractAudio] Destination: x.opus"),
            Some("Extracting audio")
        );
        assert_eq!(
            detect_stage("  [Merger] Merging formats into \"x.mkv\""),
            Some("Merging formats")
        );
        assert_eq!(
            detect_stage("[Metadata] Adding metadata to \"x.opus\""),
            Some("Embedding metadata")
        );
        assert_eq!(
            detect_stage("[EmbedThumbnail] ffmpeg: ..."),
            Some("Embedding thumbnail")
        );
        assert_eq!(
            detect_stage("[ThumbnailsConvertor] Converting thumbnail"),
            Some("Converting thumbnail")
        );
        assert_eq!(
            detect_stage("[SponsorBlock] Fetching SponsorBlock segments"),
            Some("SponsorBlock")
        );
        assert_eq!(
            detect_stage("[ModifyChapters] Removing ..."),
            Some("Removing sponsor segments")
        );
        assert_eq!(
            detect_stage("[SplitChapters] Splitting ..."),
            Some("Splitting chapters")
        );
        assert_eq!(
            detect_stage("[VideoRemuxer] Remuxing video"),
            Some("Remuxing video")
        );
        assert_eq!(
            detect_stage("[download] Destination: song.webm"),
            Some("Downloading")
        );
        assert_eq!(detect_stage("[youtube] Extracting URL"), None);
        assert_eq!(detect_stage("plain line"), None);
    }

    // -----------------------------------------------------------------
    // Async job execution
    // -----------------------------------------------------------------

    #[tokio::test]
    async fn run_job_streams_output_progress_and_completion() {
        let script = "printf 'first line\\nDLP_PROGRESS|downloading|100|200|NA|50|2|NA|NA\\nDLP_FILE|youtube|abc123|/tmp/song.mp3\\nsecond line\\n'";
        let command = vec!["sh".to_string(), "-c".to_string(), script.to_string()];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        let handle = tokio::spawn(run_job(7, command, tx, cancel_rx));

        let mut started = false;
        let mut stdout_lines = Vec::new();
        let mut progress: Option<Progress> = None;
        let mut archive_file: Option<(String, String)> = None;
        let mut finished = None;
        while let Some(event) = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("job events arrive")
        {
            match event {
                AppEvent::JobStarted { job_id, .. } => {
                    assert_eq!(job_id, 7);
                    started = true;
                }
                AppEvent::JobOutput {
                    job_id,
                    stream,
                    text,
                } => {
                    assert_eq!(job_id, 7);
                    if stream == LogStream::Stdout {
                        stdout_lines.push(text);
                    }
                }
                AppEvent::JobProgress {
                    job_id,
                    progress: p,
                } => {
                    assert_eq!(job_id, 7);
                    progress = Some(p);
                }
                AppEvent::ArchiveFile { job_id, key, path } => {
                    assert_eq!(job_id, 7);
                    archive_file = Some((key, path));
                }
                AppEvent::JobFinished { job_id, outcome } => {
                    assert_eq!(job_id, 7);
                    finished = Some(outcome);
                    break;
                }
                _ => {}
            }
        }
        handle.await.unwrap();
        assert!(started);
        assert_eq!(stdout_lines, vec!["first line", "second line"]);
        let p = progress.expect("progress event");
        assert_eq!(p.percent, Some(50.0));
        assert_eq!(
            archive_file,
            Some(("youtube abc123".to_string(), "/tmp/song.mp3".to_string()))
        );
        assert_eq!(p.eta_secs, Some(2));
        let outcome = finished.expect("finished event");
        assert_eq!(outcome.status, JobStatus::Completed);
        assert_eq!(outcome.exit_code, Some(0));
        assert!(outcome.error.is_none());
    }

    #[tokio::test]
    async fn run_job_reports_failure_exit_code() {
        let command = vec![
            "sh".to_string(),
            "-c".to_string(),
            "echo boom >&2; exit 3".to_string(),
        ];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        let handle = tokio::spawn(run_job(8, command, tx, cancel_rx));
        let mut stderr = Vec::new();
        let mut outcome = None;
        while let Some(event) = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("job events arrive")
        {
            match event {
                AppEvent::JobOutput {
                    stream: LogStream::Stderr,
                    text,
                    ..
                } => stderr.push(text),
                AppEvent::JobFinished { outcome: o, .. } => {
                    outcome = Some(o);
                    break;
                }
                _ => {}
            }
        }
        handle.await.unwrap();
        let outcome = outcome.expect("finished");
        assert_eq!(outcome.status, JobStatus::Failed);
        assert_eq!(outcome.exit_code, Some(3));
        assert!(outcome.error.unwrap().contains("exit code 3"));
        assert!(stderr.iter().any(|l| l.contains("boom")));
    }

    #[tokio::test]
    async fn run_job_reports_missing_binary_without_panicking() {
        let command = vec!["/definitely/not/a/real/binary-dlp".to_string()];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        run_job(9, command, tx, cancel_rx).await;
        let mut outcome = None;
        while let Ok(event) = rx.try_recv() {
            if let AppEvent::JobFinished { outcome: o, .. } = event {
                outcome = Some(o);
            }
        }
        let outcome = outcome.expect("failure reported");
        assert_eq!(outcome.status, JobStatus::Failed);
        assert!(outcome.error.unwrap().contains("Could not start"));
    }

    #[tokio::test]
    async fn cancel_terminates_the_whole_process_group() {
        let script = "sleep 30 & echo $! > \"$1\"; wait";
        let pid_file =
            std::env::temp_dir().join(format!("dlp-tui-child-{}.pid", std::process::id()));
        let _ = std::fs::remove_file(&pid_file);
        let command = vec![
            "sh".to_string(),
            "-c".to_string(),
            script.to_string(),
            "sh".to_string(),
            pid_file.to_string_lossy().into_owned(),
        ];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        let handle = tokio::spawn(run_job(10, command, tx, cancel_rx));

        // Wait until the job is running, then give the shell a moment to start sleep.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match rx.recv().await {
                    Some(AppEvent::JobStarted { .. }) => break,
                    Some(_) => continue,
                    None => panic!("channel closed before start"),
                }
            }
        })
        .await
        .expect("job starts");

        let started = std::time::Instant::now();
        cancel_tx.send(()).unwrap();
        let mut outcome = None;
        while let Some(event) = tokio::time::timeout(Duration::from_secs(8), rx.recv())
            .await
            .expect("cancellation completes promptly")
        {
            if let AppEvent::JobFinished { outcome: o, .. } = event {
                outcome = Some(o);
                break;
            }
        }
        handle.await.unwrap();
        let outcome = outcome.expect("finished after cancel");
        assert_eq!(outcome.status, JobStatus::Cancelled);
        assert!(
            started.elapsed() < Duration::from_secs(7),
            "took {:?}",
            started.elapsed()
        );

        // If the helper wrote its PID, confirm the grandchild is gone too.
        if let Ok(text) = std::fs::read_to_string(&pid_file) {
            if let Ok(child_pid) = text.trim().parse::<i32>() {
                // Poll briefly: the kernel may take a moment to reap the zombie.
                let mut alive = true;
                for _ in 0..20 {
                    let exists = unsafe { libc::kill(child_pid, 0) } == 0;
                    if !exists {
                        alive = false;
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                assert!(!alive, "grandchild sleep {child_pid} survived cancellation");
            }
        }
        let _ = std::fs::remove_file(&pid_file);
    }
    #[test]
    fn user_bin_is_prepended_to_path_when_absent() {
        let dir = Path::new("/home/user/.local/bin");
        let current = std::ffi::OsStr::new("/usr/bin:/bin");
        let updated = prepend_path_dir(dir, current).expect("path changes");
        let paths: Vec<PathBuf> = std::env::split_paths(&updated).collect();
        assert_eq!(paths[0], dir);
        assert_eq!(paths[1], PathBuf::from("/usr/bin"));
        // Already present (even later in PATH) is left untouched.
        let already = std::ffi::OsStr::new("/usr/bin:/home/user/.local/bin");
        assert!(prepend_path_dir(dir, already).is_none());
    }
}
