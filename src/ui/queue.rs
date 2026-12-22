//! Tab 3 — Queue & Progress: parallel job list with live progress bars and a
//! detail panel for the selected job.

use super::{
    accent, base_block, border, cyan, green, muted, on_selection, plain_value, red, select_bg,
    text, text_soft, window_offset, yellow,
};
use crate::app::App;
use crate::types::{format_bytes, format_eta, format_speed, Job, JobStatus};
use crate::util::{display_width, format_command, pad_left, pad_right, truncate_width, wrap_text};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

pub fn draw(frame: &mut Frame<'_>, area: Rect, app: &App) {
    if area.width >= 108 && area.height >= 14 {
        let chunks = Layout::horizontal([Constraint::Percentage(56), Constraint::Percentage(44)])
            .split(area);
        draw_list(frame, chunks[0], app);
        draw_detail(frame, chunks[1], app);
    } else if area.height >= 15 {
        let detail_height = if area.height >= 24 { 9 } else { 7 };
        let chunks =
            Layout::vertical([Constraint::Min(5), Constraint::Length(detail_height)]).split(area);
        draw_list(frame, chunks[0], app);
        draw_detail(frame, chunks[1], app);
    } else {
        draw_list(frame, area, app);
    }
}

fn status_color(status: JobStatus) -> Color {
    match status {
        JobStatus::Queued => muted(),
        JobStatus::Running => cyan(),
        JobStatus::Completed => green(),
        JobStatus::Failed => red(),
        JobStatus::Cancelled => yellow(),
    }
}

fn effective_percent(job: &Job) -> Option<f64> {
    if job.status == JobStatus::Completed {
        return Some(100.0);
    }
    let p = &job.progress;
    if let Some(pct) = p.percent {
        if pct.is_finite() {
            return Some(pct.clamp(0.0, 100.0));
        }
    }
    if let (Some(done), Some(total)) = (p.downloaded_bytes, p.total_bytes) {
        if total > 0 {
            return Some((done as f64 / total as f64 * 100.0).clamp(0.0, 100.0));
        }
    }
    if let (Some(index), Some(count)) = (p.fragment_index, p.fragment_count) {
        if count > 0 {
            return Some((index as f64 / count as f64 * 100.0).clamp(0.0, 100.0));
        }
    }
    None
}

fn progress_bar(percent: Option<f64>, width: usize, selected: bool) -> Vec<Span<'static>> {
    let width = width.max(4);
    let filled = percent
        .map(|p| ((p / 100.0) * width as f64).round() as usize)
        .unwrap_or(0)
        .min(width);
    let empty = width - filled;
    let bar_color = match percent {
        Some(p) if p >= 100.0 => green(),
        Some(_) => cyan(),
        None => border(),
    };
    let finish = |style: Style| {
        if selected {
            on_selection(style)
        } else {
            style
        }
    };
    let mut spans = vec![
        Span::styled("[", finish(Style::default().fg(border()))),
        Span::styled("█".repeat(filled), finish(Style::default().fg(bar_color))),
        Span::styled("░".repeat(empty), finish(Style::default().fg(border()))),
        Span::styled("]", finish(Style::default().fg(border()))),
    ];
    spans.shrink_to_fit();
    spans
}

