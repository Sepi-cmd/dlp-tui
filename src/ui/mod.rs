//! Ratatui rendering: a persistent header, five tab bodies, an always-visible
//! command preview, status/footer lines and modal overlays.

pub mod add;
pub mod batch;
pub mod logs;
pub mod options;
pub mod overlays;
pub mod queue;

use crate::app::{App, Overlay};
use crate::input::TextInput;
use crate::types::Tab;
use crate::types::{NoticeLevel, ToolStatus};
use crate::util::{display_width, pad_right, truncate_width};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;

// Theme-aware palette accessors. The active palette is selected at startup
// from the terminal background (Caucasus Slopes Dark or Light); see
// `crate::theme`.
pub use crate::theme::{
    accent, accent_alt, border, cyan, green, muted, on_accent, on_selection, panel_bg, red,
    select_accent, select_bg, select_fg, text, text_soft, yellow,
};

pub const MIN_WIDTH: u16 = 60;
pub const MIN_HEIGHT: u16 = 16;

pub fn base_block(title: impl Into<String>) -> Block<'static> {
    let title = title.into();
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border()))
        .title(Line::from(Span::styled(
            format!(" {title} "),
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        )))
}

pub fn popup_block(title: impl Into<String>, border: Color) -> Block<'static> {
    let title = title.into();
    Block::default()
        .borders(Borders::ALL)
        .style(Style::default().bg(panel_bg()).fg(text()))
        .border_style(Style::default().fg(border))
        .title(Line::from(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(if border == red() { red() } else { accent() })
                .bg(panel_bg())
                .add_modifier(Modifier::BOLD),
        )))
}

/// Compute a scroll window that keeps `selected` visible.
pub fn window_offset(selected: usize, len: usize, visible: usize) -> usize {
    if visible == 0 || len == 0 {
        return 0;
    }
    if selected >= visible {
        (selected + 1 - visible).min(len.saturating_sub(visible))
    } else {
        0
    }
}

/// Center a fixed-size rectangle inside `area`.
pub fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    let x = area.x + (area.width - w) / 2;
    let y = area.y + (area.height - h) / 2;
    Rect::new(x, y, w, h)
}

// ---------------------------------------------------------------------------
// Form rendering shared by Add and Options
// ---------------------------------------------------------------------------

pub struct FormMetrics {
    pub inner_width: usize,
    pub label_width: usize,
    pub value_width: usize,
    pub visible_rows: usize,
}

pub fn form_metrics(area: Rect) -> FormMetrics {
    let inner_width = area.width.saturating_sub(2) as usize;
    let visible_rows = area.height.saturating_sub(2) as usize;
    let label_width = if inner_width < 46 {
        14
    } else {
        30.min(inner_width.saturating_sub(24))
    };
    let value_width = inner_width.saturating_sub(2 + label_width + 1).max(1);
    FormMetrics {
        inner_width,
        label_width,
        value_width,
        visible_rows,
    }
}

pub struct FormRowView {
    pub label: String,
    pub value: Vec<Span<'static>>,
    pub value_width: usize,
}

