//! Color palettes and terminal background detection.
//!
//! By default the palette **adapts to the terminal** (`auto`): dark terminals
//! get **Caucasus Slopes Dark** (deep forest night surfaces, lit olive grass,
//! sage accents and pale slate-blue links) and light terminals get **Caucasus
//! Slopes Light** (the matching light window/text/link/selection roles). The
//! background is read with an OSC 11 query, then `COLORFGBG`. Explicit
//! palettes and automatic detection remain available:
//!
//! * **Caucasus** / **Caucasus Light** — dark or light forest/olive palettes;
//!   these fill the dark/light roles (the separate generic dark/light themes
//!   were removed).
//! * **Auto** — default; probes the current terminal background and selects
//!   Caucasus Slopes Light or Dark.
//!
//! Custom themes are palette files containing `role = #RRGGBB` assignments
//! (or the name = #HEX lines of the supplied palette document; both canonical
//! role names and the document's UI-role/palette names are understood). Load
//! one with `DLP_TUI_THEME=/path/to/palette.txt` or with `theme_file` in
//! `config.toml`.
//!
//! The palette is selected once at startup:
//! 1. `DLP_TUI_THEME` — `auto` (default), `caucasus`, `caucasus-light`, or a
//!    path to a custom palette file;
//! 2. `theme_file` from config, when non-empty;
//! 3. `theme` from config (`auto` by default);
//! 4. `auto` probes the terminal with OSC 11, then `COLORFGBG`, then the
//!    desktop/terminal color settings (KDE/TDE `kdeglobals`, GTK dark
//!    preference), picking the light Caucasus palette on a light background
//!    and the dark one on a dark background. If no hint is available it
//!    defaults to Caucasus Dark rather than a blue fallback palette.
//!
//! Core palettes are checked against WCAG 2.x relative-luminance contrast
//! ratios in this module's tests.

use crate::config::expand_tilde;
use ratatui::style::{Color, Style};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeKind {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    #[allow(dead_code)]
    pub kind: ThemeKind,
    pub accent: Color,
    pub accent_alt: Color,
    pub green: Color,
    pub yellow: Color,
    pub red: Color,
    pub cyan: Color,
    pub text: Color,
    pub text_soft: Color,
    pub muted: Color,
    pub border: Color,
    pub select_bg: Color,
    pub select_fg: Color,
    pub select_soft: Color,
    pub select_muted: Color,
    pub select_accent: Color,
    pub select_cyan: Color,
    pub select_green: Color,
    pub select_yellow: Color,
    pub select_red: Color,
    pub select_border: Color,
    pub panel_bg: Color,
    pub on_accent: Color,
}

impl Theme {
    /// Default palette: Caucasus Slopes Dark.
    ///
    /// Deep forest night surfaces, lit olive grass selection, sage accents,
    /// pale slate-blue links and warm muted text. Colors come from the
    /// Caucasus Slopes Dark palette document.
    pub fn caucasus() -> Self {
        Self {
            kind: ThemeKind::Dark,
            accent: Color::Rgb(168, 186, 132), // sage-300   #a8ba84
            accent_alt: Color::Rgb(157, 180, 224), // slate-200  #9db4e0
            green: Color::Rgb(143, 160, 106),  // sage-400   #8fa06a
            yellow: Color::Rgb(212, 176, 74),  // amber-300  #d4b04a
            red: Color::Rgb(232, 138, 120),    // bright red #e88a78
            cyan: Color::Rgb(111, 176, 170),   // teal-300   #6fb0aa
            text: Color::Rgb(217, 221, 208),   // paper-200  #d9ddd0
            text_soft: Color::Rgb(230, 233, 223), // paper-100  #e6e9df
            muted: Color::Rgb(154, 160, 143),  // ink-muted  #9aa08f
            border: Color::Rgb(74, 81, 67),    // night-500  #4a5143
            select_bg: Color::Rgb(95, 111, 62), // olive-600  #5f6f3e
            select_fg: Color::Rgb(244, 246, 238), // paper-50   #f4f6ee
            select_soft: Color::Rgb(238, 242, 233), // #eef2e9
            select_muted: Color::Rgb(232, 236, 223), // #e8ecdf
            select_accent: Color::Rgb(227, 239, 211), // #e3efd3
            select_cyan: Color::Rgb(217, 240, 236), // #d9f0ec
            select_green: Color::Rgb(227, 239, 211), // #e3efd3
            select_yellow: Color::Rgb(247, 234, 192), // #f7eac0
            select_red: Color::Rgb(252, 237, 232), // #fcedec
            select_border: Color::Rgb(201, 209, 194), // #c9d1c2
            panel_bg: Color::Rgb(43, 48, 38),  // night-700  #2b3026
            on_accent: Color::Rgb(30, 34, 26), // night-900  #1e221a
        }
    }

