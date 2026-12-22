//! Tab 5 — Logs: timestamped stdout/stderr/system output for all jobs or one
//! selected job, with tail-follow and scroll-back.

use super::{accent, base_block, cyan, green, muted, yellow};
use crate::app::App;
use crate::types::{GlobalLogLine, Job, LogLine, LogStream};
use crate::util::{display_width, pad_right, sanitize_text, truncate_width};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

pub fn draw(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let scoped_job: Option<&Job> = app
        .log_scope
        .and_then(|id| app.jobs.iter().find(|job| job.id == id));
    let missing_scope = app.log_scope.is_some() && scoped_job.is_none();

    let scope_label = match (app.log_scope, scoped_job) {
        (None, _) => "All sources".to_string(),
        (Some(id), Some(job)) => format!("Job #{id} · {}", truncate_width(&job.title, 44)),
        (Some(id), None) => format!("Job #{id} (no longer in queue)"),
    };
    let title = format!("Logs · ‹ {scope_label} ›");
    let block = base_block(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let chunks = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(inner);
    let strip_area = chunks[0];
    let body_area = chunks[1];
    let width = body_area.width as usize;

    let total = if let Some(job) = scoped_job {
        job.logs.len()
    } else if missing_scope {
        0
    } else {
        app.global_logs.len()
    };
    let visible = body_area.height as usize;
    let max_scroll = total.saturating_sub(visible);
    let scroll_up = if app.log_follow {
        0
    } else {
        app.log_scroll.min(max_scroll)
    };
    let start = max_scroll - scroll_up;
    let end = (start + visible).min(total);

    // --- top strip ---------------------------------------------------------
    let mut strip: Vec<Span<'static>> = Vec::new();
    if app.log_follow {
        strip.push(Span::styled(
            " ● LIVE ",
            Style::default().fg(green()).add_modifier(Modifier::BOLD),
        ));
        strip.push(Span::styled(
            format!(
                "following newest output · {total} line(s) in scope{}",
                if total > visible {
                    format!(" · showing last {visible}")
                } else {
                    String::new()
                }
            ),
            Style::default().fg(muted()),
        ));
    } else {
        strip.push(Span::styled(
            " ⏸ PAUSED ",
            Style::default().fg(yellow()).add_modifier(Modifier::BOLD),
        ));
        strip.push(Span::styled(
            format!(
                "{scroll_up} line(s) above bottom · {total} total · End/G or Space resumes follow",
            ),
            Style::default().fg(yellow()),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(strip)), strip_area);

    // --- body --------------------------------------------------------------
    if missing_scope {
        let id = app.log_scope.unwrap_or(0);
        let lines = vec![
            Line::from(""),
            Line::from(Span::styled(
                format!("  Job #{id} is no longer in the queue."),
                Style::default().fg(yellow()).add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "  Its lines remain in the global view — press h or l to switch scope, or go to All sources.",
                Style::default().fg(muted()),
            )),
        ];
        frame.render_widget(Paragraph::new(lines), body_area);
        return;
    }
    if total == 0 {
        let lines = if scoped_job.is_some() {
            vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  No log lines for this job yet.",
                    Style::default().fg(muted()),
                )),
                Line::from(Span::styled(
                    "  Output appears as soon as yt-dlp starts printing.",
                    Style::default().fg(muted()),
                )),
            ]
        } else {
            vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  No logs yet.",
                    Style::default().fg(muted()).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "  Metadata scans and every started job are logged here.",
                    Style::default().fg(muted()),
                )),
                Line::from(Span::styled(
                    "  From the Queue tab, Enter opens the full-screen log for the selected job.",
                    Style::default().fg(muted()),
                )),
                Line::from(Span::styled(
                    "  h/l cycles the log scope: All sources → each job in the queue → All sources.",
                    Style::default().fg(muted()),
                )),
            ]
        };
        frame.render_widget(Paragraph::new(lines), body_area);
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(end - start);
    if let Some(job) = scoped_job {
        for log in &job.logs[start..end] {
            lines.push(render_job_line(job.id, log, width));
        }
    } else {
        for entry in &app.global_logs[start..end] {
            lines.push(render_global_line(entry, width));
        }
    }
    frame.render_widget(Paragraph::new(lines), body_area);
}

fn stream_color(stream: LogStream) -> Color {
    match stream {
        LogStream::Stdout => muted(),
        LogStream::Stderr => yellow(),
        LogStream::System => cyan(),
    }
}

fn message_color(stream: LogStream) -> Color {
    match stream {
        LogStream::Stdout => super::text_soft(),
        LogStream::Stderr => super::text(),
        LogStream::System => accent(),
    }
}

fn render_job_line(job_id: u64, log: &LogLine, width: usize) -> Line<'static> {
    let ts = log.timestamp.format("%H:%M:%S").to_string();
    let tag = log.stream.label();
    let prefix = format!("{ts} [{tag}] ");
    let prefix_width = display_width(&prefix);
    let text = sanitize_text(&log.text);
    let budget = width.saturating_sub(prefix_width);
    let text = if display_width(&text) > budget {
        truncate_width(&text, budget)
    } else {
        text
    };
    let _ = job_id;
    let mut spans = vec![
        Span::styled(format!("{ts} "), Style::default().fg(muted())),
        Span::styled(
            format!("[{}] ", pad_right(tag, 3)),
            Style::default()
                .fg(stream_color(log.stream))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(text, Style::default().fg(message_color(log.stream))),
    ];
    // Keep the line width stable for wrapping-sensitive layouts.
    let used: usize = spans.iter().map(|s| display_width(&s.content)).sum();
    if used < width {
        spans.push(Span::raw(" ".repeat(width - used)));
    }
    Line::from(spans)
}

fn render_global_line(entry: &GlobalLogLine, width: usize) -> Line<'static> {
    let log = &entry.line;
    let ts = log.timestamp.format("%H:%M:%S").to_string();
    let tag = log.stream.label();
    let source = if entry.job_id == 0 {
        "app".to_string()
    } else {
        format!("#{}", entry.job_id)
    };
    let prefix = format!("{ts} {} [{tag}] ", pad_right(&source, 5));
    let prefix_width = display_width(&prefix);
    let text = sanitize_text(&log.text);
    let budget = width.saturating_sub(prefix_width);
    let text = if display_width(&text) > budget {
        truncate_width(&text, budget)
    } else {
        text
    };
    let source_style = if entry.job_id == 0 {
        Style::default().fg(muted())
    } else {
        Style::default().fg(accent()).add_modifier(Modifier::BOLD)
    };
    let mut spans = vec![
        Span::styled(format!("{ts} "), Style::default().fg(muted())),
        Span::styled(pad_right(&source, 5), source_style),
        Span::raw(" "),
        Span::styled(
            format!("[{}] ", pad_right(tag, 3)),
            Style::default()
                .fg(stream_color(log.stream))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(text, Style::default().fg(message_color(log.stream))),
    ];
    let used: usize = spans.iter().map(|s| display_width(&s.content)).sum();
    if used < width {
        spans.push(Span::raw(" ".repeat(width - used)));
    }
    Line::from(spans)
}