pub fn draw_form(
    frame: &mut Frame<'_>,
    area: Rect,
    title: String,
    rows: &[FormRowView],
    selected: usize,
) {
    let metrics = form_metrics(area);
    let selected = if rows.is_empty() {
        0
    } else {
        selected.min(rows.len() - 1)
    };
    let full_title = format!("{title} · {}/{}", selected + 1, rows.len());
    let block = base_block(full_title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 || rows.is_empty() {
        return;
    }
    let offset = window_offset(selected, rows.len(), metrics.visible_rows);
    let end = (offset + metrics.visible_rows).min(rows.len());
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (idx, row) in rows.iter().enumerate().take(end).skip(offset) {
        let is_selected = idx == selected;
        let base = if is_selected {
            Style::default().bg(select_bg())
        } else {
            Style::default()
        };
        let marker_style = if is_selected {
            Style::default()
                .fg(select_accent())
                .bg(select_bg())
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(muted())
        };
        let label_style = if is_selected {
            Style::default()
                .fg(select_fg())
                .bg(select_bg())
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(text_soft())
        };
        let mut spans: Vec<Span<'static>> = Vec::new();
        spans.push(Span::styled(
            if is_selected { "▸ " } else { "  " }.to_string(),
            marker_style,
        ));
        spans.push(Span::styled(
            pad_right(&row.label, metrics.label_width),
            label_style,
        ));
        spans.push(Span::styled(" ", base));
        if is_selected {
            spans.extend(row.value.iter().cloned().map(|span| {
                let style = on_selection(span.style);
                Span::styled(span.content, style)
            }));
        } else {
            spans.extend(row.value.iter().cloned());
        }
        let used = 2 + metrics.label_width + 1 + row.value_width;
        let filler = metrics.inner_width.saturating_sub(used);
        if filler > 0 {
            spans.push(Span::styled(" ".repeat(filler), base));
        }
        lines.push(Line::from(spans).style(base));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

/// One-line value truncated to `budget`.
pub fn plain_value(text: &str, style: Style, budget: usize) -> (Vec<Span<'static>>, usize) {
    if budget == 0 {
        return (Vec::new(), 0);
    }
    let cut = truncate_width(text, budget);
    let width = display_width(&cut);
    (vec![Span::styled(cut, style)], width)
}

/// Join styled parts, truncating at the cell budget. The returned width is the
/// exact display width of the produced spans.
pub fn join_parts(parts: &[(String, Style)], budget: usize) -> (Vec<Span<'static>>, usize) {
    let mut spans = Vec::new();
    let mut used = 0usize;
    for (text, style) in parts {
        if used >= budget {
            break;
        }
        let cut = truncate_width(text, budget - used);
        if cut.is_empty() {
            break;
        }
        let width = display_width(&cut);
        let was_truncated = width < display_width(text) && cut.ends_with('…');
        spans.push(Span::styled(cut, *style));
        used += width;
        if was_truncated {
            break;
        }
    }
    (spans, used)
}

pub fn choice_value(value: &str, budget: usize) -> (Vec<Span<'static>>, usize) {
    join_parts(
        &[(
            format!("‹ {value} ›"),
            Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
        )],
        budget,
    )
}

pub fn toggle_value(enabled: bool, budget: usize) -> (Vec<Span<'static>>, usize) {
    if enabled {
        join_parts(
            &[(
                "[x] on".to_string(),
                Style::default().fg(green()).add_modifier(Modifier::BOLD),
            )],
            budget,
        )
    } else {
        join_parts(
            &[("[ ] off".to_string(), Style::default().fg(muted()))],
            budget,
        )
    }
}

/// Render the active edit buffer with horizontal scrolling and a visible cursor.
pub fn input_value(
    input: &TextInput,
    budget: usize,
    placeholder: &str,
) -> (Vec<Span<'static>>, usize) {
    if budget == 0 {
        return (Vec::new(), 0);
    }
    let cursor_style = Style::default()
        .fg(on_accent())
        .bg(accent())
        .add_modifier(Modifier::BOLD);
    let chars: Vec<char> = input.value.chars().collect();
    if chars.is_empty() {
        let mut spans = vec![Span::styled(" ", cursor_style)];
        let mut used = 1usize;
        let ph = truncate_width(placeholder, budget.saturating_sub(1));
        if !ph.is_empty() {
            used += display_width(&ph);
            spans.push(Span::styled(
                ph,
                Style::default().fg(muted()).add_modifier(Modifier::ITALIC),
            ));
        }
        return (spans, used.min(budget));
    }
    let cursor = input.cursor.min(chars.len());
    // Scroll left just enough that the cursor fits, reserving its own cell.
    let mut start = cursor;
    let mut before_used = 0usize;
    while start > 0 {
        let w = UnicodeWidthChar::width(chars[start - 1])
            .unwrap_or(0)
            .max(1);
        if before_used + w > budget.saturating_sub(1) {
            break;
        }
        before_used += w;
        start -= 1;
    }
    let before: String = chars[start..cursor].iter().collect();
    let before_w = display_width(&before);
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut total = 0usize;
    if !before.is_empty() {
        total += before_w;
        spans.push(Span::styled(before, Style::default().fg(text())));
    }
    if cursor < chars.len() {
        let ch = chars[cursor];
        let w = UnicodeWidthChar::width(ch).unwrap_or(0).max(1);
        if total + w <= budget {
            spans.push(Span::styled(ch.to_string(), cursor_style));
            total += w;
            let mut after = String::new();
            let mut after_w = 0usize;
            for &c in &chars[cursor + 1..] {
                let cw = UnicodeWidthChar::width(c).unwrap_or(0).max(1);
                if total + after_w + cw > budget {
                    break;
                }
                after.push(c);
                after_w += cw;
            }
            if !after.is_empty() {
                total += after_w;
                spans.push(Span::styled(after, Style::default().fg(text())));
            }
        } else {
            spans.push(Span::styled(" ", cursor_style));
            total += 1;
        }
    } else {
        spans.push(Span::styled(" ", cursor_style));
        total += 1;
    }
    (spans, total.min(budget))
}

// ---------------------------------------------------------------------------
// Top-level frame layout
// ---------------------------------------------------------------------------

pub fn draw(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    // Paint the whole frame with the palette's window background so custom
    // themes control the app surface, not just borders and overlays.
    frame
        .buffer_mut()
        .set_style(area, Style::default().bg(panel_bg()).fg(text()));
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        draw_too_small(frame, area);
        return;
    }
    let compact = area.height < 18;
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(4),
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Length(if compact { 1 } else { 2 }),
    ])
    .split(area);
    let header_area = chunks[0];
    let body_area = chunks[1];
    let preview_area = chunks[2];
    let status_area = chunks[3];
    let footer_area = chunks[4];

    draw_header(frame, header_area, app);
    match app.tab {
        Tab::Add => add::draw(frame, body_area, app),
        Tab::Batch => batch::draw(frame, body_area, app),
        Tab::Queue => queue::draw(frame, body_area, app),
        Tab::Options => options::draw(frame, body_area, app),
        Tab::Logs => logs::draw(frame, body_area, app),
    }
    draw_command_strip(frame, preview_area, app);
    draw_status(frame, status_area, app);
    draw_footer(frame, footer_area, app);

    if let Some(overlay) = app.overlay {
        overlays::draw_overlay(frame, area, app, overlay);
    }
}