    /// Light counterpart of [`Theme::caucasus`], built from the supplied
    /// Caucasus Slopes light scheme: pale window background, deep forest
    /// text, slate-blue links and the dark olive selection with pale text.
    pub fn caucasus_light() -> Self {
        Self {
            kind: ThemeKind::Light,
            accent: Color::Rgb(62, 78, 112), // linkColor      #3e4e70
            accent_alt: Color::Rgb(100, 96, 112), // visitedLink    #646070
            green: Color::Rgb(54, 84, 40),   // success        #365428
            yellow: Color::Rgb(122, 86, 0),  // warning        #7a5600
            red: Color::Rgb(163, 54, 40),    // error          #a33628
            cyan: Color::Rgb(36, 94, 90),    // info           #245e5a
            text: Color::Rgb(28, 32, 24),    // windowFore     #1c2018
            text_soft: Color::Rgb(36, 40, 30), // foreground     #24281e
            muted: Color::Rgb(84, 90, 78),   // muted text     #545a4e
            border: Color::Rgb(106, 113, 108), // frame          #6a716c
            select_bg: Color::Rgb(84, 96, 60), // selectBg       #54603c
            select_fg: Color::Rgb(248, 250, 244), // selectFg       #f8faf4
            select_soft: Color::Rgb(238, 242, 233),
            select_muted: Color::Rgb(232, 236, 223),
            select_accent: Color::Rgb(227, 239, 211),
            select_cyan: Color::Rgb(217, 240, 236),
            select_green: Color::Rgb(227, 239, 211),
            select_yellow: Color::Rgb(247, 234, 192),
            select_red: Color::Rgb(252, 237, 232),
            select_border: Color::Rgb(201, 209, 194),
            panel_bg: Color::Rgb(230, 230, 232), // windowBackground #e6e6e8
            on_accent: Color::Rgb(255, 255, 255),
        }
    }

    /// Load a custom palette from a text file. The parser accepts both
    /// canonical role assignments (`accent = #A8BA84`) and the name = #HEX
    /// entries of the supplied palette document (core palette names and UI
    /// role lines such as `window background = #2B3026`).
    pub fn from_palette_file(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|err| format!("could not read palette file {}: {err}", path.display()))?;
        Self::from_palette_text(&text)
    }

    pub fn from_palette_text(text: &str) -> Result<Self, String> {
        let entries = parse_palette_entries(text);
        if entries.is_empty() {
            return Err(
                "no color assignments (name = #RRGGBB) were found in the palette file".to_string(),
            );
        }

        let lookup = |aliases: &[&str]| -> Option<Rgb> {
            aliases
                .iter()
                .find_map(|alias| entries.get(&normalize_key(alias)).copied())
        };

        let panel_rgb = lookup(&[
            "panel_bg",
            "panel bg",
            "window background",
            "window bg",
            "background",
            "night 700",
        ]);
        let base = match panel_rgb {
            Some(rgb) if relative_luminance(rgb) >= 0.4 => Theme::caucasus_light(),
            _ => Theme::caucasus(),
        };

        let pick = |aliases: &[&str], fallback: Color| -> Color {
            lookup(aliases).map(color_from_rgb).unwrap_or(fallback)
        };

        let accent_rgb = lookup(&[
            "accent",
            "sage 300",
            "prompt accent",
            "link",
            "sage 400",
            "olive 600",
        ])
        .or_else(|| rgb_of(base.accent));
        let accent = accent_rgb.map(color_from_rgb).unwrap_or(base.accent);
        let accent_alt = pick(
            &[
                "accent_alt",
                "accent alt",
                "visited link",
                "slate 200",
                "violet 300",
            ],
            base.accent_alt,
        );
        let green = pick(
            &["green", "ok success", "ok / success", "success", "sage 400"],
            base.green,
        );
        let yellow = pick(&["yellow", "warning", "amber 300"], base.yellow);
        let red = pick(
            &[
                "red",
                "error critical",
                "error / critical",
                "critical",
                "brick 300",
            ],
            base.red,
        );
        let cyan = pick(&["cyan", "teal 300", "info"], base.cyan);
        let text = pick(
            &["text", "window text", "foreground", "fg", "paper 200"],
            base.text,
        );
        let text_soft = pick(
            &["text_soft", "text soft", "input list text", "paper 100"],
            base.text_soft,
        );
        let muted = pick(
            &["muted", "ink muted", "secondary text", "ink faint"],
            base.muted,
        );
        let border = pick(&["border", "frame border", "night 500"], base.border);
        let panel_bg = panel_rgb.map(color_from_rgb).unwrap_or(base.panel_bg);

        let on_accent = match lookup(&["on_accent", "on accent"]) {
            Some(rgb) => color_from_rgb(rgb),
            None => {
                let accent_rgb = accent_rgb.unwrap_or((0, 0, 0));
                let dark = lookup(&["night 900"]).unwrap_or((30, 34, 26));
                let light = lookup(&["paper 50"]).unwrap_or((244, 246, 238));
                if contrast_ratio(dark, accent_rgb) >= contrast_ratio(light, accent_rgb) {
                    color_from_rgb(dark)
                } else {
                    color_from_rgb(light)
                }
            }
        };

        let select_bg_rgb = lookup(&[
            "select_bg",
            "select bg",
            "selection background",
            "olive 600",
        ])
        .unwrap_or_else(|| rgb_of(base.select_bg).unwrap_or((31, 95, 174)));
        let select_bg = color_from_rgb(select_bg_rgb);
        let select_fg = match lookup(&["select_fg", "select fg", "selection text"]) {
            Some(rgb) => color_from_rgb(rgb),
            None => {
                let light = lookup(&["paper 50"]).unwrap_or((255, 255, 255));
                let dark = lookup(&["night 900"]).unwrap_or((0, 0, 0));
                if contrast_ratio(light, select_bg_rgb) >= contrast_ratio(dark, select_bg_rgb) {
                    color_from_rgb(light)
                } else {
                    color_from_rgb(dark)
                }
            }
        };
        let select_soft = pick(&["select_soft", "select soft"], select_fg);
        let select_muted = pick(&["select_muted", "select muted"], select_fg);
        let select_accent = pick(&["select_accent", "select accent"], select_fg);
        let select_cyan = pick(&["select_cyan", "select cyan"], select_fg);
        let select_green = pick(&["select_green", "select green"], select_fg);
        let select_yellow = pick(&["select_yellow", "select yellow"], select_fg);
        let select_red = pick(&["select_red", "select red"], select_fg);
        let select_border = pick(&["select_border", "select border"], select_fg);

        let panel_bg_rgb = match panel_bg {
            Color::Rgb(r, g, b) => (r, g, b),
            _ => (43, 48, 38),
        };
        Ok(Self {
            kind: if relative_luminance(panel_bg_rgb) >= 0.4 {
                ThemeKind::Light
            } else {
                ThemeKind::Dark
            },
            accent,
            accent_alt,
            green,
            yellow,
            red,
            cyan,
            text,
            text_soft,
            muted,
            border,
            select_bg,
            select_fg,
            select_soft,
            select_muted,
            select_accent,
            select_cyan,
            select_green,
            select_yellow,
            select_red,
            select_border,
            panel_bg,
            on_accent,
        })
    }
}

