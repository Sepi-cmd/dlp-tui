//! Tab 1 — Add / Presets: the primary audio-first form with a live command
//! panel. The form scrolls so it stays usable in small terminals.

use super::{
    accent, base_block, choice_value, cyan, draw_form, form_metrics, green, input_value,
    join_parts, muted, plain_value, red, spinner, text, text_soft, toggle_value, yellow,
};
use crate::app::{AddRow, App, EditTarget};
use crate::types::DownloadMode;
use crate::util::{display_width, truncate_width, wrap_text};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

pub fn draw(frame: &mut Frame<'_>, area: Rect, app: &App) {
    // Wide terminals get the form and a command/status side panel; narrower
    // ones keep the form full-width (the command strip stays global).
    if area.width >= 112 && area.height >= 12 {
        let chunks = Layout::horizontal([Constraint::Percentage(56), Constraint::Percentage(44)])
            .split(area);
        draw_form_area(frame, chunks[0], app);
        draw_side_panel(frame, chunks[1], app);
    } else {
        draw_form_area(frame, area, app);
    }
}

fn draw_form_area(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let metrics = form_metrics(area);
    let editing_row = match app.editing {
        Some(EditTarget::Add(row)) => Some(row),
        _ => None,
    };
    let rows: Vec<super::FormRowView> = AddRow::ALL
        .iter()
        .map(|row| {
            let is_editing = editing_row == Some(*row);
            let (value, value_width) = row_value(app, *row, metrics.value_width, is_editing);
            super::FormRowView {
                label: row.label().to_string(),
                value,
                value_width,
            }
        })
        .collect();
    draw_form(
        frame,
        area,
        "Add / Presets · audio-first workflow".to_string(),
        &rows,
        app.add_row,
    );
}

fn placeholder_for(row: AddRow, app: &App) -> &'static str {
    match row {
        AddRow::Url => "https://… (or use a batch file below)",
        AddRow::BatchFile => "(none) path/to/list.txt",
        AddRow::AudioQuality => "0–10 or 128K",
        AddRow::VideoFormatId => "(auto — use Format Inspector [v])",
        AddRow::AudioFormatId => {
            if app.settings.mode == DownloadMode::Audio {
                "(auto — bestaudio/best)"
            } else {
                "(auto — bestaudio)"
            }
        }
        AddRow::OutputDir => "~/Music/dlp-tui",
        AddRow::OutputTemplate => "(smart: single or separate-songs template)",
        _ => "",
    }
}

