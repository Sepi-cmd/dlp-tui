//! dlp-tui — a keyboard-first terminal front end for yt-dlp.

mod app;
mod archive;
mod clipboard;
mod config;
mod events;
mod input;
mod theme;
mod types;
mod ui;
mod util;
mod ytdlp;

use anyhow::Result;
use app::{App, Tools};
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, Event, EventStream};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use events::{AppEvent, EventRx};
use futures_util::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io::{self, Stdout};
use std::process::ExitCode;
use std::time::Duration;
use tokio::sync::mpsc;

const HELP_TEXT: &str = "\
dlp-tui — keyboard-first ratatui wrapper around yt-dlp

USAGE:
    dlp-tui [--help] [--version]

There are no command-line download flags: every yt-dlp option is set in the
interface and persisted to the config file.

  Add / Presets   paste a URL or .txt batch file; g fetches metadata, s queues
  Batch Browser   pick entries from a playlist, channel, album or batch file
  Queue/Progress  live progress, cancel, retry, pause, clear
  Options         formats, subtitles, SponsorBlock, cookies, proxy, presets,
                  raw extra flags and output templates
  Logs            per-job and global output with tail-follow

Config:  ~/.config/dlp-tui/config.toml
Archive: ~/.local/share/dlp-tui/archive.txt (default)
Requires yt-dlp (and ffmpeg for audio extraction / merging) in PATH.
";

/// Restores the terminal to a sane state. Safe to call from a panic hook and
/// from `Drop`; repeated calls are harmless.
fn restore_terminal() {
    let mut stdout = io::stdout();
    let _ = execute!(
        stdout,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
    let _ = disable_raw_mode();
    let _ = io::Write::flush(&mut stdout);
}

/// RAII guard that owns raw mode + the alternate screen.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen, EnableBracketedPaste) {
            let _ = disable_raw_mode();
            return Err(err);
        }
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Leave raw mode / the alternate screen before the default hook prints
        // the panic message, so the backtrace is readable.
        restore_terminal();
        previous(info);
    }));
}

fn print_version() {
    println!("dlp-tui {}", env!("CARGO_PKG_VERSION"));
}

fn handle_cli(args: &[String]) -> Option<ExitCode> {
    if args.is_empty() {
        return None;
    }
    let arg = args.first()?;
    match arg.as_str() {
        "-h" | "--help" => {
            print!("{HELP_TEXT}");
            Some(ExitCode::SUCCESS)
        }
        "-V" | "--version" => {
            print_version();
            Some(ExitCode::SUCCESS)
        }
        other => {
            eprintln!("dlp-tui: unknown argument '{other}'");
            eprintln!("Try 'dlp-tui --help'.");
            Some(ExitCode::FAILURE)
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = handle_cli(&args) {
        return code;
    }
    match run().await {
        Ok(exit_warning) => {
            if let Some(warning) = exit_warning {
                eprintln!("dlp-tui: {warning}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("dlp-tui: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<Option<String>> {
    install_panic_hook();

    // Include ~/.local/bin even when launched from a desktop entry with a
    // minimal PATH: upstream yt-dlp and its JavaScript runtime live there.
    ytdlp::ensure_user_bin_in_path();

    // Load config and probe external binaries before taking over the screen.
    let (cfg, config_warning) = config::load();
    let (ytdlp, ffmpeg) = tokio::join!(
        ytdlp::detect_tool(ytdlp::YTDLP_BIN),
        ytdlp::detect_tool(ytdlp::FFMPEG_BIN)
    );
    let tools = Tools { ytdlp, ffmpeg };
    let js_warning = if ytdlp::find_js_runtime().is_none() {
        Some(
            "No JavaScript runtime (deno/node) found in PATH — recent yt-dlp needs one for YouTube extraction; install Deno (e.g. into ~/.local/bin) if downloads fail with HTTP 403."
                .to_string(),
        )
    } else {
        None
    };

    let (tx, rx) = mpsc::unbounded_channel::<AppEvent>();

    let guard = TerminalGuard::enter()?;
    // Raw mode is active now, so an OSC 11 reply can be read without line
    // buffering and before the event stream starts consuming input.
    let (theme, theme_warning) = theme::detect(&cfg.settings.theme, &cfg.settings.theme_file);
    theme::set_theme(theme);
    let warnings: Vec<String> = [config_warning, theme_warning, js_warning]
        .into_iter()
        .flatten()
        .collect();
    let config_warning = (!warnings.is_empty()).then(|| warnings.join(" · "));
    let mut app = App::new(tools, cfg, config_warning, tx.clone());

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let result = event_loop(&mut terminal, &mut app, rx).await;

    // Always cancel running children and reap their tasks before the guard
    // restores the terminal, even when drawing failed.
    app.shutdown().await;

    drop(terminal);
    drop(guard);

    result?;
    Ok(app.exit_warning.take())
}

async fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
    mut rx: EventRx,
) -> Result<()> {
    let mut events = EventStream::new();
    let mut ticker = tokio::time::interval(Duration::from_millis(120));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;

        tokio::select! {
            biased;
            maybe_event = events.next() => {
                match maybe_event {
                    Some(Ok(event)) => match event {
                        Event::Key(key) => app.handle_key(key),
                        Event::Paste(text) => app.handle_paste(&text),
                        // A resize is picked up by the redraw at the top of the loop.
                        Event::Resize(_, _) | Event::FocusGained | Event::FocusLost | Event::Mouse(_) => {}
                    },
                    Some(Err(err)) => return Err(err.into()),
                    None => {
                        // Input stream closed (terminal gone): leave cleanly.
                        app.handle_terminal_closed();
                        break;
                    }
                }
            }
            Some(app_event) = rx.recv() => {
                app.handle_app_event(app_event);
                // Coalesce bursts of progress/log events into one redraw, but
                // cap the batch so a fast download cannot starve keyboard input.
                for _ in 0..128 {
                    match rx.try_recv() {
                        Ok(next) => app.handle_app_event(next),
                        Err(_) => break,
                    }
                }
            }
            _ = ticker.tick() => {
                app.tick = app.tick.wrapping_add(1);
            }
        }

        if app.should_quit {
            break;
        }
    }

    Ok(())
}