static THEME: OnceLock<Theme> = OnceLock::new();

/// The active palette. Falls back to Caucasus Slopes Dark when `set_theme`
/// was not called (for example in unit tests).
pub fn theme() -> &'static Theme {
    THEME.get_or_init(Theme::caucasus)
}

/// Install the palette chosen at startup. Subsequent calls are ignored.
pub fn set_theme(theme: Theme) {
    let _ = THEME.set(theme);
}

pub fn accent() -> Color {
    theme().accent
}
pub fn accent_alt() -> Color {
    theme().accent_alt
}
pub fn green() -> Color {
    theme().green
}
pub fn yellow() -> Color {
    theme().yellow
}
pub fn red() -> Color {
    theme().red
}
pub fn cyan() -> Color {
    theme().cyan
}
pub fn text() -> Color {
    theme().text
}
pub fn text_soft() -> Color {
    theme().text_soft
}
pub fn muted() -> Color {
    theme().muted
}
pub fn border() -> Color {
    theme().border
}
pub fn select_bg() -> Color {
    theme().select_bg
}
pub fn select_fg() -> Color {
    theme().select_fg
}
pub fn select_accent() -> Color {
    theme().select_accent
}
pub fn panel_bg() -> Color {
    theme().panel_bg
}
pub fn on_accent() -> Color {
    theme().on_accent
}

/// Map a normal foreground style onto the shared selection surface.
///
/// Selected rows use an explicit dark-blue background, so every foreground
/// must be replaced by a light selection color rather than inherited from the
/// terminal-specific palette.
pub fn on_selection(style: Style) -> Style {
    on_selection_for(theme(), style)
}

/// Palette-explicit core of [`on_selection`], exposed for tests so every
/// palette can be checked without re-initializing the process-wide theme.
pub fn on_selection_for(t: &Theme, style: Style) -> Style {
    let fg = match style.fg {
        Some(c) if c == t.select_accent || c == t.accent || c == t.accent_alt => t.select_accent,
        Some(c) if c == t.select_cyan || c == t.cyan => t.select_cyan,
        Some(c) if c == t.select_green || c == t.green => t.select_green,
        Some(c) if c == t.select_yellow || c == t.yellow => t.select_yellow,
        Some(c) if c == t.select_red || c == t.red => t.select_red,
        Some(c) if c == t.select_muted || c == t.muted => t.select_muted,
        Some(c) if c == t.select_soft || c == t.text_soft => t.select_soft,
        Some(c) if c == t.select_border || c == t.border => t.select_border,
        _ => t.select_fg,
    };
    style.fg(fg).bg(t.select_bg)
}

// ---------------------------------------------------------------------------
// Custom palette parsing
// ---------------------------------------------------------------------------

type Rgb = (u8, u8, u8);

fn color_from_rgb(rgb: Rgb) -> Color {
    Color::Rgb(rgb.0, rgb.1, rgb.2)
}

fn rgb_of(color: Color) -> Option<Rgb> {
    match color {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        _ => None,
    }
}

