//! Persistent configuration and named presets.
//!
//! Defaults live in `~/.config/dlp-tui/config.toml` (via `dirs::config_dir()`),
//! with the download archive under the XDG data directory
//! (`~/.local/share/dlp-tui/archive.txt`).

use crate::types::{AudioFormat, Container, DownloadMode, ResolutionCap, SponsorMode};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_DIR: &str = "dlp-tui";
pub const DEFAULT_TEMPLATE_SINGLE: &str = "%(uploader)s/%(title)s.%(ext)s";
/// Songs are downloaded as separate files, never grouped into album folders:
/// every channel/playlist entry lands directly under the uploader folder.
pub const DEFAULT_TEMPLATE_BATCH: &str = "%(uploader)s/%(title)s.%(ext)s";
/// Earlier defaults. The first printed literal `NA` path components for
/// individual videos; the second grouped every entry into an `Uploader/Singles`
/// album-style folder with track numbers. Configs still carrying either exact
/// template are upgraded on load/sanitize.
pub const LEGACY_TEMPLATE_BATCHES: [&str; 2] = [
    "%(album_artist,uploader)s/%(album,playlist_title)s/%(playlist_index,track_number)02d - %(title)s.%(ext)s",
    "%(album_artist,uploader)s/%(album,playlist_title|Singles)s/%(playlist_index,track_number|0)02d - %(title)s.%(ext)s",
];
pub const DEFAULT_QUALITY: &str = "0";
pub const DEFAULT_SUB_LANGS: &str = "en";
pub const DEFAULT_SPONSOR_CATEGORIES: &str = "sponsor,selfpromo,interaction";

fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// `~/.config/dlp-tui/config.toml` (or the platform equivalent).
pub fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| home_dir().join(".config"))
        .join(APP_DIR)
        .join("config.toml")
}

/// XDG data directory for the archive file.
pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| home_dir().join(".local").join("share"))
        .join(APP_DIR)
}

pub fn default_archive_path() -> String {
    data_dir()
        .join("archive.txt")
        .to_string_lossy()
        .into_owned()
}

/// Audio-first default: `~/Music/dlp-tui` (falling back to the home directory).
pub fn default_download_dir() -> String {
    let base = dirs::audio_dir()
        .or_else(dirs::download_dir)
        .unwrap_or_else(home_dir);
    base.join(APP_DIR).to_string_lossy().into_owned()
}

/// Every yt-dlp option the TUI knows how to assemble.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // Appearance
    /// Palette name (`auto` default adapts to the terminal background;
    /// `caucasus` (dark) and `caucasus-light` are fixed)
    /// or a custom palette file path. Restart to apply changes.
    pub theme: String,
    /// Optional palette file; when non-empty it overrides `theme`.
    pub theme_file: String,

    // Mode and audio extraction
    pub mode: DownloadMode,
    pub audio_format: AudioFormat,
    pub audio_quality: String,
    pub embed_metadata: bool,
    pub embed_thumbnail: bool,
    pub convert_thumbnails_jpg: bool,

    // Output
    pub output_dir: String,
    /// Empty means "pick `template_single` or `template_batch` automatically".
    pub output_template: String,
    pub template_single: String,
    pub template_batch: String,

    // Archive and queueing
    pub archive_enabled: bool,
    pub archive_path: String,
    /// Ignore existing archive records for this run (omit `--download-archive`).
    pub archive_override: bool,
    pub concurrency: u8,
    pub retries: u32,
    pub sleep_interval: f64,
    pub sleep_requests: f64,
    pub limit_rate: String,

    // Auth and network
    pub cookies_from_browser: String,
    pub cookies_file: String,
    pub proxy: String,

    // Subtitles
    pub subtitle_enabled: bool,
    pub subtitle_auto: bool,
    pub subtitle_languages: String,
    pub subtitle_embed: bool,

    // Post-processing and sidecar files
    pub sponsorblock_enabled: bool,
    pub sponsorblock_mode: SponsorMode,
    pub sponsorblock_categories: String,
    pub split_chapters: bool,
    pub write_thumbnail: bool,
    pub write_info_json: bool,

    // Video format selection (populated by the format inspector or Options)
    pub resolution_cap: ResolutionCap,
    pub container: Container,
    pub video_format_id: String,
    pub audio_format_id: String,

    /// Raw flags appended to generated commands; parsed with shell-word rules.
    pub extra_args: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "auto".to_string(),
            theme_file: String::new(),
            mode: DownloadMode::Audio,
            audio_format: AudioFormat::Opus,
            audio_quality: DEFAULT_QUALITY.to_string(),
            embed_metadata: true,
            embed_thumbnail: true,
            convert_thumbnails_jpg: true,
            output_dir: default_download_dir(),
            output_template: String::new(),
            template_single: DEFAULT_TEMPLATE_SINGLE.to_string(),
            template_batch: DEFAULT_TEMPLATE_BATCH.to_string(),
            archive_enabled: true,
            archive_path: default_archive_path(),
            archive_override: false,
            concurrency: 2,
            retries: 10,
            sleep_interval: 0.0,
            sleep_requests: 0.0,
            limit_rate: String::new(),
            cookies_from_browser: String::new(),
            cookies_file: String::new(),
            proxy: String::new(),
            subtitle_enabled: false,
            subtitle_auto: false,
            subtitle_languages: DEFAULT_SUB_LANGS.to_string(),
            subtitle_embed: false,
            sponsorblock_enabled: false,
            sponsorblock_mode: SponsorMode::Remove,
            sponsorblock_categories: DEFAULT_SPONSOR_CATEGORIES.to_string(),
            split_chapters: false,
            write_thumbnail: false,
            write_info_json: false,
            resolution_cap: ResolutionCap::Best,
            container: Container::Auto,
            video_format_id: String::new(),
            audio_format_id: String::new(),
            extra_args: String::new(),
        }
    }
}

