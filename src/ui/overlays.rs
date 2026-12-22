//! Modal overlays: Help, Format Inspector, full Command view and Quit confirm.

use super::{
    accent, accent_alt, centered_rect, cyan, green, muted, on_selection, panel_bg, popup_block,
    red, text, text_soft, window_offset, yellow,
};
use crate::app::{App, Overlay};
use crate::types::{format_bytes, FormatInfo};
use crate::util::{display_width, pad_right, truncate_width, wrap_text};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

pub fn draw_overlay(frame: &mut Frame<'_>, area: Rect, app: &App, overlay: Overlay) {
    match overlay {
        Overlay::Help => draw_help(frame, area, app),
        Overlay::Inspector => draw_inspector(frame, area, app),
        Overlay::Command => draw_command(frame, area, app),
        Overlay::QuitConfirm => draw_quit_confirm(frame, area, app),
    }
}

fn clamp_start(start: usize, total: usize, visible: usize) -> usize {
    if total <= visible {
        0
    } else {
        start.min(total - visible)
    }
}

// ---------------------------------------------------------------------------
// Help
// ---------------------------------------------------------------------------

fn draw_help(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let popup = centered_rect(
        area,
        area.width.saturating_sub(4).min(92),
        area.height.saturating_sub(2).min(38),
    );
    frame.render_widget(Clear, popup);
    let block = popup_block("Help · keybindings & workflow", accent());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let width = inner.width as usize;
    let height = inner.height as usize;
    if width == 0 || height == 0 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        "dlp-tui — a keyboard-first front end for yt-dlp. Audio extraction is the default.",
        Style::default()
            .fg(text_soft())
            .add_modifier(Modifier::ITALIC),
    )));
    lines.push(Line::from(""));

    for (heading, items) in HELP_SECTIONS {
        lines.push(Line::from(Span::styled(
            (*heading).to_string(),
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        )));
        for (keys, description) in *items {
            let key_width = 18usize.min(width / 3).max(8);
            let key_text = pad_right(keys, key_width);
            let budget = width.saturating_sub(key_width + 1);
            let wrapped = wrap_text(description, budget.max(8));
            for (index, part) in wrapped.into_iter().enumerate() {
                let mut spans = vec![Span::raw("  ")];
                if index == 0 {
                    spans.push(Span::styled(
                        key_text.clone(),
                        Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
                    ));
                } else {
                    spans.push(Span::raw(" ".repeat(key_width)));
                }
                spans.push(Span::raw(" "));
                spans.push(Span::styled(part, Style::default().fg(text())));
                lines.push(Line::from(spans));
            }
        }
        lines.push(Line::from(""));
    }

    let total = lines.len();
    let start = clamp_start(app.help_scroll, total, height);
    let visible: Vec<Line<'static>> = lines.into_iter().skip(start).take(height).collect();
    let paragraph = Paragraph::new(visible).style(Style::default().bg(panel_bg()).fg(text()));
    frame.render_widget(paragraph, inner);
}