fn row_value(app: &App, row: AddRow, budget: usize, editing: bool) -> (Vec<Span<'static>>, usize) {
    if editing {
        return input_value(&app.input, budget, placeholder_for(row, app));
    }
    let s = &app.settings;
    let dim_italic = Style::default().fg(muted()).add_modifier(Modifier::ITALIC);
    let normal = Style::default().fg(text());
    match row {
        AddRow::Url => {
            if app.url_input.value.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim_italic, budget)
            } else {
                plain_value(&app.url_input.value, normal, budget)
            }
        }
        AddRow::BatchFile => {
            if app.batch_file_input.value.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim_italic, budget)
            } else {
                plain_value(
                    &app.batch_file_input.value,
                    Style::default().fg(cyan()),
                    budget,
                )
            }
        }
        AddRow::Mode => choice_value(s.mode.label(), budget),
        AddRow::AudioFormat => choice_value(s.audio_format.label(), budget),
        AddRow::AudioQuality => {
            let mut parts: Vec<(String, Style)> = vec![(
                s.audio_quality.clone(),
                Style::default().fg(text()).add_modifier(Modifier::BOLD),
            )];
            if !s.audio_format.uses_quality() {
                parts.push((
                    "  (unused for lossless/remux)".to_string(),
                    Style::default().fg(muted()).add_modifier(Modifier::ITALIC),
                ));
            }
            join_parts(&parts, budget)
        }
        AddRow::VideoCap => choice_value(s.resolution_cap.label(), budget),
        AddRow::Container => choice_value(s.container.label(), budget),
        AddRow::VideoFormatId => {
            if s.video_format_id.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim_italic, budget)
            } else {
                plain_value(
                    &s.video_format_id,
                    Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
                    budget,
                )
            }
        }
        AddRow::AudioFormatId => {
            if s.audio_format_id.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim_italic, budget)
            } else {
                plain_value(
                    &s.audio_format_id,
                    Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
                    budget,
                )
            }
        }
        AddRow::EmbedMetadata => toggle_value(s.embed_metadata, budget),
        AddRow::EmbedThumbnail => toggle_value(s.embed_thumbnail, budget),
        AddRow::ConvertThumbnails => toggle_value(s.convert_thumbnails_jpg, budget),
        AddRow::OutputDir => plain_value(&s.output_dir, normal, budget),
        AddRow::OutputTemplate => {
            if s.output_template.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim_italic, budget)
            } else {
                plain_value(&s.output_template, normal, budget)
            }
        }
        AddRow::ArchiveOverride => {
            let mut parts: Vec<(String, Style)> = Vec::new();
            if s.archive_override {
                parts.push((
                    "[x] ON".to_string(),
                    Style::default().fg(yellow()).add_modifier(Modifier::BOLD),
                ));
                parts.push((
                    "  archive ignored for new jobs".to_string(),
                    Style::default().fg(yellow()),
                ));
            } else if s.archive_enabled {
                parts.push(("[ ] off".to_string(), Style::default().fg(muted())));
                parts.push((
                    "  archive records are honored".to_string(),
                    Style::default().fg(muted()),
                ));
            } else {
                parts.push((
                    "[ ] off  (archive disabled in Options)".to_string(),
                    Style::default().fg(muted()),
                ));
            }
            join_parts(&parts, budget)
        }
        AddRow::Fetch => plain_value(
            "▶ run metadata / format scan",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            budget,
        ),
        AddRow::Enqueue => plain_value(
            "▶ queue job now",
            Style::default().fg(green()).add_modifier(Modifier::BOLD),
            budget,
        ),
    }
}

fn draw_side_panel(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let chunks =
        Layout::vertical([Constraint::Percentage(48), Constraint::Percentage(52)]).split(area);
    draw_live_command(frame, chunks[0], app);
    draw_source_panel(frame, chunks[1], app);
}

fn draw_live_command(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let preview = app.preview_command();
    let block = base_block(format!("Live command · {}", preview.label));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let width = inner.width as usize;
    let lines: Vec<Line<'static>> = if let Some(error) = &preview.error {
        wrap_text(&format!("⚠ {error}"), width)
            .into_iter()
            .map(|line| Line::from(Span::styled(line, Style::default().fg(yellow()))))
            .collect()
    } else if preview.text.is_empty() {
        vec![Line::from(Span::styled(
            "No command.",
            Style::default().fg(muted()),
        ))]
    } else {
        let body_width = width.saturating_sub(2).max(1);
        let wrapped = wrap_text(&preview.text, body_width);
        let mut lines = Vec::new();
        for (index, line) in wrapped.into_iter().enumerate() {
            if index == 0 {
                lines.push(Line::from(vec![
                    Span::styled(
                        "$ ",
                        Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(line, Style::default().fg(text())),
                ]));
            } else {
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(line, Style::default().fg(text())),
                ]));
            }
        }
        lines
    };
    frame.render_widget(Paragraph::new(lines), inner);
}

fn push_wrapped(lines: &mut Vec<Line<'static>>, text: &str, style: Style, width: usize) {
    for line in wrap_text(text, width.max(1)) {
        lines.push(Line::from(Span::styled(line, style)));
    }
}

