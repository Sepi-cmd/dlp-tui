//! Tab 4 — Options & Raw Flags: every persisted yt-dlp setting plus preset
//! loading/saving. Values are written into the live command preview instantly.

use super::{
    accent, base_block, choice_value, cyan, draw_form, form_metrics, green, input_value,
    join_parts, muted, plain_value, red, text, text_soft, toggle_value, yellow,
};
use crate::app::{App, EditTarget, OptRow};
use crate::config;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

pub fn draw(frame: &mut Frame<'_>, area: Rect, app: &App) {
    if area.width >= 118 && area.height >= 14 {
        let chunks = Layout::horizontal([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(area);
        draw_form_area(frame, chunks[0], app);
        draw_info_panel(frame, chunks[1], app);
    } else {
        draw_form_area(frame, area, app);
    }
}

fn fmt_num(value: f64) -> String {
    if (value.fract()).abs() < f64::EPSILON {
        format!("{}", value as i64)
    } else {
        let s = format!("{value:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn draw_form_area(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let metrics = form_metrics(area);
    let editing_row = match app.editing {
        Some(EditTarget::Options(row)) => Some(row),
        _ => None,
    };
    let rows: Vec<super::FormRowView> = OptRow::ALL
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
        "Options & Raw Flags · saved to config.toml on quit/preset save".to_string(),
        &rows,
        app.opt_row,
    );
}

fn placeholder_for(row: OptRow, app: &App) -> &'static str {
    match row {
        OptRow::PresetName => "(type a name, then activate Save preset)",
        OptRow::ArchivePath => "(path to archive.txt)",
        OptRow::SleepInterval => "seconds, 0 = off",
        OptRow::SleepRequests => "seconds, 0 = off",
        OptRow::LimitRate => "(unlimited — e.g. 500K or 2M)",
        OptRow::CookiesBrowser => "(off — e.g. firefox, chromium:Default)",
        OptRow::CookiesFile => "(none — ~/cookies.txt)",
        OptRow::Proxy => "(system default — e.g. socks5://127.0.0.1:1080)",
        OptRow::SubtitleLanguages => "(en,uk)",
        OptRow::SponsorCategories => "(sponsor,selfpromo,interaction or all)",
        OptRow::ExtraArgs => "(none — extra flags are appended verbatim)",
        OptRow::TemplateSingle => "(single-track template)",
        OptRow::TemplateBatch => "(separate songs template)",
        OptRow::ThemeFile => "(none — ~/themes/my-palette.txt)",
        OptRow::ArchiveOverride if app.settings.archive_enabled => "override this run only",
        _ => "",
    }
}

fn row_value(app: &App, row: OptRow, budget: usize, editing: bool) -> (Vec<Span<'static>>, usize) {
    if editing {
        return input_value(&app.input, budget, placeholder_for(row, app));
    }
    let s = &app.settings;
    let normal = Style::default().fg(text());
    let dim = Style::default().fg(muted()).add_modifier(Modifier::ITALIC);
    let value_style = Style::default().fg(cyan());
    match row {
        OptRow::LoadPreset => {
            if let Some(name) = app.selected_preset_name() {
                let mut parts: Vec<(String, Style)> = vec![(
                    format!("‹ {name} ›"),
                    Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
                )];
                let count = app.presets.len();
                let position = app.preset_selection.min(count.saturating_sub(1)) + 1;
                parts.push((
                    format!("  {position}/{count} · Enter loads"),
                    Style::default().fg(muted()),
                ));
                join_parts(&parts, budget)
            } else {
                plain_value("(no presets saved yet)", dim, budget)
            }
        }
        OptRow::PresetName => {
            if app.preset_name_input.value.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim, budget)
            } else {
                plain_value(&app.preset_name_input.value, normal, budget)
            }
        }
        OptRow::SavePreset => plain_value(
            "▶ save settings as preset (also writes config.toml)",
            Style::default().fg(green()).add_modifier(Modifier::BOLD),
            budget,
        ),
        OptRow::ArchiveEnabled => toggle_value(s.archive_enabled, budget),
        OptRow::ArchivePath => {
            if !s.archive_enabled {
                let mut parts: Vec<(String, Style)> =
                    vec![(s.archive_path.clone(), Style::default().fg(muted()))];
                parts.push(("  (archive disabled)".to_string(), dim));
                join_parts(&parts, budget)
            } else {
                plain_value(&s.archive_path, normal, budget)
            }
        }
        OptRow::ArchiveOverride => {
            if s.archive_override {
                toggle_value(true, budget)
            } else if !s.archive_enabled {
                plain_value("(archive is disabled)", dim, budget)
            } else {
                toggle_value(false, budget)
            }
        }
        OptRow::Concurrency => {
            let mut parts: Vec<(String, Style)> = vec![(
                format!("‹ {} ›", s.concurrency),
                Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
            )];
            parts.push((
                "  parallel yt-dlp jobs (1–4)".to_string(),
                Style::default().fg(muted()),
            ));
            join_parts(&parts, budget)
        }
        OptRow::Retries => {
            let mut parts: Vec<(String, Style)> = vec![(
                s.retries.to_string(),
                Style::default().fg(text()).add_modifier(Modifier::BOLD),
            )];
            parts.push((
                "  --retries (h/l adjust, Enter edits)".to_string(),
                Style::default().fg(muted()),
            ));
            join_parts(&parts, budget)
        }
        OptRow::SleepInterval => {
            let mut parts: Vec<(String, Style)> = vec![(
                fmt_num(s.sleep_interval),
                Style::default().fg(text()).add_modifier(Modifier::BOLD),
            )];
            if s.sleep_interval > 0.0 {
                parts.push((
                    " s  --sleep-interval".to_string(),
                    Style::default().fg(muted()),
                ));
            } else {
                parts.push(("  (off)".to_string(), Style::default().fg(muted())));
            }
            join_parts(&parts, budget)
        }
        OptRow::SleepRequests => {
            let mut parts: Vec<(String, Style)> = vec![(
                fmt_num(s.sleep_requests),
                Style::default().fg(text()).add_modifier(Modifier::BOLD),
            )];
            if s.sleep_requests > 0.0 {
                parts.push((
                    " s  --sleep-requests".to_string(),
                    Style::default().fg(muted()),
                ));
            } else {
                parts.push(("  (off)".to_string(), Style::default().fg(muted())));
            }
            join_parts(&parts, budget)
        }
        OptRow::LimitRate => {
            if s.limit_rate.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim, budget)
            } else {
                let mut parts: Vec<(String, Style)> = vec![(
                    s.limit_rate.clone(),
                    Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
                )];
                parts.push(("  --limit-rate".to_string(), Style::default().fg(muted())));
                join_parts(&parts, budget)
            }
        }
        OptRow::CookiesBrowser => {
            if s.cookies_from_browser.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim, budget)
            } else {
                let mut parts: Vec<(String, Style)> = vec![(
                    s.cookies_from_browser.clone(),
                    Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
                )];
                parts.push((
                    "  --cookies-from-browser".to_string(),
                    Style::default().fg(muted()),
                ));
                join_parts(&parts, budget)
            }
        }
        OptRow::CookiesFile => {
            if s.cookies_file.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim, budget)
            } else {
                plain_value(&s.cookies_file, value_style, budget)
            }
        }
        OptRow::Proxy => {
            if s.proxy.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim, budget)
            } else {
                plain_value(&s.proxy, value_style, budget)
            }
        }
        OptRow::SubtitleEnabled => toggle_value(s.subtitle_enabled, budget),
        OptRow::SubtitleAuto => {
            if s.subtitle_enabled {
                toggle_value(s.subtitle_auto, budget)
            } else {
                plain_value("(manual subtitles are off)", dim, budget)
            }
        }
        OptRow::SubtitleLanguages => {
            if s.subtitle_enabled {
                plain_value(&s.subtitle_languages, normal, budget)
            } else {
                plain_value("(subtitles are off)", dim, budget)
            }
        }
        OptRow::SubtitleEmbed => {
            if s.subtitle_enabled {
                toggle_value(s.subtitle_embed, budget)
            } else {
                plain_value("(subtitles are off)", dim, budget)
            }
        }
        OptRow::SponsorEnabled => toggle_value(s.sponsorblock_enabled, budget),
        OptRow::SponsorMode => {
            if s.sponsorblock_enabled {
                choice_value(s.sponsorblock_mode.label(), budget)
            } else {
                plain_value("(SponsorBlock is off)", dim, budget)
            }
        }
        OptRow::SponsorCategories => {
            if s.sponsorblock_enabled {
                plain_value(&s.sponsorblock_categories, normal, budget)
            } else {
                plain_value("(SponsorBlock is off)", dim, budget)
            }
        }
        OptRow::SplitChapters => toggle_value(s.split_chapters, budget),
        OptRow::WriteThumbnail => toggle_value(s.write_thumbnail, budget),
        OptRow::WriteInfoJson => toggle_value(s.write_info_json, budget),
        OptRow::ExtraArgs => {
            if s.extra_args.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim, budget)
            } else {
                let mut parts: Vec<(String, Style)> = vec![(
                    s.extra_args.clone(),
                    Style::default().fg(yellow()).add_modifier(Modifier::BOLD),
                )];
                parts.push((
                    "  (appended verbatim)".to_string(),
                    Style::default().fg(muted()),
                ));
                join_parts(&parts, budget)
            }
        }
        OptRow::TemplateSingle => plain_value(&s.template_single, normal, budget),
        OptRow::TemplateBatch => plain_value(&s.template_batch, normal, budget),
        OptRow::Theme => {
            let mut parts: Vec<(String, Style)> = vec![(
                format!("‹ {} ›", s.theme),
                Style::default().fg(cyan()).add_modifier(Modifier::BOLD),
            )];
            if s.theme_file.trim().is_empty() {
                let hint = if s.theme.trim().is_empty() || s.theme.eq_ignore_ascii_case("auto") {
                    "  auto adapts to terminal · restart to apply"
                } else {
                    "  restart to apply"
                };
                parts.push((hint.to_string(), Style::default().fg(muted())));
            } else {
                parts.push((
                    "  custom theme file overrides".to_string(),
                    Style::default().fg(yellow()),
                ));
            }
            join_parts(&parts, budget)
        }
        OptRow::ThemeFile => {
            if s.theme_file.trim().is_empty() {
                plain_value(placeholder_for(row, app), dim, budget)
            } else {
                plain_value(&s.theme_file, value_style, budget)
            }
        }
    }
}