impl Settings {
    /// Clamp or repair values that could make yt-dlp fail or misbehave.
    pub fn sanitize(&mut self) {
        self.theme = self.theme.trim().to_string();
        if self.theme.is_empty() {
            self.theme = "auto".to_string();
        }
        // The former generic dark/light themes were removed; migrate their
        // names to the Caucasus dark/light palettes that fill those roles.
        match self.theme.to_ascii_lowercase().as_str() {
            "dark" | "caucasus-dark" | "caucasus slopes dark" | "caucasus-slopes-dark" => {
                self.theme = "caucasus".to_string();
            }
            "light" | "caucasus light" | "caucasus slopes light" | "caucasus-slopes-light" => {
                self.theme = "caucasus-light".to_string();
            }
            "universal" | "high-contrast" | "high contrast" => {
                self.theme = "auto".to_string();
            }
            _ => {}
        }
        self.theme_file = self.theme_file.trim().to_string();
        self.concurrency = self.concurrency.clamp(1, 4);
        self.retries = self.retries.min(100);
        if !self.sleep_interval.is_finite() || self.sleep_interval < 0.0 {
            self.sleep_interval = 0.0;
        }
        if !self.sleep_requests.is_finite() || self.sleep_requests < 0.0 {
            self.sleep_requests = 0.0;
        }
        self.sleep_interval = self.sleep_interval.min(600.0);
        self.sleep_requests = self.sleep_requests.min(600.0);
        if !is_valid_audio_quality(&self.audio_quality) {
            self.audio_quality = DEFAULT_QUALITY.to_string();
        }
        if self.output_dir.trim().is_empty() {
            self.output_dir = default_download_dir();
        }
        if self.archive_path.trim().is_empty() {
            self.archive_path = default_archive_path();
        }
        if self.template_single.trim().is_empty() {
            self.template_single = DEFAULT_TEMPLATE_SINGLE.to_string();
        }
        let batch_template = self.template_batch.trim();
        if batch_template.is_empty() || LEGACY_TEMPLATE_BATCHES.contains(&batch_template) {
            self.template_batch = DEFAULT_TEMPLATE_BATCH.to_string();
        }
        if self.subtitle_languages.trim().is_empty() {
            self.subtitle_languages = DEFAULT_SUB_LANGS.to_string();
        }
        if self.sponsorblock_categories.trim().is_empty() {
            self.sponsorblock_categories = DEFAULT_SPONSOR_CATEGORIES.to_string();
        }
        self.limit_rate = self.limit_rate.trim().to_string();
        self.cookies_from_browser = self.cookies_from_browser.trim().to_string();
        self.cookies_file = self.cookies_file.trim().to_string();
        self.proxy = self.proxy.trim().to_string();
        self.video_format_id = self.video_format_id.trim().to_string();
        self.audio_format_id = self.audio_format_id.trim().to_string();
    }