fn draw_source_panel(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let block = base_block("Source & status");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let width = inner.width as usize;
    let muted_style = Style::default().fg(muted());
    let dim_italic = Style::default().fg(muted()).add_modifier(Modifier::ITALIC);
    let mut lines: Vec<Line<'static>> = Vec::new();

    if let Some(scan) = &app.scan {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", spinner(app.tick)),
                Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "Scanning {} … {:.1}s",
                    truncate_width(&scan.label, width.saturating_sub(24)),
                    scan.started.elapsed().as_secs_f64()
                ),
                Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
            ),
        ]));
        push_wrapped(
            &mut lines,
            "yt-dlp is fetching metadata in the background; the interface stays responsive.",
            muted_style,
            width,
        );
        lines.push(Line::from(""));
    }

    if let Some(warning) = &app.config_warning {
        push_wrapped(
            &mut lines,
            &format!("Config warning: {warning}"),
            Style::default().fg(yellow()),
            width,
        );
        lines.push(Line::from(""));
    }
    if !app.tools.ytdlp.available() {
        push_wrapped(
            &mut lines,
            "✖ yt-dlp is missing from PATH. Install it with: sudo apt install yt-dlp — or see the README for a fresh release binary.",
            Style::default().fg(red()).add_modifier(Modifier::BOLD),
            width,
        );
    }
    if !app.tools.ffmpeg.available() {
        push_wrapped(
            &mut lines,
            "✖ ffmpeg is missing from PATH. Audio extraction and video merging will be blocked until you run: sudo apt install ffmpeg.",
            Style::default().fg(red()),
            width,
        );
    }

    if !app.single_formats.is_empty() {
        push_wrapped(
            &mut lines,
            &format!(
                "Format scan: {} ({} formats)",
                app.single_title,
                app.single_formats.len()
            ),
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            width,
        );
        let video = if app.settings.video_format_id.is_empty() {
            "auto".to_string()
        } else {
            app.settings.video_format_id.clone()
        };
        let audio = if app.settings.audio_format_id.is_empty() {
            "auto".to_string()
        } else {
            app.settings.audio_format_id.clone()
        };
        push_wrapped(
            &mut lines,
            &format!("Pinned formats — video: {video} · audio: {audio}"),
            Style::default().fg(text_soft()),
            width,
        );
        push_wrapped(
            &mut lines,
            "Press v to reopen the Format Inspector; v/a set video/audio IDs, c clears them.",
            muted_style,
            width,
        );
        lines.push(Line::from(""));
    }

    if !app.batch_entries.is_empty() {
        push_wrapped(
            &mut lines,
            &format!(
                "Batch: {} · {} entries · {} selected",
                app.batch_title,
                app.batch_entries.len(),
                app.selected_batch_count()
            ),
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            width,
        );
        if !app.batch_filter.is_empty() {
            push_wrapped(
                &mut lines,
                &format!(
                    "Filter: “{}” ({} matches)",
                    app.batch_filter,
                    app.filtered_entry_indices().len()
                ),
                muted_style,
                width,
            );
        }
        push_wrapped(
            &mut lines,
            "Open tab 2 to pick items; Enter there queues the selected entries.",
            muted_style,
            width,
        );
        lines.push(Line::from(""));
    }

    push_wrapped(
        &mut lines,
        &format!(
            "Mode: {} — {}",
            app.settings.mode.label(),
            app.settings.mode.description()
        ),
        Style::default().fg(text_soft()),
        width,
    );
    lines.push(Line::from(""));

    let archive_style = if !app.settings.archive_enabled || app.settings.archive_override {
        Style::default().fg(yellow())
    } else {
        Style::default().fg(text_soft())
    };
    let archive_text = if !app.settings.archive_enabled {
        "Archive: OFF (disabled in Options)".to_string()
    } else if app.settings.archive_override {
        "Archive: OVERRIDE (existing records ignored for new jobs)".to_string()
    } else {
        format!("Archive: ON → {}", app.settings.archive_path)
    };
    push_wrapped(&mut lines, &archive_text, archive_style, width);
    lines.push(Line::from(""));

    push_wrapped(
        &mut lines,
        "1  Paste a channel, playlist, album or video URL — or a .txt batch file.",
        dim_italic,
        width,
    );
    push_wrapped(
        &mut lines,
        "2  g fetches metadata. Single videos open the Format Inspector; collections open tab 2.",
        dim_italic,
        width,
    );
    push_wrapped(
        &mut lines,
        "3  s queues the URL (or -a batch file). Queue picked batch items from tab 2.",
        dim_italic,
        width,
    );
    push_wrapped(
        &mut lines,
        "Defaults: Opus · quality 0 · metadata + cover art · archive on.",
        dim_italic,
        width,
    );

    frame.render_widget(Paragraph::new(lines), inner);
}

#[allow(dead_code)]
fn _unused_width_helpers(text: &str) -> usize {
    display_width(text)
}