const HELP_SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Global",
        &[
            ("Tab / Shift+Tab", "Next / previous view (wraps around)."),
            ("1 2 3 4 5", "Jump to Add, Batch, Queue, Options or Logs."),
            ("y", "Copy the live command shown in the strip below to the clipboard."),
            ("Y", "Open the full-screen command inspector (scrollable, y copies)."),
            ("?", "Open or close this help."),
            ("q / Ctrl+C", "Quit. If jobs are queued or running, a confirmation asks first."),
            ("Esc", "Close an overlay, cancel an edit, or clear the Batch filter."),
        ],
    ),
    (
        "Tab 1 · Add / Presets",
        &[
            ("j/k, ↑/↓", "Move between form rows."),
            ("h/l, ←/→", "Cycle choices, toggle booleans, or nudge the audio quality level (0–10)."),
            ("Enter", "Edit a text row (Enter applies, Esc cancels) or activate Fetch / Enqueue."),
            ("Space", "Toggle booleans and cycle choices without opening the editor."),
            ("g", "Fetch metadata: a single URL opens the Format Inspector; a playlist, channel, album, batch file or collection URL fills the Batch Browser."),
            ("s", "Enqueue the URL, or the -a batch file, immediately."),
            ("v", "Reopen the Format Inspector for the last single-video scan."),
        ],
    ),
    (
        "Tab 2 · Batch Browser",
        &[
            ("j/k, ↑/↓, PgUp/PgDn", "Move the cursor through the (filtered) entry list."),
            ("Space", "Toggle selection of the entry under the cursor."),
            ("a / i", "Select all filtered entries / invert selection of filtered entries."),
            ("/", "Edit the filter. Terms are AND-ed; match title, uploader, #index, id, availability."),
            ("Enter / s", "Queue every selected entry as its own job and switch to the Queue tab."),
            ("Esc", "Clear the active filter."),
        ],
    ),
    (
        "Tab 3 · Queue & Progress",
        &[
            ("j/k, PgUp/PgDn", "Move the cursor between jobs."),
            ("Enter", "Open the Logs tab scoped to the selected job."),
            ("c", "Cancel: queued jobs stop at once; running jobs get SIGTERM to their process group, then SIGKILL after 3 seconds if needed."),
            ("r / R", "Retry the selected failed/cancelled job / retry all failed and cancelled jobs."),
            ("X", "Clear finished jobs from the queue (their logs stay in the global Logs view)."),
            ("p", "Pause or resume dispatching; running jobs keep going, queued jobs wait."),
            ("y / Y", "Copy / inspect the live command preview for the current target."),
        ],
    ),
    (
        "Tab 4 · Options & Raw Flags",
        &[
            ("j/k, ↑/↓", "Move between option rows."),
            ("h/l, ←/→", "Cycle choices (or the preset selector), adjust numbers, toggle booleans."),
            ("Enter", "Edit a text row; on the preset row, load the selected preset; on Save, store the current profile."),
            ("Space", "Toggle booleans, cycle choices, or step the preset selector."),
            ("Presets", "Enter a name in “Preset name”, then activate “Save preset”. Presets are saved to config.toml together with the active settings. Loading a preset keeps no archive override."),
            ("Extra flags", "Split with POSIX shell-word rules and appended before the target. The command preview always shows the result."),
        ],
    ),
    (
        "Tab 5 · Logs",
        &[
            ("k/j, PgUp/PgDn", "Scroll back / forward. Scrolling up pauses tail-follow."),
            ("g / G, Home / End", "Jump to the oldest line / back to live follow."),
            ("h / l, ← / →", "Cycle the scope: All sources → each job in the queue."),
            ("Space / Enter / f", "Toggle tail-follow on or off."),
        ],
    ),
    (
        "Format Inspector (after g on a single URL)",
        &[
            ("j/k, PgUp/PgDn, g/G", "Move through formats; the list scrolls to keep the cursor visible."),
            ("v", "Pin the highlighted format as the exact video format ID. Audio / Subs-Meta modes switch to Video+Audio."),
            ("a", "Pin the highlighted format as the exact audio format ID. Video Only / Subs-Meta switch as needed."),
            ("c", "Clear both pinned IDs and return to automatic selection."),
            ("Esc / Enter", "Close the inspector. Pinned IDs appear on tab 1 and in the command preview."),
        ],
    ),
    (
        "Workflow & safety",
        &[
            ("Audio-first", "Default: -x, opus, quality 0, metadata + cover art (jpg), archive on, smart templates. Batch/collection jobs use the album/playlist template."),
            ("Process groups", "Every yt-dlp child runs in its own process group. Cancelling or quitting signals the whole group so ffmpeg children do not linger."),
            ("Persistence", "Settings and presets live in ~/.config/dlp-tui/config.toml; the archive defaults to ~/.local/share/dlp-tui/archive.txt."),
            ("Config safety", "A broken config is never overwritten on load; defaults are used with a warning until you save."),
        ],
    ),
];

// ---------------------------------------------------------------------------
// Format Inspector
// ---------------------------------------------------------------------------

fn kind_color(format: &FormatInfo) -> Color {
    match (format.has_video(), format.has_audio()) {
        (true, true) => accent_alt(),
        (true, false) => accent(),
        (false, true) => green(),
        (false, false) => muted(),
    }
}