fn normalize_key(raw: &str) -> String {
    raw.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn find_hex_color(text: &str) -> Option<Rgb> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let after6 = bytes.get(i + 7).copied();
            if let Some(hex) = text.get(i + 1..i + 7) {
                if hex.len() == 6
                    && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    && !after6.map(|b| b.is_ascii_hexdigit()).unwrap_or(false)
                {
                    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                    return Some((r, g, b));
                }
            }
            let after3 = bytes.get(i + 4).copied();
            if let Some(hex) = text.get(i + 1..i + 4) {
                if hex.len() == 3
                    && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    && !after3.map(|b| b.is_ascii_hexdigit()).unwrap_or(false)
                {
                    let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                    let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                    let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                    return Some((r, g, b));
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_palette_entries(text: &str) -> HashMap<String, Rgb> {
    let mut entries = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((left, right)) = line.split_once('=') else {
            continue;
        };
        let key = normalize_key(left);
        if key.is_empty() {
            continue;
        }
        if let Some(rgb) = find_hex_color(right) {
            entries.insert(key, rgb);
        }
    }
    entries
}

// ---------------------------------------------------------------------------
// Contrast helpers
// ---------------------------------------------------------------------------

/// Extract an sRGB triple from an RGB color.
#[cfg(test)]
pub fn color_rgb(color: Color) -> Option<(u8, u8, u8)> {
    match color {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        _ => None,
    }
}

fn linearize(channel: u8) -> f64 {
    let c = channel as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 2.x relative luminance of an sRGB color.
pub fn relative_luminance(rgb: (u8, u8, u8)) -> f64 {
    let (r, g, b) = rgb;
    0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b)
}

/// WCAG 2.x contrast ratio between two sRGB colors (1.0 .. 21.0).
pub fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Convenience wrapper for `Color::Rgb` values.
#[cfg(test)]
pub fn color_contrast(fg: Color, bg: Color) -> Option<f64> {
    Some(contrast_ratio(color_rgb(fg)?, color_rgb(bg)?))
}

// ---------------------------------------------------------------------------
// Background detection
// ---------------------------------------------------------------------------

/// Pick the palette for this terminal.
///
/// Call after entering raw mode / the alternate screen and before creating
/// the event stream, so an OSC 11 reply cannot be mistaken for a key press.
pub fn detect(configured_theme: &str, configured_file: &str) -> (Theme, Option<String>) {
    let env_override = env::var("DLP_TUI_THEME")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let (selector, file) = match env_override {
        Some(value) => (value, String::new()),
        None => (
            configured_theme.trim().to_string(),
            configured_file.trim().to_string(),
        ),
    };

    if file.is_empty() && (selector.is_empty() || selector.eq_ignore_ascii_case("auto")) {
        if let Some(rgb) = query_terminal_background() {
            return (theme_for_background(rgb), None);
        }
        if let Some(light) = colorfgbg_is_light().or_else(desktop_background_is_light) {
            return (
                if light {
                    Theme::caucasus_light()
                } else {
                    Theme::caucasus()
                },
                None,
            );
        }
        // Unknown terminal: keep the Caucasus identity instead of showing a
        // light blue generic fallback.
        return (Theme::caucasus(), None);
    }

    match resolve_theme(&selector, &file) {
        Ok(theme) => (theme, None),
        Err(err) => (Theme::caucasus(), Some(err)),
    }
}

fn looks_like_palette_path(raw: &str) -> bool {
    raw.contains('/')
        || raw.contains('\\')
        || raw.starts_with('~')
        || raw.ends_with(".txt")
        || raw.ends_with(".toml")
        || raw.ends_with(".theme")
}

fn resolve_theme(selector: &str, file: &str) -> Result<Theme, String> {
    let file = file.trim();
    if !file.is_empty() {
        let path = expand_tilde(file);
        return Theme::from_palette_file(&path)
            .map_err(|err| format!("Could not load custom theme {}: {err}", path.display()));
    }
    let raw = selector.trim();
    let key = raw.to_ascii_lowercase();
    match key.as_str() {
        ""
        | "caucasus"
        | "default"
        | "caucasus-slopes-dark"
        | "caucasus slopes dark"
        | "caucasus-dark"
        | "caucasus dark"
        | "dark" => Ok(Theme::caucasus()),
        "caucasus-light"
        | "caucasus slopes light"
        | "caucasus-slopes-light"
        | "caucasus light"
        | "light" => Ok(Theme::caucasus_light()),
        "auto" => Err("The auto theme is resolved during startup detection.".to_string()),
        _ => {
            let path = expand_tilde(raw);
            if looks_like_palette_path(raw) || path.is_file() {
                Theme::from_palette_file(&path)
                    .map_err(|err| format!("Could not load custom theme {}: {err}", path.display()))
            } else {
                Err(format!(
                    "Unknown theme '{raw}' (use auto, caucasus, caucasus-light, or a palette file path)"
                ))
            }
        }
    }
}

/// Choose light or dark from a background sRGB color.
pub fn theme_for_background(rgb: (u8, u8, u8)) -> Theme {
    if relative_luminance(rgb) >= 0.4 {
        Theme::caucasus_light()
    } else {
        Theme::caucasus()
    }
}

fn parse_rgb_setting(raw: &str) -> Option<(u8, u8, u8)> {
    let value = raw.trim().trim_matches('"').trim();
    if let Some(hex) = value.strip_prefix('#') {
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        return Some((
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
        ));
    }
    let mut parts = value.split(',').map(str::trim);
    let r = parts.next()?.parse::<u8>().ok()?;
    let g = parts.next()?.parse::<u8>().ok()?;
    let b = parts.next()?.parse::<u8>().ok()?;
    Some((r, g, b))
}

/// Parse the `[General]` colors of a KDE/TDE `kdeglobals` file. Most terminal
/// emulators on these desktops (including Trinity's Konsole) follow the
/// system color scheme and do not answer OSC 11, so this is the reliable
/// fallback for their current terminal colors.
fn kde_background_is_light(text: &str) -> Option<bool> {
    let mut section = String::new();
    let mut window_bg = None;
    let mut background = None;
    let mut window_fg = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        if section != "general" {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "windowbackground" => window_bg = parse_rgb_setting(value),
            "background" => background = parse_rgb_setting(value),
            "windowforeground" | "foreground" => window_fg = parse_rgb_setting(value),
            _ => {}
        }
    }
    if let Some(rgb) = window_bg.or(background) {
        return Some(relative_luminance(rgb) >= 0.4);
    }
    // Last resort: a dark foreground on an unstated light default, or the
    // inverse, is a useful contrast hint.
    window_fg.map(|rgb| relative_luminance(rgb) < 0.4)
}

fn gtk_settings_are_light(text: &str) -> Option<bool> {
    let mut prefer_dark = None;
    let mut theme_name = None;
    for raw in text.lines() {
        let Some((key, value)) = raw.trim().split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match key.trim() {
            "gtk-application-prefer-dark-theme" => match value.to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" => prefer_dark = Some(true),
                "0" | "false" | "no" => prefer_dark = Some(false),
                _ => {}
            },
            "gtk-theme-name" => theme_name = Some(value.to_ascii_lowercase()),
            _ => {}
        }
    }
    if prefer_dark == Some(true) {
        return Some(false);
    }
    if let Some(name) = theme_name {
        if name.contains("dark") {
            return Some(false);
        }
        if name.contains("light") {
            return Some(true);
        }
    }
    prefer_dark.map(|dark| !dark)
}