    /// Template actually passed to `-o`: custom override, otherwise smart default.
    pub fn effective_template(&self, is_batch: bool) -> &str {
        let custom = self.output_template.trim();
        if !custom.is_empty() {
            return custom;
        }
        if is_batch {
            &self.template_batch
        } else {
            &self.template_single
        }
    }

    /// Archive is passed to yt-dlp only when enabled and not overridden.
    pub fn archive_active(&self) -> bool {
        self.archive_enabled && !self.archive_override
    }
}

/// Top-level config file: settings at the root, presets under `[presets.<name>]`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(flatten)]
    pub settings: Settings,
    #[serde(default)]
    pub presets: BTreeMap<String, Settings>,
}

/// Quality accepts VBR levels 0–10 or a CBR bitrate such as `128K` / `320k`.
pub fn is_valid_audio_quality(value: &str) -> bool {
    let v = value.trim();
    if v.is_empty() {
        return false;
    }
    if v.chars().all(|c| c.is_ascii_digit()) {
        return matches!(v.parse::<u8>(), Ok(n) if n <= 10);
    }
    let bytes = v.as_bytes();
    if bytes.len() < 2 {
        return false;
    }
    let (num, suffix) = v.split_at(v.len() - 1);
    if !matches!(suffix, "k" | "K" | "m" | "M") {
        return false;
    }
    match num.parse::<u32>() {
        Ok(n) => n > 0 && n <= 1024,
        Err(_) => false,
    }
}

/// Expand a leading `~` using the user's home directory.
pub fn expand_tilde(input: &str) -> PathBuf {
    let raw = input.trim();
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(raw)
}

/// Load config. A broken file is left untouched and defaults are returned with a warning.
pub fn load() -> (Config, Option<String>) {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(mut cfg) => {
                cfg.settings.sanitize();
                for preset in cfg.presets.values_mut() {
                    preset.sanitize();
                }
                (cfg, None)
            }
            Err(err) => (
                Config::default(),
                Some(format!(
                    "Could not parse {}: {err}. Using defaults; the file was left untouched.",
                    path.display()
                )),
            ),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (Config::default(), None),
        Err(err) => (
            Config::default(),
            Some(format!(
                "Could not read {}: {err}. Using defaults.",
                path.display()
            )),
        ),
    }
}

/// Save via a temporary file and rename, creating parent directories as needed.
pub fn save(config: &Config) -> Result<PathBuf> {
    let path = config_path();
    save_to(&path, config)?;
    Ok(path)
}

