//! Tab 2 — Batch Browser: scrollable, filterable, multi-select view over the
//! entries discovered by a playlist / channel / album / batch-file scan.

use super::{
    accent, base_block, cyan, green, input_value, muted, on_selection, select_bg, spinner, text,
    text_soft, window_offset, yellow,
};
use crate::app::{App, EditTarget};
use crate::util::{display_width, pad_left, pad_right, truncate_width};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

pub fn draw(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let title = if app.batch_entries.is_empty() {
        "Batch Browser".to_string()
    } else {
        format!(
            "Batch Browser · {} · {} entries · {} selected",
            truncate_width(&app.batch_title, 44),
            app.batch_entries.len(),
            app.selected_batch_count()
        )
    };
    let block = base_block(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let chunks = Layout::vertical([
        Constraint::Length(1), // summary / loading strip
        Constraint::Min(1),    // entry table
        Constraint::Length(1), // filter bar
    ])
    .split(inner);
    draw_summary(frame, chunks[0], app);
    draw_table(frame, chunks[1], app);
    draw_filter(frame, chunks[2], app);
}

fn draw_summary(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let line = if let Some(scan) = &app.scan {
        Line::from(vec![
            Span::styled(
                format!(" {} ", spinner(app.tick)),
                Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                truncate_width(
                    &format!(
                        "Scanning {} … {:.1}s  (showing previous results)",
                        scan.label,
                        scan.started.elapsed().as_secs_f64()
                    ),
                    width.saturating_sub(3),
                ),
                Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
            ),
        ])
    } else if app.batch_entries.is_empty() {
        Line::from(Span::styled(
            "No collection loaded yet.",
            Style::default().fg(muted()),
        ))
    } else {
        let filtered = app.filtered_entry_indices().len();
        let mut spans: Vec<Span<'static>> = vec![
            Span::styled(" Source: ", Style::default().fg(muted())),
            Span::styled(
                truncate_width(&app.batch_title, width.saturating_sub(52).max(10)),
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            ),
        ];
        let mut info = format!("  ·  {filtered}/{} shown", app.batch_entries.len());
        if filtered > 0 {
            info.push_str(&format!(" · cursor {}/{}", app.batch_cursor + 1, filtered));
        }
        spans.push(Span::styled(info, Style::default().fg(text_soft())));
        if app.selected_batch_count() > 0 {
            spans.push(Span::styled(
                format!(" · {} selected", app.selected_batch_count()),
                Style::default().fg(green()).add_modifier(Modifier::BOLD),
            ));
        }
        Line::from(spans)
    };
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_table(frame: &mut Frame<'_>, area: Rect, app: &App) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let width = area.width as usize;
    if app.batch_entries.is_empty() {
        let scan_hint = if app.scan.is_some() {
            "Waiting for the metadata scan to finish…"
        } else {
            "Go to tab 1 (Add), enter a channel, playlist, album or single-video URL and press g,"
        };
        let lines = vec![
            Line::from(""),
            Line::from(Span::styled(
                "  Nothing to browse yet.",
                Style::default().fg(text()).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                format!("  {scan_hint}"),
                Style::default().fg(text_soft()),
            )),
            Line::from(Span::styled(
                "  or point “Batch file” at a .txt list of URLs and press g.",
                Style::default().fg(text_soft()),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "  A single-video URL opens the Format Inspector instead.",
                Style::default().fg(muted()),
            )),
            Line::from(Span::styled(
                "  Batch scans use --flat-playlist so they are fast even for huge channels.",
                Style::default().fg(muted()),
            )),
            Line::from(""),
            Line::from(vec![
                Span::styled(
                    "  1 ",
                    Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                ),
                Span::styled("Add tab  ", Style::default().fg(muted())),
                Span::styled(
                    "2 ",
                    Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                ),
                Span::styled("Fetch [g]  ", Style::default().fg(muted())),
                Span::styled(
                    "3 ",
                    Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                ),
                Span::styled("Pick entries here", Style::default().fg(muted())),
            ]),
        ];
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }

    let filtered = app.filtered_entry_indices();
    if filtered.is_empty() {
        let lines = vec![
            Line::from(""),
            Line::from(Span::styled(
                "  No entries match the current filter.",
                Style::default().fg(yellow()).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "  Press / to edit the filter or Esc to clear it.",
                Style::default().fg(muted()),
            )),
        ];
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }

    let total = filtered.len();
    let cursor_pos = app.batch_cursor.min(total - 1);
    // Reserve the first row for the column header when there is room.
    let header_height = if area.height >= 4 { 1 } else { 0 };
    let visible = (area.height as usize).saturating_sub(header_height).max(1);
    let offset = window_offset(cursor_pos, total, visible);
    let end = (offset + visible).min(total);

    // Column geometry. Index and duration widths adapt to the collection size.
    let idx_width = app.batch_entries.len().to_string().len().max(2);
    let dur_width = 7usize;
    let uploader_width = if width >= 96 {
        22
    } else if width >= 76 {
        16
    } else {
        0
    };
    // marker(2) + checkbox(4) + idx + 1 + dur + 1 + title + [1 + uploader]
    let fixed = 2
        + 4
        + idx_width
        + 1
        + dur_width
        + 1
        + if uploader_width > 0 {
            1 + uploader_width
        } else {
            0
        };
    let title_width = width.saturating_sub(fixed).max(8);

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(visible + header_height);
    if header_height == 1 {
        let header_style = Style::default().fg(muted()).add_modifier(Modifier::BOLD);
        let mut header = format!(
            "  {} {} {} {}",
            pad_right("sel", 3),
            pad_left("#", idx_width),
            pad_right("Title", title_width),
            pad_left("Length", dur_width)
        );
        if uploader_width > 0 {
            header.push(' ');
            header.push_str(&pad_right("Uploader", uploader_width));
        }
        lines.push(Line::from(Span::styled(header, header_style)));
    }

    for (rank, &entry_index) in filtered.iter().enumerate().take(end).skip(offset) {
        let entry = &app.batch_entries[entry_index];
        let is_cursor = rank == cursor_pos;
        let (check, check_style) = if entry.selected {
            ("[x] ", green())
        } else {
            ("[ ] ", muted())
        };
        let title_color = if !matches!(entry.availability.as_str(), "public" | "unknown" | "") {
            yellow()
        } else if is_cursor {
            text()
        } else {
            text_soft()
        };
        let title_text = if entry.title.trim().is_empty() {
            format!("(untitled) {}", entry.id)
        } else {
            entry.title.clone()
        };
        let mut spans = vec![
            Span::styled(
                if is_cursor { "▸ " } else { "  " }.to_string(),
                Style::default()
                    .fg(if is_cursor { accent() } else { muted() })
                    .add_modifier(if is_cursor {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ),
            Span::styled(
                check.to_string(),
                Style::default()
                    .fg(check_style)
                    .add_modifier(if entry.selected {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ),
            Span::styled(
                format!("{} ", pad_left(&entry.index.to_string(), idx_width)),
                Style::default().fg(if is_cursor { accent() } else { muted() }),
            ),
            Span::styled(
                pad_right(&title_text, title_width),
                Style::default().fg(title_color).add_modifier(if is_cursor {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
            ),
            Span::styled(
                format!(" {}", pad_left(&entry.duration_label(), dur_width)),
                Style::default().fg(muted()),
            ),
        ];
        if uploader_width > 0 {
            spans.push(Span::styled(
                format!(" {}", pad_right(&entry.uploader, uploader_width)),
                Style::default().fg(muted()),
            ));
        }
        if is_cursor {
            for span in &mut spans {
                let style = on_selection(span.style);
                span.style = style;
            }
        }
        let base = if is_cursor {
            Style::default().bg(select_bg())
        } else {
            Style::default()
        };
        // Fill the rest of the row so the selection highlight is continuous.
        let used: usize = spans.iter().map(|s| display_width(&s.content)).sum();
        if used < width {
            spans.push(Span::styled(" ".repeat(width - used), base));
        }
        lines.push(Line::from(spans).style(base));
    }

    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_filter(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let editing = app.editing == Some(EditTarget::BatchFilter);
    let mut spans: Vec<Span<'static>> = vec![Span::styled(
        " Filter ",
        Style::default()
            .fg(if editing { accent() } else { muted() })
            .add_modifier(if editing {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
    )];
    if editing {
        let budget = width.saturating_sub(30).max(4);
        let (mut value_spans, _) = input_value(
            &app.input,
            budget,
            "space-separated terms: title, uploader, #index, id",
        );
        spans.append(&mut value_spans);
        spans.push(Span::styled(
            "   Enter apply · Esc cancel",
            Style::default().fg(muted()),
        ));
    } else if app.batch_filter.is_empty() {
        spans.push(Span::styled(
            "(none — press / to filter by title, uploader, #index or id)",
            Style::default().fg(muted()).add_modifier(Modifier::ITALIC),
        ));
    } else {
        let matches = app.filtered_entry_indices().len();
        spans.push(Span::styled(
            truncate_width(&app.batch_filter, width.saturating_sub(32).max(4)),
            Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!("   {matches} match(es) · / edit · Esc clear"),
            Style::default().fg(muted()),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