fn desktop_background_is_light() -> Option<bool> {
    let home = env::var_os("HOME").map(std::path::PathBuf::from);
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());

    let mut kde_paths = Vec::new();
    if let Some(config) = &config_home {
        kde_paths.push(config.join("kdeglobals"));
    }
    if let Some(home) = &home {
        kde_paths.push(home.join(".trinity/share/config/kdeglobals"));
        kde_paths.push(home.join(".config/kdeglobals"));
        kde_paths.push(home.join(".kde/share/config/kdeglobals"));
    }
    for path in kde_paths {
        if let Ok(text) = fs::read_to_string(&path) {
            if let Some(light) = kde_background_is_light(&text) {
                return Some(light);
            }
        }
    }

    let mut gtk_paths = Vec::new();
    if let Some(config) = &config_home {
        gtk_paths.push(config.join("gtk-3.0/settings.ini"));
        gtk_paths.push(config.join("gtk-4.0/settings.ini"));
    }
    if let Some(home) = &home {
        gtk_paths.push(home.join(".config/gtk-3.0/settings.ini"));
        gtk_paths.push(home.join(".config/gtk-4.0/settings.ini"));
    }
    for path in gtk_paths {
        if let Ok(text) = fs::read_to_string(&path) {
            if let Some(light) = gtk_settings_are_light(&text) {
                return Some(light);
            }
        }
    }
    None
}

fn send_osc11_query() -> bool {
    let mut out = io::stdout();
    if out.write_all(b"\x1b]11;?\x1b\\").is_err() {
        return false;
    }
    out.flush().is_ok()
}

/// Ask the terminal for its background color using OSC 11 and wait a short
/// time for the reply. Returns `None` when the terminal is not a TTY, is
/// `dumb`, or does not answer.
pub fn query_terminal_background() -> Option<(u8, u8, u8)> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return None;
    }
    if env::var("TERM")
        .map(|term| term.is_empty() || term == "dumb")
        .unwrap_or(true)
    {
        return None;
    }
    if !send_osc11_query() {
        return None;
    }
    read_osc11_reply(Duration::from_millis(300))
}

fn read_osc11_reply(timeout: Duration) -> Option<(u8, u8, u8)> {
    let deadline = Instant::now() + timeout;
    let mut buf = Vec::with_capacity(64);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        let ms = remaining.as_millis().clamp(1, 1000) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
        if rc < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if rc == 0 {
            continue;
        }
        if pfd.revents & (libc::POLLIN | libc::POLLHUP) == 0 {
            break;
        }
        let mut chunk = [0u8; 64];
        let n = unsafe {
            libc::read(
                libc::STDIN_FILENO,
                chunk.as_mut_ptr().cast::<libc::c_void>(),
                chunk.len(),
            )
        };
        if n <= 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n as usize]);
        if let Some(rgb) = parse_osc11(&buf) {
            return Some(rgb);
        }
        if contains_osc_terminator(&buf) || buf.len() > 1024 {
            break;
        }
    }
    parse_osc11(&buf)
}

fn contains_osc_terminator(buf: &[u8]) -> bool {
    buf.contains(&0x07) || buf.windows(2).any(|pair| pair == [0x1b, b'\\'])
}

/// Parse a terminal reply to OSC 11, e.g.
/// `ESC ] 11 ; rgb:ffff/ffff/ffff ESC \` or `ESC ] 11 ; #fafafa BEL`.
pub fn parse_osc11(bytes: &[u8]) -> Option<(u8, u8, u8)> {
    let text = String::from_utf8_lossy(bytes);
    let start = text.find("]11;")?;
    let rest = &text[start + 4..];
    let end = rest
        .find('\x07')
        .or_else(|| rest.find("\x1b\\"))
        .or_else(|| rest.find('\x1b'))?;
    parse_color_spec(rest[..end].trim())
}

fn parse_hex_component(part: &str) -> Option<u8> {
    let part = part.trim();
    if part.is_empty() || part.len() > 4 || !part.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(part, 16).ok()?;
    let max = (1u32 << (4 * part.len() as u32)) - 1;
    Some(((value * 255 + max / 2) / max) as u8)
}