fn draw_too_small(frame: &mut Frame<'_>, area: Rect) {
    let lines = vec![
        Line::from(Span::styled(
            "Terminal too small",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(format!(
            "dlp-tui needs at least {MIN_WIDTH} × {MIN_HEIGHT} cells (current {} × {}).",
            area.width, area.height
        )),
        Line::from("Resize the terminal window to continue."),
    ];
    let paragraph = Paragraph::new(lines)
        .style(Style::default().fg(text()))
        .alignment(ratatui::layout::Alignment::Center)
        .wrap(Wrap { trim: true });
    frame.render_widget(paragraph, area);
}

pub fn spinner(tick: u64) -> &'static str {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    FRAMES[(tick as usize) % FRAMES.len()]
}

fn tool_badge(tool: &ToolStatus) -> Span<'static> {
    if tool.available() {
        let version = truncate_width(&tool.display_version(), 22);
        if version.is_empty() || version == "?" {
            Span::styled(
                format!("● {}", tool.name),
                Style::default().fg(green()).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(
                format!("● {} {version}", tool.name),
                Style::default().fg(green()),
            )
        }
    } else {
        Span::styled(
            format!("✖ {} missing", tool.name),
            Style::default().fg(red()).add_modifier(Modifier::BOLD),
        )
    }
}

fn draw_header(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let mut first: Vec<Span<'static>> = vec![
        Span::styled(
            " ▣ dlp-tui",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  yt-dlp wrapper", Style::default().fg(muted())),
        Span::raw("    "),
        tool_badge(&app.tools.ytdlp),
        Span::raw("  "),
        tool_badge(&app.tools.ffmpeg),
    ];
    if app.active_jobs() > 0 || app.queued_jobs() > 0 {
        first.push(Span::styled(
            format!(
                "    ▲ {} running · {} queued",
                app.active_jobs(),
                app.queued_jobs()
            ),
            Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
        ));
    }
    if app.queue_paused && app.queued_jobs() > 0 {
        first.push(Span::styled(
            "    ⏸ PAUSED",
            Style::default().fg(yellow()).add_modifier(Modifier::BOLD),
        ));
    }

    let mut tabs: Vec<Span<'static>> = vec![Span::raw(" ")];
    for (index, tab) in Tab::ALL.iter().enumerate() {
        let label = format!(" {} {} ", index + 1, tab.short_label());
        let style = if *tab == app.tab {
            Style::default()
                .fg(on_accent())
                .bg(accent())
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(text_soft())
        };
        tabs.push(Span::styled(label, style));
        tabs.push(Span::raw(" "));
    }
    if app.tab != Tab::Add {
        tabs.push(Span::styled(
            format!(" · {}", app.tab.label()),
            Style::default().fg(muted()),
        ));
    }

    let paragraph = Paragraph::new(vec![Line::from(first), Line::from(tabs)]);
    frame.render_widget(paragraph, area);
}

fn draw_command_strip(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let preview = app.preview_command();
    let title = format!("Command preview · {} · y copy · Y inspect", preview.label);
    let mut block = base_block(title);
    if preview.error.is_some() {
        block = block.border_style(Style::default().fg(yellow()));
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let line = if let Some(error) = &preview.error {
        Line::from(vec![
            Span::styled(
                "⚠ ",
                Style::default().fg(yellow()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("Command not ready: {error}"),
                Style::default().fg(yellow()),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled(
                "$ ",
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(preview.text.clone(), Style::default().fg(text())),
        ])
    };
    frame.render_widget(Paragraph::new(line), inner);
}

fn draw_status(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let mut spans: Vec<Span<'static>> = Vec::new();
    if let Some(scan) = &app.scan {
        spans.push(Span::styled(
            format!(" {} ", spinner(app.tick)),
            Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(
                "Scanning {} … {:.1}s",
                scan.label,
                scan.started.elapsed().as_secs_f64()
            ),
            Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!("   ·   {}", app.notice.text),
            Style::default().fg(muted()),
        ));
    } else {
        let (icon, color) = match app.notice.level {
            NoticeLevel::Info => ("●", accent()),
            NoticeLevel::Success => ("✔", green()),
            NoticeLevel::Warning => ("▲", yellow()),
            NoticeLevel::Error => ("✖", red()),
        };
        spans.push(Span::styled(
            format!(" {icon} "),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ));
        let text_style = Style::default().fg(match app.notice.level {
            NoticeLevel::Error => red(),
            NoticeLevel::Warning => yellow(),
            _ => text(),
        });
        spans.push(Span::styled(app.notice.text.clone(), text_style));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn hint_line(hints: &[(&str, &str)]) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = vec![Span::raw(" ")];
    for (index, (key, description)) in hints.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", Style::default().fg(border())));
        }
        spans.push(Span::styled(
            (*key).to_string(),
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" {description}"),
            Style::default().fg(muted()),
        ));
    }
    Line::from(spans)
}

fn footer_hints(app: &App) -> Vec<(&'static str, &'static str)> {
    if app.editing.is_some() {
        return vec![
            ("Enter", "Apply"),
            ("Esc", "Cancel"),
            ("←/→", "Cursor"),
            ("Home/End", "Line ends"),
            ("Ctrl+U/K/W", "Delete"),
            ("Paste", "Supported"),
        ];
    }
    if let Some(overlay) = app.overlay {
        return match overlay {
            Overlay::Help => vec![
                ("j/k", "Scroll"),
                ("PgUp/PgDn", "Page"),
                ("g/G", "Top/Bottom"),
                ("Esc/q", "Close"),
            ],
            Overlay::Command => vec![
                ("j/k", "Scroll"),
                ("PgUp/PgDn", "Page"),
                ("y", "Copy command"),
                ("Esc/q", "Close"),
            ],
            Overlay::Inspector => vec![
                ("j/k", "Move"),
                ("v", "Set video format ID"),
                ("a", "Set audio format ID"),
                ("c", "Clear IDs"),
                ("Esc", "Close"),
            ],
            Overlay::QuitConfirm => vec![("y", "Quit and cancel jobs"), ("n/Esc", "Stay")],
        };
    }
    let views = ("Tab/1-5", "Views");
    match app.tab {
        Tab::Add => vec![
            views,
            ("j/k", "Move"),
            ("Enter", "Edit/Activate"),
            ("h/l", "Cycle/Adjust"),
            ("Space", "Toggle"),
            ("g", "Fetch"),
            ("s", "Enqueue"),
            ("v", "Formats"),
            ("y/Y", "Copy/Inspect"),
            ("?", "Help"),
            ("q", "Quit"),
        ],
        Tab::Batch => vec![
            views,
            ("j/k", "Move"),
            ("Space", "Toggle"),
            ("a", "Select filtered"),
            ("i", "Invert filtered"),
            ("/", "Filter"),
            ("Enter", "Queue selected"),
            ("Esc", "Clear filter"),
            ("y/Y", "Copy/Inspect"),
            ("q", "Quit"),
        ],
        Tab::Queue => vec![
            views,
            ("j/k", "Move"),
            ("Enter", "Open logs"),
            ("c", "Cancel"),
            ("r", "Retry"),
            ("R", "Retry all failed"),
            ("X", "Clear finished"),
            ("p", "Pause/Resume"),
            ("y/Y", "Copy/Inspect"),
            ("q", "Quit"),
        ],
        Tab::Options => vec![
            views,
            ("j/k", "Move"),
            ("Enter", "Edit/Load/Save"),
            ("h/l", "Cycle/Adjust"),
            ("Space", "Toggle/Cycle"),
            ("y/Y", "Copy/Inspect"),
            ("?", "Help"),
            ("q", "Quit"),
        ],
        Tab::Logs => vec![
            views,
            ("k/j", "Scroll"),
            ("PgUp/PgDn", "Page"),
            ("g/G", "Top/Bottom"),
            ("h/l", "Scope"),
            ("Space/Enter", "Follow tail"),
            ("y/Y", "Copy/Inspect"),
            ("q", "Quit"),
        ],
    }
}

fn draw_footer(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let hints = footer_hints(app);
    let line = hint_line(&hints);
    let paragraph = Paragraph::new(line).wrap(Wrap { trim: false });
    frame.render_widget(paragraph, area);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_offset_keeps_selection_visible() {
        assert_eq!(window_offset(0, 10, 5), 0);
        assert_eq!(window_offset(4, 10, 5), 0);
        assert_eq!(window_offset(5, 10, 5), 1);
        assert_eq!(window_offset(9, 10, 5), 5);
        assert_eq!(window_offset(3, 0, 5), 0);
        assert_eq!(window_offset(3, 10, 0), 0);
    }

    #[test]
    fn centered_rect_stays_inside_area() {
        let area = Rect::new(0, 0, 80, 24);
        let popup = centered_rect(area, 100, 30);
        assert_eq!(popup, area);
        let popup = centered_rect(area, 40, 10);
        assert_eq!(popup, Rect::new(20, 7, 40, 10));
    }

    #[test]
    fn input_value_shows_cursor_and_scrolls() {
        let mut input = TextInput::new("hello");
        let (spans, width) = input_value(&input, 10, "placeholder");
        assert_eq!(width, 6);
        assert_eq!(spans.len(), 2); // text + trailing cursor cell

        input.set("0123456789abcdef");
        let (_, width) = input_value(&input, 8, "");
        assert!(width <= 8);

        input.set("");
        let (spans, width) = input_value(&input, 12, "https://example");
        assert_eq!(spans.len(), 2);
        assert!(width <= 12);
    }
}