fn draw_inspector(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let popup = centered_rect(
        area,
        area.width.saturating_sub(2).min(124),
        area.height.saturating_sub(2).min(36),
    );
    frame.render_widget(Clear, popup);
    let block = popup_block("Format Inspector · metadata scan result", accent());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let width = inner.width as usize;
    let height = inner.height as usize;
    if width == 0 || height == 0 {
        return;
    }
    let bg_style = Style::default().bg(panel_bg()).fg(text());

    // Header: title and source URL.
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled("Title  ", Style::default().fg(muted())),
        Span::styled(
            truncate_width(
                if app.single_title.trim().is_empty() {
                    "(untitled)"
                } else {
                    &app.single_title
                },
                width.saturating_sub(7),
            ),
            Style::default().fg(text()).add_modifier(Modifier::BOLD),
        ),
    ]));
    let url_text = app
        .single_url
        .clone()
        .unwrap_or_else(|| "(unknown URL)".to_string());
    lines.push(Line::from(vec![
        Span::styled("URL    ", Style::default().fg(muted())),
        Span::styled(
            truncate_width(&url_text, width.saturating_sub(7)),
            Style::default().fg(text_soft()),
        ),
    ]));
    let pinned_video = if app.settings.video_format_id.trim().is_empty() {
        "auto".to_string()
    } else {
        app.settings.video_format_id.clone()
    };
    let pinned_audio = if app.settings.audio_format_id.trim().is_empty() {
        "auto".to_string()
    } else {
        app.settings.audio_format_id.clone()
    };
    lines.push(Line::from(vec![
        Span::styled("Pinned ", Style::default().fg(muted())),
        Span::styled(
            truncate_width(
                &format!(
                    "video = {pinned_video}  ·  audio = {pinned_audio}  ·  mode = {}",
                    app.settings.mode.label()
                ),
                width.saturating_sub(7),
            ),
            Style::default().fg(cyan()),
        ),
    ]));
    lines.push(Line::from(""));

    let total_formats = app.single_formats.len();
    let cursor = if total_formats == 0 {
        0
    } else {
        app.inspector_cursor.min(total_formats - 1)
    };

    // Column layout adapts to the popup width.
    let id_width = app
        .single_formats
        .iter()
        .map(|f| display_width(&f.format_id))
        .max()
        .unwrap_or(2)
        .clamp(4, 12);
    let res_width = app
        .single_formats
        .iter()
        .map(|f| display_width(&f.resolution_label()))
        .max()
        .unwrap_or(4)
        .clamp(6, 12);
    let ext_width = 4usize;
    let show_codecs = width >= 76;
    let show_size = width >= 92;
    let show_note = width >= 108;
    let fixed = 2
        + id_width
        + 1
        + 3
        + 1
        + res_width
        + 1
        + 5
        + 1
        + ext_width
        + 1
        + 8
        + if show_codecs { 1 + 16 } else { 0 }
        + if show_size { 1 + 9 } else { 0 };
    let note_width = if show_note && width > fixed + 5 {
        width - fixed - 1
    } else {
        0
    };

    let header_style = Style::default()
        .fg(accent())
        .bg(panel_bg())
        .add_modifier(Modifier::BOLD);
    let mut header = format!(
        "  {} {} {} {} {} {} {}",
        pad_right("ID", id_width),
        pad_right("KIND", 3),
        pad_right("RES", res_width),
        pad_right("FPS", 5),
        pad_right("EXT", ext_width),
        pad_right("BR kbps", 8),
        if show_codecs { "CODECS (v / a)  " } else { "" }
    );
    if show_size {
        header.push_str(&format!("{} ", pad_right("SIZE", 9)));
    }
    if note_width > 0 {
        header.push_str(&pad_right("NOTE", note_width));
    }
    let header = truncate_width(&header, width);
    lines.push(Line::from(Span::styled(header, header_style)));

    // Rows of visible formats.
    let reserved = lines.len() + 2; // + legend + footer line
    let visible_rows = height.saturating_sub(reserved).max(1);
    let offset = window_offset(cursor, total_formats, visible_rows);
    let end = (offset + visible_rows).min(total_formats);

    for (rank, format) in app.single_formats.iter().enumerate().take(end).skip(offset) {
        let selected = rank == cursor;
        let tint = |style: Style| {
            if selected {
                on_selection(style)
            } else {
                style
            }
        };
        let mut spans: Vec<Span<'static>> = Vec::new();
        spans.push(Span::styled(
            if selected { "▸ " } else { "  " }.to_string(),
            tint(
                Style::default()
                    .fg(if selected { accent() } else { muted() })
                    .add_modifier(Modifier::BOLD),
            ),
        ));
        spans.push(Span::styled(
            format!("{} ", pad_right(&format.format_id, id_width)),
            tint(
                Style::default()
                    .fg(if selected { accent() } else { cyan() })
                    .add_modifier(Modifier::BOLD),
            ),
        ));
        spans.push(Span::styled(
            format!("{} ", pad_right(format.kind_short(), 3)),
            tint(Style::default().fg(kind_color(format))),
        ));
        let res_label = format.resolution_label();
        spans.push(Span::styled(
            format!("{} ", pad_right(&res_label, res_width)),
            tint(Style::default().fg(text())),
        ));
        let fps = format
            .fps
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| {
                if (v.fract()).abs() < 0.05 {
                    format!("{v:.0}")
                } else {
                    format!("{v:.1}")
                }
            })
            .unwrap_or_else(|| "—".to_string());
        spans.push(Span::styled(
            format!("{} ", pad_right(&fps, 5)),
            tint(Style::default().fg(text_soft())),
        ));
        spans.push(Span::styled(
            format!("{} ", pad_right(&format.ext, ext_width)),
            tint(Style::default().fg(text_soft())),
        ));
        let bitrate = format
            .tbr
            .or(format.abr)
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| format!("{v:.0}"))
            .unwrap_or_else(|| "—".to_string());
        spans.push(Span::styled(
            format!("{} ", pad_right(&bitrate, 8)),
            tint(Style::default().fg(text_soft())),
        ));
        if show_codecs {
            spans.push(Span::styled(
                format!("{} ", pad_right(&format.codecs_label(), 16)),
                tint(Style::default().fg(text_soft())),
            ));
        }
        if show_size {
            let size = format
                .filesize
                .map(format_bytes)
                .unwrap_or_else(|| "—".to_string());
            spans.push(Span::styled(
                format!("{} ", pad_right(&size, 9)),
                tint(Style::default().fg(text_soft())),
            ));
        }
        if note_width > 0 {
            let note = if format.format_note.trim().is_empty() {
                format.protocol.clone()
            } else {
                format.format_note.clone()
            };
            spans.push(Span::styled(
                pad_right(&note, note_width),
                tint(Style::default().fg(muted())),
            ));
        }
        // Extend the highlight over the full row.
        let used: usize = spans.iter().map(|s| display_width(&s.content)).sum();
        if used < width {
            spans.push(Span::styled(
                " ".repeat(width - used),
                tint(Style::default()),
            ));
        }
        lines.push(Line::from(spans).style(bg_style));
    }

    if total_formats == 0 {
        lines.push(Line::from(Span::styled(
            "  yt-dlp reported no selectable formats for this URL.",
            Style::default().fg(yellow()),
        )));
    }
    lines.push(Line::from(Span::styled(
        format!(
            "v pin video ID → {}   a pin audio ID → {}   c clear IDs",
            pinned_video, pinned_audio
        ),
        Style::default().fg(muted()),
    )));
    lines.push(Line::from(Span::styled(
        format!(
            "Format {}/{} · pinned IDs are used verbatim in -f · Esc closes the inspector",
            if total_formats == 0 { 0 } else { cursor + 1 },
            total_formats
        ),
        Style::default().fg(muted()),
    )));

    let paragraph = Paragraph::new(lines).style(bg_style);
    frame.render_widget(paragraph, inner);
}