fn parse_color_spec(spec: &str) -> Option<(u8, u8, u8)> {
    let spec = spec.trim();
    if let Some(hex) = spec.strip_prefix('#') {
        let r = parse_hex_component(hex.get(0..hex.len() / 3)?)?;
        let third = hex.len() / 3;
        if hex.len() % 3 != 0 || !matches!(third, 2 | 4) {
            return None;
        }
        let g = parse_hex_component(hex.get(third..third * 2)?)?;
        let b = parse_hex_component(hex.get(third * 2..)?)?;
        return Some((r, g, b));
    }
    let rest = spec
        .strip_prefix("rgb:")
        .or_else(|| spec.strip_prefix("rgba:"))?;
    let mut parts = rest.split('/');
    let r = parse_hex_component(parts.next()?)?;
    let g = parse_hex_component(parts.next()?)?;
    let b = parse_hex_component(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((r, g, b))
}

fn colorfgbg_is_light() -> Option<bool> {
    let value = env::var("COLORFGBG").ok()?;
    let bg = value.rsplit(';').next()?.trim().parse::<u8>().ok()?;
    if bg < 16 {
        Some(matches!(bg, 7 | 9..=15))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: (u8, u8, u8) = (255, 255, 255);
    const BLACK: (u8, u8, u8) = (0, 0, 0);

    fn fg_roles(theme: &Theme) -> Vec<(&'static str, Color)> {
        vec![
            ("text", theme.text),
            ("text_soft", theme.text_soft),
            ("muted", theme.muted),
            ("accent", theme.accent),
            ("accent_alt", theme.accent_alt),
            ("green", theme.green),
            ("yellow", theme.yellow),
            ("red", theme.red),
            ("cyan", theme.cyan),
            ("border", theme.border),
        ]
    }

    fn ratio(fg: Color, bg: Color) -> f64 {
        color_contrast(fg, bg).expect("RGB color")
    }

    #[test]
    fn wcag_reference_ratios() {
        assert!((contrast_ratio(WHITE, WHITE) - 1.0).abs() < 1e-9);
        assert!((contrast_ratio(BLACK, WHITE) - 21.0).abs() < 1e-9);
        assert!((relative_luminance(WHITE) - 1.0).abs() < 1e-9);
        assert!(relative_luminance(BLACK).abs() < 1e-9);
    }

    #[test]
    fn caucasus_palette_contrasts_on_its_window_background() {
        let theme = Theme::caucasus();
        let bg = theme.panel_bg;
        for (name, fg) in fg_roles(&theme) {
            let ratio = ratio(fg, bg);
            let minimum = if name == "border" { 1.5 } else { 4.5 };
            assert!(
                ratio >= minimum,
                "caucasus {name} contrast {ratio:.2} on {bg:?} is below {minimum}"
            );
        }
        assert!(ratio(theme.on_accent, theme.accent) >= 4.5);
        assert_eq!(theme.kind, ThemeKind::Dark);
    }

    #[test]
    fn caucasus_light_palette_contrasts_on_its_window_background() {
        let theme = Theme::caucasus_light();
        let bg = theme.panel_bg;
        for (name, fg) in fg_roles(&theme) {
            let ratio = ratio(fg, bg);
            let minimum = if name == "border" { 3.0 } else { 4.5 };
            assert!(
                ratio >= minimum,
                "caucasus-light {name} contrast {ratio:.2} on {bg:?} is below {minimum}"
            );
        }
        for (name, fg, minimum) in [
            ("select_fg", theme.select_fg, 4.5),
            ("select_soft", theme.select_soft, 4.5),
            ("select_muted", theme.select_muted, 4.5),
            ("select_accent", theme.select_accent, 4.5),
            ("select_cyan", theme.select_cyan, 4.5),
            ("select_green", theme.select_green, 4.5),
            ("select_yellow", theme.select_yellow, 4.5),
            ("select_red", theme.select_red, 4.5),
            ("select_border", theme.select_border, 3.0),
        ] {
            let ratio = ratio(fg, theme.select_bg);
            assert!(
                ratio >= minimum,
                "caucasus-light {name} on select_bg contrast {ratio:.2} is below {minimum}"
            );
        }
        assert!(ratio(theme.on_accent, theme.accent) >= 4.5);
        assert_eq!(theme.kind, ThemeKind::Light);
    }

    #[test]
    fn selection_colors_contrast_with_selection_background() {
        for theme in [Theme::caucasus(), Theme::caucasus_light()] {
            let bg = theme.select_bg;
            for (name, fg, minimum) in [
                ("select_fg", theme.select_fg, 4.5),
                ("select_soft", theme.select_soft, 4.5),
                ("select_muted", theme.select_muted, 4.5),
                ("select_accent", theme.select_accent, 4.5),
                ("select_cyan", theme.select_cyan, 4.5),
                ("select_green", theme.select_green, 4.5),
                ("select_yellow", theme.select_yellow, 4.5),
                ("select_red", theme.select_red, 4.5),
                ("select_border", theme.select_border, 3.0),
            ] {
                let ratio = ratio(fg, bg);
                assert!(
                    ratio >= minimum,
                    "{name} contrast {ratio:.2} on selection background is below {minimum}"
                );
            }
        }
        // The highlight itself stays visible on both light and dark terminals.
        let bg = Theme::caucasus().select_bg;
        assert!(ratio(bg, Color::Rgb(255, 255, 255)) >= 3.0);
        assert!(ratio(bg, Color::Rgb(0, 0, 0)) >= 3.0);
    }

    #[test]
    fn on_accent_contrasts_with_accent_for_every_palette() {
        for theme in [Theme::caucasus(), Theme::caucasus_light()] {
            let ratio = ratio(theme.on_accent, theme.accent);
            assert!(
                ratio >= 4.5,
                "{:?} on_accent contrast {ratio:.2} is below 4.5",
                theme.kind
            );
        }
    }

    #[test]
    fn selection_mapping_replaces_palette_colors() {
        for theme in [Theme::caucasus(), Theme::caucasus_light()] {
            for (plain, expected) in [
                (theme.accent, theme.select_accent),
                (theme.accent_alt, theme.select_accent),
                (theme.cyan, theme.select_cyan),
                (theme.green, theme.select_green),
                (theme.yellow, theme.select_yellow),
                (theme.red, theme.select_red),
                (theme.muted, theme.select_muted),
                (theme.text_soft, theme.select_soft),
                (theme.border, theme.select_border),
                (theme.text, theme.select_fg),
            ] {
                let mapped = on_selection_for(
                    &theme,
                    Style::default()
                        .fg(plain)
                        .add_modifier(ratatui::style::Modifier::BOLD),
                );
                assert_eq!(mapped.bg, Some(theme.select_bg), "{:?}", theme.kind);
                assert_eq!(mapped.fg, Some(expected), "{:?} {plain:?}", theme.kind);
                assert!(
                    mapped.add_modifier.contains(ratatui::style::Modifier::BOLD),
                    "selection mapping must preserve modifiers"
                );
                // Calling it again is idempotent.
                let twice = on_selection_for(&theme, mapped);
                assert_eq!(twice.fg, mapped.fg);
                assert_eq!(twice.bg, mapped.bg);
                // Every mapped foreground is readable on the selection surface.
                let contrast = color_contrast(expected, theme.select_bg).unwrap();
                assert!(
                    contrast
                        >= if expected == theme.select_border {
                            3.0
                        } else {
                            4.5
                        },
                    "{:?} selection contrast {contrast:.2} too low",
                    theme.kind
                );
            }
            let default = on_selection_for(&theme, Style::default());
            assert_eq!(default.fg, Some(theme.select_fg));
            assert_eq!(default.bg, Some(theme.select_bg));
        }
    }

    #[test]
    fn parses_osc11_replies_in_common_formats() {
        assert_eq!(
            parse_osc11(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\"),
            Some((255, 255, 255))
        );
        assert_eq!(
            parse_osc11(b"\x1b]11;rgb:0000/0000/0000\x07"),
            Some((0, 0, 0))
        );
        assert_eq!(parse_osc11(b"\x1b]11;#1e1e2e\x07"), Some((30, 30, 46)));
        assert_eq!(
            parse_osc11(b"junk\x1b]11;rgb:f/8/0\x07tail"),
            Some((255, 136, 0))
        );
        assert_eq!(parse_osc11(b"\x1b]11;rgb:ffff/ffff/ffff"), None);
        assert_eq!(parse_osc11(b"no reply here"), None);
        assert_eq!(parse_osc11(b"\x1b]11;rgb:zz/00/00\x07"), None);
    }

    #[test]
    fn background_luminance_selects_light_or_dark_palette() {
        assert_eq!(theme_for_background(WHITE).kind, ThemeKind::Light);
        assert_eq!(theme_for_background((250, 250, 250)).kind, ThemeKind::Light);
        assert_eq!(theme_for_background((253, 246, 227)).kind, ThemeKind::Light);
        assert_eq!(
            theme_for_background((230, 230, 232)).panel_bg,
            Theme::caucasus_light().panel_bg
        );
        assert_eq!(theme_for_background(BLACK).kind, ThemeKind::Dark);
        assert_eq!(theme_for_background((30, 30, 30)).kind, ThemeKind::Dark);
        assert_eq!(theme_for_background((40, 44, 52)).kind, ThemeKind::Dark);
    }
    #[test]
    fn caucasus_palette_uses_supplied_colors() {
        let theme = Theme::caucasus();
        assert_eq!(theme.panel_bg, Color::Rgb(43, 48, 38)); // night-700
        assert_eq!(theme.text, Color::Rgb(217, 221, 208)); // paper-200
        assert_eq!(theme.select_bg, Color::Rgb(95, 111, 62)); // olive-600
        assert_eq!(theme.select_fg, Color::Rgb(244, 246, 238)); // paper-50
        assert_eq!(theme.border, Color::Rgb(74, 81, 67)); // night-500
        assert_eq!(theme.green, Color::Rgb(143, 160, 106)); // sage-400
        assert_eq!(theme.yellow, Color::Rgb(212, 176, 74)); // amber-300
        assert_eq!(theme.cyan, Color::Rgb(111, 176, 170)); // teal-300
    }

    #[test]
    fn custom_palette_parses_canonical_roles() {
        let text = r##"
            # my custom palette
            panel_bg = "#101418"
            text = #E0E4EA
            accent = #FFB000
            border = "#3A4450"
            select_bg = #334455
            select_fg = #FFFFFF
        "##;
        let theme = Theme::from_palette_text(text).expect("valid palette");
        assert_eq!(theme.panel_bg, Color::Rgb(16, 20, 24));
        assert_eq!(theme.text, Color::Rgb(224, 228, 234));
        assert_eq!(theme.accent, Color::Rgb(255, 176, 0));
        assert_eq!(theme.border, Color::Rgb(58, 68, 80));
        assert_eq!(theme.select_bg, Color::Rgb(51, 68, 85));
        assert_eq!(theme.select_fg, Color::Rgb(255, 255, 255));
        assert_eq!(theme.select_soft, theme.select_fg);
        // A dark accent gets a dark foreground so tabs stay readable.
        assert!(ratio(theme.on_accent, theme.accent) >= 4.5);
    }

    #[test]
    fn custom_palette_accepts_supplied_document_format() {
        let text = r#"
            night-900    = #1E221A   rgb(30,34,26)
            night-700    = #2B3026   rgb(43,48,38)
            olive-600    = #5F6F3E   rgb(95,111,62)
            sage-400     = #8FA06A   rgb(143,160,106)
            sage-300     = #A8BA84   rgb(168,186,132)
            slate-200    = #9DB4E0   rgb(157,180,224)
            amber-300    = #D4B04A   rgb(212,176,74)
            brick-300    = #D9705F   rgb(217,112,95)
            teal-300     = #6FB0AA   rgb(111,176,170)
            paper-50     = #F4F6EE   rgb(244,246,238)
            paper-100    = #E6E9DF   rgb(230,233,223)
            paper-200    = #D9DDD0   rgb(217,221,208)
            ink-muted    = #9AA08F   rgb(154,160,143)
            window background = night-700   #2B3026
            window text = paper-200   #D9DDD0
            input / list text = paper-100   #E6E9DF
            selection background = olive-600   #5F6F3E
            selection text = paper-50   #F4F6EE
            frame / border = night-500   #4A5143
            ok / success = sage-400   #8FA06A
            warning = amber-300   #D4B04A
            error / critical = brick-300   #D9705F
            night-500    = #4A5143
        "#;
        let theme = Theme::from_palette_text(text).expect("document palette");
        assert_eq!(theme.panel_bg, Color::Rgb(43, 48, 38));
        assert_eq!(theme.text, Color::Rgb(217, 221, 208));
        assert_eq!(theme.text_soft, Color::Rgb(230, 233, 223));
        assert_eq!(theme.muted, Color::Rgb(154, 160, 143));
        assert_eq!(theme.select_bg, Color::Rgb(95, 111, 62));
        assert_eq!(theme.select_fg, Color::Rgb(244, 246, 238));
        assert_eq!(theme.border, Color::Rgb(74, 81, 67));
        assert_eq!(theme.green, Color::Rgb(143, 160, 106));
        assert_eq!(theme.yellow, Color::Rgb(212, 176, 74));
        assert_eq!(theme.red, Color::Rgb(217, 112, 95));
        assert_eq!(theme.cyan, Color::Rgb(111, 176, 170));
        assert_eq!(theme.accent, Color::Rgb(168, 186, 132));
        assert_eq!(theme.accent_alt, Color::Rgb(157, 180, 224));
        // Automatic accents pick a readable foreground.
        assert!(ratio(theme.on_accent, theme.accent) >= 4.5);
        assert_eq!(theme.kind, ThemeKind::Dark);
    }

    #[test]
    fn palette_loader_and_resolver_handle_files_and_errors() {
        let dir = std::env::temp_dir().join(format!("dlp-tui-theme-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("custom.txt");
        std::fs::write(&path, "panel_bg = #101010\naccent = #00FF88\n").unwrap();
        let theme = Theme::from_palette_file(&path).expect("load palette");
        assert_eq!(theme.panel_bg, Color::Rgb(16, 16, 16));
        assert_eq!(theme.accent, Color::Rgb(0, 255, 136));
        let via_resolver =
            resolve_theme("custom", path.to_str().expect("utf-8 path")).expect("file wins");
        assert_eq!(via_resolver.accent, theme.accent);
        assert_eq!(
            resolve_theme("caucasus", "").unwrap().panel_bg,
            Theme::caucasus().panel_bg
        );
        assert_eq!(
            resolve_theme("", "").unwrap().panel_bg,
            Theme::caucasus().panel_bg
        );
        assert_eq!(
            resolve_theme("caucasus-light", "").unwrap().panel_bg,
            Theme::caucasus_light().panel_bg
        );
        // Removed generic dark/light names resolve to the Caucasus roles.
        assert_eq!(
            resolve_theme("dark", "").unwrap().panel_bg,
            Theme::caucasus().panel_bg
        );
        assert_eq!(
            resolve_theme("light", "").unwrap().panel_bg,
            Theme::caucasus_light().panel_bg
        );
        assert!(resolve_theme("universal", "").is_err());
        assert!(resolve_theme("nope", "").is_err());
        assert!(resolve_theme("missing-file.txt", "").is_err());
        assert!(Theme::from_palette_text("nothing here").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_desktop_color_scheme_hints_for_adaptation() {
        let light_tde = "[General]\nwindowBackground=230,230,232\nwindowForeground=28,32,24\n";
        let dark_tde = "[General]\nwindowBackground=#2b3026\nforeground=#d9ddd0\n";
        assert_eq!(kde_background_is_light(light_tde), Some(true));
        assert_eq!(kde_background_is_light(dark_tde), Some(false));
        assert_eq!(
            kde_background_is_light("[Other]\nwindowBackground=0,0,0\n"),
            None
        );
        assert_eq!(
            gtk_settings_are_light("gtk-application-prefer-dark-theme=1\n"),
            Some(false)
        );
        assert_eq!(
            gtk_settings_are_light("gtk-theme-name=Adwaita-dark\n"),
            Some(false)
        );
        assert_eq!(gtk_settings_are_light("gtk-theme-name=Adwaita\n"), None);
        assert_eq!(parse_rgb_setting("230,230,232"), Some((230, 230, 232)));
        assert_eq!(parse_rgb_setting("#E6E6E8"), Some((230, 230, 232)));
    }
}
