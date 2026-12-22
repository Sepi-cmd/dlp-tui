//! Small text/layout/path helpers shared by the UI and the command builder.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Quote one argv element for display/copy as a POSIX shell command.
pub fn shell_quote(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    let safe = arg.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
    });
    if safe {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// Join argv into a copy-pasteable shell command line.
pub fn format_command(args: &[String]) -> String {
    args.iter()
        .map(|a| shell_quote(a))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// Truncate to `max` terminal cells, appending an ellipsis when needed.
pub fn truncate_width(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if display_width(text) <= max {
        return text.to_string();
    }
    if max == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max - 1 {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Truncate then pad on the right to exactly `width` cells.
pub fn pad_right(text: &str, width: usize) -> String {
    let cut = truncate_width(text, width);
    let used = display_width(&cut);
    let mut out = cut;
    out.extend(std::iter::repeat(' ').take(width.saturating_sub(used)));
    out
}

/// Truncate then pad on the left to exactly `width` cells.
pub fn pad_left(text: &str, width: usize) -> String {
    let cut = truncate_width(text, width);
    let used = display_width(&cut);
    let mut out = String::new();
    out.extend(std::iter::repeat(' ').take(width.saturating_sub(used)));
    out.push_str(&cut);
    out
}

/// Replace tabs/control characters so log data cannot inject terminal sequences.
pub fn sanitize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\t' => out.push_str("    "),
            '\n' | '\r' => {}
            c if c.is_control() => out.push('�'),
            c => out.push(c),
        }
    }
    out
}

/// Wrap text to at most `width` display cells, preserving blank lines.
pub fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut result = Vec::new();
    for raw in text.split('\n') {
        let line = sanitize_text(raw);
        if line.is_empty() {
            result.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut used = 0usize;
        for ch in line.chars() {
            let w = UnicodeWidthChar::width(ch).unwrap_or(0);
            // A single wide glyph wider than the area: place it on its own line.
            if used > 0 && used + w > width {
                result.push(std::mem::take(&mut current));
                used = 0;
            }
            current.push(ch);
            used += w;
            if used >= width {
                result.push(std::mem::take(&mut current));
                used = 0;
            }
        }
        if !current.is_empty() {
            result.push(current);
        }
    }
    if result.is_empty() {
        result.push(String::new());
    }
    result
}

/// Heuristic used for the smart output template before metadata is fetched.
pub fn looks_like_collection_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("list=")
        || lower.contains("/playlist")
        || lower.contains("/channel/")
        || lower.contains("/albums/")
        || lower.contains("/album/")
        || lower.contains("/playlists/")
        || lower.contains("/sets/")
        || lower.contains("/c/")
        || lower.contains("/user/")
        || lower.contains("/@")
}

/// Trim and summarize the last meaningful lines of a stderr blob for error notices.
pub fn summarize_stderr(stderr: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return "no error output".to_string();
    }
    let start = lines.len().saturating_sub(max_lines);
    let mut joined = lines[start..].join(" | ");
    if joined.chars().count() > 500 {
        joined = joined.chars().take(497).collect::<String>() + "...";
    }
    joined
}

/// Parse a positive-or-zero floating point field, rejecting NaN/inf.
pub fn parse_non_negative_f64(text: &str) -> Option<f64> {
    let value = text.trim().parse::<f64>().ok()?;
    if value.is_finite() && value >= 0.0 {
        Some(value)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quoting_is_copy_paste_safe() {
        assert_eq!(shell_quote("yt-dlp"), "yt-dlp");
        assert_eq!(shell_quote("--audio-format"), "--audio-format");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(
            format_command(&[
                "yt-dlp".into(),
                "--output".into(),
                "%(title)s.%(ext)s".into()
            ]),
            "yt-dlp --output '%(title)s.%(ext)s'"
        );
    }

    #[test]
    fn width_helpers_handle_unicode() {
        assert_eq!(truncate_width("abcdef", 4), "abc…");
        assert_eq!(truncate_width("abc", 4), "abc");
        assert_eq!(pad_right("ab", 5), "ab   ");
        assert_eq!(pad_left("ab", 5), "   ab");
        assert_eq!(display_width("привет"), 6);
        assert_eq!(truncate_width("привет", 4), "при…");
    }

    #[test]
    fn wrapping_respects_width_and_blank_lines() {
        assert_eq!(wrap_text("abcdef", 4), vec!["abcd", "ef"]);
        assert_eq!(wrap_text("ab\n\ncd", 4), vec!["ab", "", "cd"]);
        let wrapped = wrap_text("abcdefghij", 3);
        assert!(wrapped.iter().all(|l| display_width(l) <= 3));
        assert_eq!(wrapped.concat(), "abcdefghij");
    }

    #[test]
    fn sanitizes_terminal_escapes_and_tabs() {
        let s = sanitize_text("a\tb\x1b[31m");
        assert!(!s.contains('\x1b'));
        assert!(s.starts_with("a    b"));
    }

    #[test]
    fn collection_url_heuristics() {
        assert!(looks_like_collection_url(
            "https://www.youtube.com/playlist?list=PL123"
        ));
        assert!(looks_like_collection_url(
            "https://www.youtube.com/@SomeChannel/videos"
        ));
        assert!(looks_like_collection_url("https://bandcamp.com/album/x"));
        assert!(!looks_like_collection_url("https://youtu.be/abc"));
    }

    #[test]
    fn non_negative_float_parsing() {
        assert_eq!(parse_non_negative_f64("1.5"), Some(1.5));
        assert_eq!(parse_non_negative_f64("0"), Some(0.0));
        assert_eq!(parse_non_negative_f64("-1"), None);
        assert_eq!(parse_non_negative_f64("NaN"), None);
        assert_eq!(parse_non_negative_f64(""), None);
    }
}