fn save_to(path: &Path, config: &Config) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating config directory {}", parent.display()))?;
    }
    let mut clean = config.clone();
    clean.settings.sanitize();
    for preset in clean.presets.values_mut() {
        preset.sanitize();
    }
    let text = toml::to_string_pretty(&clean).context("serializing config")?;
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_audio_first_and_archive_on() {
        let s = Settings::default();
        assert_eq!(s.theme, "auto");
        assert!(s.theme_file.is_empty());
        assert_eq!(s.mode, DownloadMode::Audio);
        assert_eq!(s.audio_format, AudioFormat::Opus);
        assert!(s.embed_metadata && s.embed_thumbnail && s.convert_thumbnails_jpg);
        assert!(s.archive_enabled);
        assert!(s.archive_active());
        assert_eq!(s.concurrency, 2);
        assert_eq!(s.effective_template(false), DEFAULT_TEMPLATE_SINGLE);
        assert_eq!(s.effective_template(true), DEFAULT_TEMPLATE_BATCH);
    }

    #[test]
    fn quality_validation() {
        for good in ["0", "5", "10", "128K", "192k", "1M", "96K"] {
            assert!(is_valid_audio_quality(good), "{good} should be valid");
        }
        for bad in ["", "11", "abc", "0K", "128KB", "-1", "9999K", "K"] {
            assert!(!is_valid_audio_quality(bad), "{bad} should be invalid");
        }
    }

    #[test]
    fn sanitize_repairs_bad_values() {
        let mut s = Settings {
            concurrency: 99,
            retries: 500,
            sleep_interval: f64::NAN,
            audio_quality: "nope".into(),
            output_dir: "  ".into(),
            output_template: "custom/%(title)s.%(ext)s".into(),
            ..Default::default()
        };
        s.sanitize();
        assert_eq!(s.concurrency, 4);
        assert_eq!(s.retries, 100);
        assert_eq!(s.sleep_interval, 0.0);
        assert_eq!(s.audio_quality, "0");
        assert_eq!(s.output_dir, default_download_dir());
        assert_eq!(s.effective_template(true), "custom/%(title)s.%(ext)s");
    }

    #[test]
    fn config_round_trips_with_presets() {
        let mut cfg = Config::default();
        let preset = Settings {
            audio_format: AudioFormat::Flac,
            template_single: "music/%(title)s.%(ext)s".into(),
            output_template: "custom/%(title)s.%(ext)s".into(),
            ..Default::default()
        };
        cfg.presets.insert("lossless".into(), preset);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.settings.mode, DownloadMode::Audio);
        assert_eq!(parsed.presets["lossless"].audio_format, AudioFormat::Flac);
        assert_eq!(
            parsed.presets["lossless"].template_single,
            "music/%(title)s.%(ext)s"
        );
        assert_eq!(
            parsed.presets["lossless"].output_template,
            "custom/%(title)s.%(ext)s"
        );
        // Missing fields fall back to defaults instead of failing.
        let partial: Config = toml::from_str("concurrency = 3\n").unwrap();
        assert_eq!(partial.settings.concurrency, 3);
        assert_eq!(partial.settings.audio_format, AudioFormat::Opus);
    }

    #[test]
    fn save_is_atomic_and_loadable() {
        let dir = std::env::temp_dir().join(format!("dlp-tui-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.settings.embed_thumbnail = false;
        cfg.presets.insert("p".into(), Settings::default());
        save_to(&path, &cfg).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert!(!parsed.settings.embed_thumbnail);
        assert!(parsed.presets.contains_key("p"));
        assert!(!path.with_extension("toml.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tilde_expansion() {
        assert_eq!(expand_tilde("~"), home_dir());
        assert_eq!(expand_tilde("~/x"), home_dir().join("x"));
        assert_eq!(expand_tilde("/abs/x"), PathBuf::from("/abs/x"));
    }
    #[test]
    fn defaults_download_separate_songs_not_album_folders() {
        assert_eq!(DEFAULT_TEMPLATE_BATCH, DEFAULT_TEMPLATE_SINGLE);
        assert_eq!(DEFAULT_TEMPLATE_BATCH, "%(uploader)s/%(title)s.%(ext)s");
        assert!(!DEFAULT_TEMPLATE_BATCH.contains("album"));
        assert!(!DEFAULT_TEMPLATE_BATCH.contains("playlist"));
    }

    #[test]
    fn legacy_batch_templates_are_migrated_but_custom_ones_are_kept() {
        for legacy in LEGACY_TEMPLATE_BATCHES {
            let mut s = Settings {
                template_batch: legacy.to_string(),
                ..Settings::default()
            };
            s.sanitize();
            assert_eq!(s.template_batch, DEFAULT_TEMPLATE_BATCH);
        }

        let mut custom = Settings {
            template_batch: "my/%(title)s.%(ext)s".to_string(),
            ..Settings::default()
        };
        custom.sanitize();
        assert_eq!(custom.template_batch, "my/%(title)s.%(ext)s");
    }

    #[test]
    fn theme_defaults_and_config_round_trip() {
        let mut cfg = Config::default();
        assert_eq!(cfg.settings.theme, "auto");
        cfg.settings.theme = "custom".to_string();
        cfg.settings.theme_file = "~/themes/forest.txt".to_string();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.settings.theme, "custom");
        assert_eq!(parsed.settings.theme_file, "~/themes/forest.txt");
        // Blank theme fields are repaired to defaults.
        let mut repaired = Settings {
            theme: "  ".to_string(),
            theme_file: "  ".to_string(),
            ..Settings::default()
        };
        repaired.sanitize();
        assert_eq!(repaired.theme, "auto");
        assert!(repaired.theme_file.is_empty());
        // Removed generic dark/light names migrate to the Caucasus palettes.
        let mut legacy = Settings {
            theme: "dark".to_string(),
            ..Settings::default()
        };
        legacy.sanitize();
        assert_eq!(legacy.theme, "caucasus");
        legacy.theme = "light".to_string();
        legacy.sanitize();
        assert_eq!(legacy.theme, "caucasus-light");
        // The removed universal theme migrates to automatic adaptation.
        legacy.theme = "universal".to_string();
        legacy.sanitize();
        assert_eq!(legacy.theme, "auto");
    }
}
