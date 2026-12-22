//! Self-healing download archive bookkeeping.
//!
//! yt-dlp's `--download-archive` records only `extractor id`. Once an ID is in
//! that file yt-dlp skips it forever, even if the media file was deleted, moved
//! or was originally saved to a different output directory. That made retries
//! look successful while downloading nothing.
//!
//! While downloading, every job prints a machine-readable `DLP_FILE` line with
//! the extractor, video ID and final file path. We keep that mapping in a JSON
//! sidecar next to the archive (`<archive>.files.json`) and use it to:
//!
//! * keep archive records whose recorded file still exists,
//! * drop archive records whose recorded file is gone (so the next job
//!   downloads the song again),
//! * treat legacy archive records without a file mapping as unverified and
//!   drop them once, so the next download re-checks them instead of silently
//!   skipping missing songs.
//!
//! No media files are ever deleted here — only stale archive records.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Marker printed by yt-dlp's `--print` template after a file is moved.
pub const FILE_MARKER: &str = "DLP_FILE|";

/// yt-dlp `--print` template that emits `DLP_FILE|extractor|id|filepath`.
pub const FILE_PRINT_TEMPLATE: &str = "after_move:DLP_FILE|%(extractor)s|%(id)s|%(filepath)s";

/// Sidecar with the archive-ID → final-file mapping.
pub fn index_path(archive: &Path) -> PathBuf {
    let mut name = archive.as_os_str().to_os_string();
    name.push(".files.json");
    PathBuf::from(name)
}

fn load_index(archive: &Path) -> HashMap<String, String> {
    let path = index_path(archive);
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<HashMap<String, String>>(&text).ok())
        .unwrap_or_default()
}

fn save_index(archive: &Path, index: &HashMap<String, String>) -> Result<(), String> {
    let path = index_path(archive);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| {
                format!(
                    "Cannot create archive index directory {}: {err}",
                    parent.display()
                )
            })?;
        }
    }
    let text = serde_json::to_string_pretty(index)
        .map_err(|err| format!("Cannot serialize archive index: {err}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)
        .map_err(|err| format!("Cannot write archive index {}: {err}", tmp.display()))?;
    fs::rename(&tmp, &path)
        .map_err(|err| format!("Cannot replace archive index {}: {err}", path.display()))
}

fn archive_entries(archive: &Path) -> Result<Vec<String>, String> {
    let text = match fs::read_to_string(archive) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("Cannot read archive {}: {err}", archive.display())),
    };
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect())
}

fn write_archive(archive: &Path, entries: &[String]) -> Result<(), String> {
    if let Some(parent) = archive.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| {
                format!(
                    "Cannot create archive directory {}: {err}",
                    parent.display()
                )
            })?;
        }
    }
    let mut text = String::new();
    for entry in entries {
        text.push_str(entry);
        text.push('\n');
    }
    let tmp = archive.with_extension("txt.tmp");
    fs::write(&tmp, text)
        .map_err(|err| format!("Cannot write archive {}: {err}", tmp.display()))?;
    fs::rename(&tmp, archive)
        .map_err(|err| format!("Cannot replace archive {}: {err}", archive.display()))
}

/// Record the final media path for one archive line (`"<extractor> <id>"`).
pub fn record_file(archive: &Path, key: &str, filepath: &str) -> Result<(), String> {
    let key = key.trim();
    let filepath = filepath.trim();
    if key.is_empty() || filepath.is_empty() {
        return Ok(());
    }
    let mut index = load_index(archive);
    if index.get(key).map(String::as_str) == Some(filepath) {
        return Ok(());
    }
    index.insert(key.to_string(), filepath.to_string());
    save_index(archive, &index)
}

/// Drop archive entries that are unverified (no file mapping) or whose mapped
/// file no longer exists. Returns how many archive records were removed.
///
/// Call this only while no download job is writing to the archive.
pub fn prune_stale(archive: &Path) -> Result<usize, String> {
    if !archive.exists() && !index_path(archive).exists() {
        return Ok(0);
    }
    let entries = archive_entries(archive)?;
    let total = entries.len();
    let mut index = load_index(archive);
    let mut kept = Vec::with_capacity(entries.len());
    for entry in entries {
        let keep = index
            .get(&entry)
            .map(|path| Path::new(path).is_file())
            .unwrap_or(false);
        if keep {
            kept.push(entry);
        }
    }
    let kept_set: std::collections::HashSet<&str> = kept.iter().map(String::as_str).collect();
    let before = index.len();
    index.retain(|key, _| kept_set.contains(key.as_str()));
    let mut index_changed = index.len() != before;
    if kept.len() != total {
        write_archive(archive, &kept)?;
        index_changed = true;
    }
    if index_changed {
        save_index(archive, &index)?;
    }
    Ok(total.saturating_sub(kept.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_archive(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dlp-tui-archive-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("archive.txt")
    }

    #[test]
    fn records_files_and_keeps_existing_entries() {
        let archive = temp_archive("keep");
        let dir = archive.parent().unwrap();
        let song = dir.join("song.mp3");
        fs::write(&song, b"audio").unwrap();
        fs::write(&archive, "youtube abc123\n").unwrap();

        record_file(&archive, "youtube abc123", song.to_str().unwrap()).unwrap();
        assert_eq!(prune_stale(&archive).unwrap(), 0);
        assert_eq!(fs::read_to_string(&archive).unwrap(), "youtube abc123\n");
        assert_eq!(load_index(&archive).len(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn removes_entries_whose_file_was_deleted() {
        let archive = temp_archive("missing");
        let dir = archive.parent().unwrap();
        let song = dir.join("gone.mp3");
        fs::write(&song, b"audio").unwrap();
        fs::write(&archive, "youtube abc123\nyoutube keepme\n").unwrap();
        let keep = dir.join("kept.mp3");
        fs::write(&keep, b"audio").unwrap();
        record_file(&archive, "youtube abc123", song.to_str().unwrap()).unwrap();
        record_file(&archive, "youtube keepme", keep.to_str().unwrap()).unwrap();
        fs::remove_file(&song).unwrap();

        assert_eq!(prune_stale(&archive).unwrap(), 1);
        assert_eq!(fs::read_to_string(&archive).unwrap(), "youtube keepme\n");
        assert!(!load_index(&archive).contains_key("youtube abc123"));
        assert!(load_index(&archive).contains_key("youtube keepme"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn legacy_unverified_entries_are_dropped_once() {
        let archive = temp_archive("legacy");
        let dir = archive.parent().unwrap();
        fs::write(&archive, "youtube old1\nyoutube old2\n").unwrap();
        assert_eq!(prune_stale(&archive).unwrap(), 2);
        assert_eq!(fs::read_to_string(&archive).unwrap(), "");
        // Second run has nothing left to prune.
        assert_eq!(prune_stale(&archive).unwrap(), 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_archive_is_noop() {
        let archive = temp_archive("none");
        assert_eq!(prune_stale(&archive).unwrap(), 0);
        let _ = fs::remove_dir_all(archive.parent().unwrap());
    }
}