// ---------------------------------------------------------------------------
// Full command inspect
// ---------------------------------------------------------------------------

fn draw_command(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let popup = centered_rect(
        area,
        area.width.saturating_sub(4).min(108),
        area.height.saturating_sub(2).min(24),
    );
    frame.render_widget(Clear, popup);
    let block = popup_block("Command preview · full inspect", accent());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let width = inner.width as usize;
    let height = inner.height as usize;
    if width == 0 || height == 0 {
        return;
    }
    let bg_style = Style::default().bg(panel_bg()).fg(text());
    let preview = app.preview_command();
    let mut lines: Vec<Line<'static>> = Vec::new();

    lines.push(Line::from(Span::styled(
        truncate_width(&format!("Target: {}", preview.label), width),
        Style::default().fg(muted()),
    )));
    lines.push(Line::from(""));

    let content_lines = if let Some(error) = &preview.error {
        wrap_text(
            &format!("⚠ Command not ready: {error}"),
            width.saturating_sub(2).max(1),
        )
        .into_iter()
        .map(|line| Line::from(Span::styled(line, Style::default().fg(yellow()))))
        .collect::<Vec<_>>()
    } else {
        let wrapped = wrap_text(&preview.text, width.saturating_sub(2).max(1));
        wrapped
            .into_iter()
            .enumerate()
            .map(|(index, part)| {
                if index == 0 {
                    Line::from(vec![
                        Span::styled(
                            "$ ",
                            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(part, Style::default().fg(text())),
                    ])
                } else {
                    Line::from(vec![
                        Span::raw("  "),
                        Span::styled(part, Style::default().fg(text())),
                    ])
                }
            })
            .collect::<Vec<_>>()
    };

    let footer_lines = 2usize;
    let visible = height.saturating_sub(lines.len() + footer_lines).max(1);
    let total = content_lines.len();
    let start = clamp_start(app.command_scroll, total, visible);
    let end = (start + visible).min(total);
    let shown = content_lines.len().min(end.saturating_sub(start));
    lines.extend(content_lines.into_iter().skip(start).take(visible));

    if lines.len() + 2 <= height || height < 4 {
        // Footer notes only when there is room (small terminals simply clip).
    }
    let info = if preview.error.is_some() {
        "Fix the highlighted option to produce a runnable command.".to_string()
    } else {
        format!(
            "{} argv element(s) · {} character(s)",
            preview.command.as_ref().map(|c| c.len()).unwrap_or(0),
            preview.text.chars().count()
        )
    };
    let scroll_info = if total > visible {
        format!(
            " · lines {}-{} of {total} (j/k scroll)",
            start + 1,
            start + shown
        )
    } else {
        String::new()
    };
    lines.push(Line::from(Span::styled(
        truncate_width(&format!("{info}{scroll_info}"), width),
        Style::default().fg(muted()),
    )));
    lines.push(Line::from(Span::styled(
        truncate_width("y copies the command to the clipboard · Esc closes", width),
        Style::default().fg(muted()),
    )));

    let paragraph = Paragraph::new(lines).style(bg_style);
    frame.render_widget(paragraph, inner);
}

// ---------------------------------------------------------------------------
// Quit confirmation
// ---------------------------------------------------------------------------

fn draw_quit_confirm(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let popup = centered_rect(
        area,
        area.width.saturating_sub(4).min(70),
        area.height.saturating_sub(2).min(11),
    );
    frame.render_widget(Clear, popup);
    let block = popup_block("Quit dlp-tui?", yellow());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let width = inner.width as usize;
    if width == 0 || inner.height == 0 {
        return;
    }
    let running = app.active_jobs();
    let queued = app.queued_jobs();
    let mut lines: Vec<Line<'static>> = Vec::new();

    let push = |text: &str, style: Style, lines: &mut Vec<Line<'static>>| {
        for part in wrap_text(text, width.saturating_sub(1).max(1)) {
            lines.push(Line::from(Span::styled(part, style)));
        }
    };
    push(
        "Jobs are still active.",
        Style::default().fg(yellow()).add_modifier(Modifier::BOLD),
        &mut lines,
    );
    lines.push(Line::from(""));
    push(
        &format!(
            "Quitting will cancel {running} running and {queued} queued job(s), terminate their yt-dlp process groups (SIGTERM, then SIGKILL after 3s), and save your settings."
        ),
        Style::default().fg(text()),
        &mut lines,
    );
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(
            "y / Enter",
            Style::default().fg(red()).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "  quit & cancel jobs      ",
            Style::default().fg(text_soft()),
        ),
        Span::styled(
            "n / Esc",
            Style::default().fg(green()).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  stay", Style::default().fg(text_soft())),
    ]));

    let paragraph = Paragraph::new(lines).style(Style::default().bg(panel_bg()).fg(text()));
    frame.render_widget(paragraph, inner);
}