fn push_wrapped(lines: &mut Vec<Line<'static>>, text: &str, style: Style, width: usize) {
    for line in crate::util::wrap_text(text, width.max(1)) {
        lines.push(Line::from(Span::styled(line, style)));
    }
}

fn draw_info_panel(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let block = base_block("Storage & active profile");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let width = inner.width as usize;
    let muted_style = Style::default().fg(muted());
    let soft = Style::default().fg(text_soft());
    let mut lines: Vec<Line<'static>> = Vec::new();

    lines.push(Line::from(Span::styled(
        "Config file",
        Style::default().fg(accent()).add_modifier(Modifier::BOLD),
    )));
    push_wrapped(
        &mut lines,
        &config::config_path().display().to_string(),
        soft,
        width,
    );
    push_wrapped(
        &mut lines,
        &format!(
            "{} preset(s) stored · settings save on quit and preset save.",
            app.presets.len()
        ),
        muted_style,
        width,
    );
    lines.push(Line::from(""));

    lines.push(Line::from(Span::styled(
        "Archive",
        Style::default().fg(accent()).add_modifier(Modifier::BOLD),
    )));
    let archive_text = if !app.settings.archive_enabled {
        "Disabled — archived IDs will be downloaded again.".to_string()
    } else if app.settings.archive_override {
        "Override ON — archive is skipped for jobs queued now.".to_string()
    } else {
        "Enabled — yt-dlp records downloaded IDs and skips repeats.".to_string()
    };
    push_wrapped(
        &mut lines,
        &archive_text,
        if app.settings.archive_override || !app.settings.archive_enabled {
            Style::default().fg(yellow())
        } else {
            soft
        },
        width,
    );
    lines.push(Line::from(""));

    lines.push(Line::from(Span::styled(
        "Current profile",
        Style::default().fg(accent()).add_modifier(Modifier::BOLD),
    )));
    let s = &app.settings;
    let profile = format!(
        "{} · {} · quality {} · video cap {} · container {}",
        s.mode.label(),
        s.audio_format.label(),
        s.audio_quality,
        s.resolution_cap.label(),
        s.container.label()
    );
    push_wrapped(&mut lines, &profile, soft, width);
    if s.mode == crate::types::DownloadMode::SubtitlesOnly
        && !s.subtitle_enabled
        && !s.write_thumbnail
        && !s.write_info_json
    {
        push_wrapped(
            &mut lines,
            "⚠ Subs/Meta Only is selected but subtitles, thumbnail and info JSON are all off — enable at least one.",
            Style::default().fg(red()).add_modifier(Modifier::BOLD),
            width,
        );
    }
    if s.subtitle_embed && s.container == crate::types::Container::Mp4 {
        push_wrapped(
            &mut lines,
            "Note: embedded subtitles in MP4 may be converted to mov_text by ffmpeg.",
            Style::default().fg(yellow()),
            width,
        );
    }
    lines.push(Line::from(""));

    lines.push(Line::from(Span::styled(
        "Smart output templates",
        Style::default().fg(accent()).add_modifier(Modifier::BOLD),
    )));
    push_wrapped(
        &mut lines,
        &format!("Single: {}", s.template_single),
        soft,
        width,
    );
    push_wrapped(
        &mut lines,
        &format!("Batch:  {}", s.template_batch),
        soft,
        width,
    );
    if !s.output_template.trim().is_empty() {
        push_wrapped(
            &mut lines,
            &format!("Override from Add tab active: {}", s.output_template),
            Style::default().fg(yellow()),
            width,
        );
    }
    lines.push(Line::from(""));

    lines.push(Line::from(Span::styled(
        "Tips",
        Style::default().fg(accent()).add_modifier(Modifier::BOLD),
    )));
    for tip in [
        "• h/l cycles choices; Enter edits text or activates a row.",
        "• Space toggles booleans and cycles choices.",
        "• Extra raw flags are split with POSIX shell-word rules and appended before the target.",
        "• Presets capture the whole profile except the one-run archive override.",
        "• The command strip below always shows exactly what will run.",
    ] {
        push_wrapped(&mut lines, tip, muted_style, width);
    }

    frame.render_widget(Paragraph::new(lines), inner);
}