fn draw_list(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let mut title = format!("Queue & Progress · {} job(s)", app.jobs.len());
    if app.active_jobs() > 0 {
        title.push_str(&format!(" · {} running", app.active_jobs()));
    }
    if app.queued_jobs() > 0 {
        title.push_str(&format!(" · {} queued", app.queued_jobs()));
    }
    if app.completed_jobs() > 0 {
        title.push_str(&format!(" · {} done", app.completed_jobs()));
    }
    if app.failed_jobs() > 0 {
        title.push_str(&format!(" · {} failed", app.failed_jobs()));
    }
    if app.queue_paused {
        title.push_str(" · PAUSED");
    }
    let block = if app.queue_paused {
        base_block(title).border_style(Style::default().fg(yellow()))
    } else {
        base_block(title)
    };
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let width = inner.width as usize;

    if app.jobs.is_empty() {
        let lines =
            vec![
            Line::from(""),
            Line::from(Span::styled(
                "  The queue is empty.",
                Style::default().fg(text()).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "  Enqueue a URL from tab 1 (s), or fetch a playlist and pick entries in tab 2.",
                Style::default().fg(text_soft()),
            )),
            Line::from(Span::styled(
                "  Every job runs yt-dlp in its own process group, so c cancels cleanly.",
                Style::default().fg(muted()),
            )),
            Line::from(""),
            Line::from(vec![
                Span::styled("  s ", Style::default().fg(accent()).add_modifier(Modifier::BOLD)),
                Span::styled("Enqueue from Add   ", Style::default().fg(muted())),
                Span::styled("Tab ", Style::default().fg(accent()).add_modifier(Modifier::BOLD)),
                Span::styled("Batch browser   ", Style::default().fg(muted())),
                Span::styled("p ", Style::default().fg(accent()).add_modifier(Modifier::BOLD)),
                Span::styled("Pause/resume dispatching", Style::default().fg(muted())),
            ]),
        ];
        frame.render_widget(Paragraph::new(lines), inner);
        return;
    }

    let per_job = 2usize;
    let visible = (inner.height as usize / per_job).max(1);
    let total = app.jobs.len();
    let cursor = app.queue_cursor.min(total - 1);
    let offset = window_offset(cursor, total, visible);
    let end = (offset + visible).min(total);
    let id_width = app
        .jobs
        .iter()
        .map(|j| j.id.to_string().len())
        .max()
        .unwrap_or(1)
        .max(2);
    let bar_width = if width >= 84 {
        20
    } else if width >= 64 {
        14
    } else {
        8
    };

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(visible * per_job);
    for job in &app.jobs[offset..end] {
        let is_selected = job.id == app.jobs[cursor].id;
        let bg = if is_selected { Some(select_bg()) } else { None };
        let tint = |style: Style| {
            if is_selected {
                on_selection(style)
            } else {
                style
            }
        };

        let status_text = job.status_label();
        let status_color = if job.cancel_requested {
            yellow()
        } else {
            status_color(job.status)
        };
        let percent = effective_percent(job);
        let percent_text = match percent {
            Some(p) => format!("{p:>5.1}%"),
            None => "  —  ".to_string(),
        };

        // Row 1: cursor, #id, status, title, percent.
        let fixed = 2 + 1 + id_width + 1 + 9 + 1 + percent_text.chars().count() + 1;
        let title_budget = width.saturating_sub(fixed).max(6);
        let mut row1: Vec<Span<'static>> = vec![
            Span::styled(
                if is_selected { "▸ " } else { "  " }.to_string(),
                tint(
                    Style::default()
                        .fg(if is_selected { accent() } else { muted() })
                        .add_modifier(Modifier::BOLD),
                ),
            ),
            Span::styled(
                format!("#{} ", pad_left(&job.id.to_string(), id_width)),
                tint(Style::default().fg(muted())),
            ),
            Span::styled(
                pad_right(status_text, 9),
                tint(
                    Style::default()
                        .fg(status_color)
                        .add_modifier(Modifier::BOLD),
                ),
            ),
            Span::styled(
                format!(
                    " {} ",
                    pad_right(&truncate_width(&job.title, title_budget), title_budget)
                ),
                tint(
                    Style::default()
                        .fg(if is_selected { text() } else { text_soft() })
                        .add_modifier(if is_selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ),
            Span::styled(percent_text, tint(Style::default().fg(text_soft()))),
        ];
        pad_spans(&mut row1, width, bg);
        lines.push(Line::from(row1).style(if let Some(bg) = bg {
            Style::default().bg(bg)
        } else {
            Style::default()
        }));

        // Row 2: indent, progress bar, details.
        let indent = 2 + 1 + id_width + 1; // aligns under the status badge
        let mut row2: Vec<Span<'static>> =
            vec![Span::styled(" ".repeat(indent), tint(Style::default()))];
        let bar = progress_bar(percent, bar_width, is_selected);
        let bar_cells = bar_width + 2;
        row2.extend(bar);
        let detail_budget = width.saturating_sub(indent + bar_cells + 1);
        let detail_text = job_detail_text(app, job, percent);
        let (mut detail_spans, _) = plain_value(
            &format!(" {detail_text}"),
            Style::default().fg(if job.status == JobStatus::Failed {
                red()
            } else if job.status == JobStatus::Running {
                text()
            } else {
                muted()
            }),
            detail_budget,
        );
        if is_selected {
            for span in &mut detail_spans {
                span.style = on_selection(span.style);
            }
        }
        row2.extend(detail_spans);
        pad_spans(&mut row2, width, bg);
        lines.push(Line::from(row2).style(if let Some(bg) = bg {
            Style::default().bg(bg)
        } else {
            Style::default()
        }));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn job_detail_text(app: &App, job: &Job, percent: Option<f64>) -> String {
    let mut parts: Vec<String> = Vec::new();
    match job.status {
        JobStatus::Queued => {
            if app.queue_paused {
                parts.push("Wait — queue paused (p resumes)".to_string());
            } else {
                parts.push("Waiting for a free slot".to_string());
            }
        }
        JobStatus::Running => {
            if job.cancel_requested {
                parts.push("Stopping process group…".to_string());
            }
            if !job.progress.stage.is_empty() {
                parts.push(job.progress.stage.clone());
            }
            if let Some(speed) = job.progress.speed_bps {
                parts.push(format_speed(speed));
            }
            if job.progress.eta_secs.is_some() {
                parts.push(format!("ETA {}", format_eta(job.progress.eta_secs)));
            }
        }
        JobStatus::Completed => {
            parts.push("Completed".to_string());
            if let Some(code) = job.exit_code {
                parts.push(format!("exit {code}"));
            }
        }
        JobStatus::Failed => {
            parts.push(match &job.error {
                Some(err) => format!("Failed: {}", err.replace('\n', " ")),
                None => "Failed".to_string(),
            });
        }
        JobStatus::Cancelled => {
            parts.push("Cancelled".to_string());
        }
    }
    if matches!(job.status, JobStatus::Running | JobStatus::Queued) {
        let bytes = match job.progress.total_bytes {
            Some(total) => job
                .progress
                .downloaded_bytes
                .map(|d| format!("{} / {}", format_bytes(d), format_bytes(total))),
            None => job.progress.downloaded_bytes.map(format_bytes),
        };
        if let Some(bytes) = bytes {
            parts.push(bytes);
        }
        if let (Some(index), Some(count)) =
            (job.progress.fragment_index, job.progress.fragment_count)
        {
            parts.push(format!("frag {index}/{count}"));
        }
    }
    if percent.is_none() && parts.is_empty() {
        parts.push("no progress reported yet".to_string());
    }
    parts.join(" · ")
}

fn pad_spans(spans: &mut Vec<Span<'static>>, width: usize, bg: Option<Color>) {
    let used: usize = spans.iter().map(|s| display_width(&s.content)).sum();
    if used < width {
        let style = if let Some(bg) = bg {
            Style::default().bg(bg)
        } else {
            Style::default()
        };
        spans.push(Span::styled(" ".repeat(width - used), style));
    }
}

fn push_wrapped(
    lines: &mut Vec<Line<'static>>,
    text: &str,
    style: Style,
    width: usize,
    max_lines: usize,
) {
    if max_lines == 0 {
        return;
    }
    let wrapped = wrap_text(text, width.max(1));
    for line in wrapped.into_iter().take(max_lines) {
        lines.push(Line::from(Span::styled(line, style)));
    }
}

fn draw_detail(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let block = base_block("Selected job");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let width = inner.width as usize;
    let Some(job) = app.selected_job() else {
        let paragraph = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                " No job selected.",
                Style::default().fg(muted()),
            )),
            Line::from(Span::styled(
                " Job details, the exact command and errors appear here.",
                Style::default().fg(muted()),
            )),
        ]);
        frame.render_widget(paragraph, inner);
        return;
    };

    let muted_style = Style::default().fg(muted());
    let soft = Style::default().fg(text_soft());
    let mut lines: Vec<Line<'static>> = Vec::new();

    // Header: id, status badge, batch tag.
    let status = job.status_label();
    let status_color = if job.cancel_requested {
        yellow()
    } else {
        status_color(job.status)
    };
    let mut head: Vec<Span<'static>> = vec![
        Span::styled(
            format!(" #{} ", job.id),
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("{status} "),
            Style::default()
                .fg(status_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            if job.is_batch {
                "· batch entry"
            } else {
                "· URL"
            }
            .to_string(),
            muted_style,
        ),
    ];
    if let Some(pid) = job.pid {
        head.push(Span::styled(format!(" · pid {pid}"), muted_style));
    }
    lines.push(Line::from(head));

    push_wrapped(
        &mut lines,
        &job.title,
        Style::default().fg(text()).add_modifier(Modifier::BOLD),
        width,
        2,
    );
    push_wrapped(&mut lines, &format!("URL: {}", job.url), soft, width, 2);

    let mut timing = format!("Created {}", job.created_at.format("%H:%M:%S"));
    if let Some(started) = job.started_at {
        timing.push_str(&format!(" · started {}", started.format("%H:%M:%S")));
    }
    if let Some(finished) = job.finished_at {
        timing.push_str(&format!(" · finished {}", finished.format("%H:%M:%S")));
    }
    if let (Some(start), Some(end)) = (job.started_at, job.finished_at) {
        timing.push_str(&format!(
            " · {}s",
            end.signed_duration_since(start).num_seconds().max(0)
        ));
    }
    if let Some(code) = job.exit_code {
        timing.push_str(&format!(" · exit {code}"));
    }
    push_wrapped(&mut lines, &timing, muted_style, width, 2);

    // Progress summary.
    let pct = effective_percent(job);
    let mut prog = format!(
        "Progress: {}",
        match pct {
            Some(p) => format!("{p:.1}%"),
            None => "—".to_string(),
        }
    );
    let p = &job.progress;
    if !p.stage.is_empty() {
        prog.push_str(&format!(" · {}", p.stage));
    }
    if let Some(speed) = p.speed_bps {
        prog.push_str(&format!(" · {}", format_speed(speed)));
    }
    if job.status == JobStatus::Running && p.eta_secs.is_some() {
        prog.push_str(&format!(" · ETA {}", format_eta(p.eta_secs)));
    }
    if let Some(done) = p.downloaded_bytes {
        match p.total_bytes {
            Some(total) => prog.push_str(&format!(
                " · {} / {}",
                format_bytes(done),
                format_bytes(total)
            )),
            None => prog.push_str(&format!(" · {}", format_bytes(done))),
        }
    }
    if let (Some(index), Some(count)) = (p.fragment_index, p.fragment_count) {
        prog.push_str(&format!(" · fragments {index}/{count}"));
    }
    push_wrapped(&mut lines, &prog, soft, width, 2);

    if let Some(error) = &job.error {
        let first_line = error.lines().next().unwrap_or(error);
        push_wrapped(
            &mut lines,
            &format!("Error: {first_line}"),
            Style::default().fg(red()).add_modifier(Modifier::BOLD),
            width,
            2,
        );
    }

    // The assembled command, wrapped over the remaining lines.
    let used = lines.len();
    let remaining = (inner.height as usize).saturating_sub(used);
    if remaining > 0 {
        let cmd = format_command(&job.command);
        let wrapped = wrap_text(&cmd, width.saturating_sub(2).max(1));
        let max_cmd_lines = remaining.max(1);
        for (index, part) in wrapped.into_iter().enumerate() {
            if index >= max_cmd_lines {
                break;
            }
            if index == 0 {
                lines.push(Line::from(vec![
                    Span::styled(
                        "$ ",
                        Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(part, Style::default().fg(text_soft())),
                ]));
            } else {
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(part, Style::default().fg(text_soft())),
                ]));
            }
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Progress;

    fn sample_job(status: JobStatus, progress: Progress) -> Job {
        Job {
            id: 1,
            title: "t".into(),
            url: "u".into(),
            is_batch: false,
            command: vec!["yt-dlp".into()],
            status,
            progress,
            pid: None,
            cancel_requested: false,
            error: None,
            logs: Vec::new(),
            created_at: chrono::Local::now(),
            started_at: None,
            finished_at: None,
            exit_code: None,
            archive_path: None,
        }
    }

    #[test]
    fn percent_falls_back_to_bytes_and_fragments() {
        let job = sample_job(
            JobStatus::Running,
            Progress {
                downloaded_bytes: Some(50),
                total_bytes: Some(200),
                ..Default::default()
            },
        );
        assert_eq!(effective_percent(&job), Some(25.0));

        let job = sample_job(
            JobStatus::Running,
            Progress {
                fragment_index: Some(3),
                fragment_count: Some(12),
                ..Default::default()
            },
        );
        assert_eq!(effective_percent(&job), Some(25.0));

        let job = sample_job(JobStatus::Completed, Progress::default());
        assert_eq!(effective_percent(&job), Some(100.0));

        let job = sample_job(JobStatus::Queued, Progress::default());
        assert_eq!(effective_percent(&job), None);
    }
}
