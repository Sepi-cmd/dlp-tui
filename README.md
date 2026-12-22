# dlp-tui

A keyboard-first terminal interface for `yt-dlp`, built in Rust with
[`ratatui`](https://ratatui.rs/), `crossterm` and `tokio`.

`dlp-tui` is **audio-first**: the default action downloads the best audio,
extracts it to Opus, embeds metadata and cover art, and records the result in
a download archive. Everything is configurable from the TUI with a live,
copyable command preview — there are no hidden `sh -c` invocations.

```
 ▣ dlp-tui  yt-dlp wrapper    ● yt-dlp 2025.04.30  ● ffmpeg 7.1.6
  1 Add   2 Batch   3 Queue   4 Options   5 Logs
┌ Add / Presets ──────────────────────────┐┌ Live command ──────────────────────┐
│▸ Source URL    https://…                ││$ yt-dlp --ignore-config -f bestau… │
│  Batch file    (none)                   ││  -x --audio-format opus …          │
│  Mode          ‹ Audio ›                ││                                    │
│  …                                      ││                                    │
└─────────────────────────────────────────┘└────────────────────────────────────┘
┌ Command preview · Add · URL · y copy · Y inspect ───────────────────────────────┐
└──────────────────────────────────────────────────────────────────────────────────┘
```

## Features

- **Five views**
  1. **Add / Presets** — URL or `.txt` batch file, mode, audio format/quality,
     resolution cap, container, exact format IDs, metadata/thumbnail toggles,
     output path/template, archive override, Fetch and Enqueue.
  2. **Batch Browser** — metadata scan results for channels, playlists, albums
     and batch files, with scroll, substring/word filter, multi-select,
     select-all, invert and per-entry queueing.
  3. **Queue & Progress** — parallel jobs (concurrency 1–4), live progress
     bars, speed/ETA/size, stage banners, cancel, retry, retry-all, pause,
     clear finished, and a detail panel with the exact running command.
  4. **Options & Raw Flags** — archive, concurrency, retries, sleeps, rate
     limit, cookies from browser/file, proxy, subtitles, SponsorBlock,
     chapters, sidecar thumbnail/info JSON, raw extra flags, templates and
     named presets.
  5. **Logs** — per-job and global output with tail-follow, scrolling and
     scope cycling.
- **All download modes**: Audio, Video + Audio, Video Only, and
  Subtitles/Meta Only.
- **Format Inspector** for single videos: inspect every reported format and
  pin exact video/audio format IDs.
- **Always-visible command preview**, one-key copy (`y`), and a scrollable
  full-command overlay (`Y`). Generated commands start with
  `yt-dlp --ignore-config`; extra flags are POSIX shell-word split and placed
  before the target; targets are appended last as `-- <url>`.
- **Process-group cancellation**: every child runs in its own process group;
  cancelling sends `SIGTERM` to the whole group and `SIGKILL` after 3 seconds,
  so `ffmpeg` helpers do not linger.
- **Adaptive themes**: the default `auto` palette probes the current terminal
  background (OSC 11, `COLORFGBG`, then desktop color settings) and selects
  **Caucasus Slopes Dark** (deep forest night surfaces, lit olive selection,
  sage accents, pale slate-blue links) or **Caucasus Slopes Light** (matching
  light window, text, link and selection roles). `caucasus` (dark) and
  `caucasus-light` can be pinned, and custom palette files loaded with
  `DLP_TUI_THEME=/path/to/palette.txt` or `theme_file` in `config.toml`.
  Selection rows use palette-specific contrast-checked colors. The former
  generic `dark`/`light` and `universal` themes were removed; `dark`/`light`
  resolve to the Caucasus palettes and `universal` migrates to `auto`.
- **Persistence**: settings and named presets in `config.toml`; download
  archive under the XDG data directory.
- **Safe terminal handling**: raw mode, alternate screen and bracketed paste
  are restored on normal exit, errors and panics. If `yt-dlp` or `ffmpeg` is
  missing at startup, the TUI still opens and displays actionable warnings.

## Requirements (Debian 13 "Trixie")

Runtime:

- `yt-dlp` in `PATH` (required for scanning and downloading; use a current
  upstream release — distro packages can be months behind YouTube changes)
- `ffmpeg` in `PATH` (required for audio extraction, merging, remuxing,
  thumbnail conversion/embedding; Subtitles/Meta Only mode can run without it;
  MP3 output uses the `libmp3lame` or `libshine` encoder)
- A JavaScript runtime supported by current `yt-dlp` — **Deno** recommended
  (`https://deno.com`), or Node.js — in `PATH` or `~/.local/bin`. Recent
  YouTube extraction/audio downloads can fail with `HTTP Error 403: Forbidden`
  when no runtime is found. `dlp-tui` automatically adds `~/.local/bin` to
  `PATH` and shows a startup warning if no runtime is detected.
- A UTF-8 terminal with at least **60 × 16** cells (larger layouts at
  108+ columns show side panels)
- Optional clipboard helpers: `wl-copy` (wl-clipboard), `xclip` or `xsel`.
  If none is available, copying falls back to the OSC 52 terminal escape.

Build:

- Rust toolchain (stable, 1.75 or newer; developed and tested with 1.100) and
  a C linker. Install with [rustup](https://rustup.rs/) if your distro's
  compiler is too old:

```bash
sudo apt update
sudo apt install build-essential pkg-config yt-dlp ffmpeg
sudo apt install wl-clipboard      # optional; or xclip / xsel

# If needed:
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

Debian's `yt-dlp` package can lag behind upstream site changes: on Debian 13,
`yt-dlp 2025.04.30` returned empty tab sections for YouTube Music channels
where upstream `2026.12.12` listed all uploads. If extraction or a channel scan
fails, install a fresher build, for example the official standalone binary:

```bash
mkdir -p "$HOME/.local/bin"
curl -L https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux \
  -o "$HOME/.local/bin/yt-dlp"
chmod a+rx "$HOME/.local/bin/yt-dlp"
# Ensure "$HOME/.local/bin" is in PATH and precedes /usr/bin, then verify:
command -v yt-dlp        # should print ~/.local/bin/yt-dlp
yt-dlp --version
ffmpeg -version
```

`dlp-tui` launches whichever `yt-dlp` resolves first in `PATH` and shows its
version in the header.

## Build and run

```bash
source "$HOME/.cargo/env"

cargo check                     # compile check
cargo test                      # unit tests
cargo clippy --all-targets      # lints
cargo build --release           # optimized binary at target/release/dlp-tui

./target/release/dlp-tui
```

Optional install:

```bash
install -Dm755 target/release/dlp-tui "$HOME/.local/bin/dlp-tui"
```

CLI flags are intentionally limited to help/version:

```bash
dlp-tui --help
dlp-tui --version
```

Any other argument is rejected with an error. All `yt-dlp` options are set in
the interface so the live command preview always matches what runs.

## Colors and themes

The default theme is `auto`: `dlp-tui` probes the current terminal background
(OSC 11, then `COLORFGBG`, then desktop/terminal color settings such as
KDE/TDE `kdeglobals` and GTK's dark preference) and picks **Caucasus Slopes
Dark** on dark terminals or **Caucasus Slopes Light** on light terminals. If
no hint is available it stays on Caucasus Slopes Dark instead of falling back
to a blue default. You can pin a palette instead:

```bash
./target/release/dlp-tui                              # default: auto-adapt to terminal
DLP_TUI_THEME=caucasus ./target/release/dlp-tui        # force Caucasus Slopes Dark
DLP_TUI_THEME=caucasus-light ./target/release/dlp-tui  # force Caucasus Slopes Light
```

### Custom themes

Point `DLP_TUI_THEME` at a palette file, or set `theme_file` in `config.toml`
(a non-empty `theme_file` overrides `theme`). You can also enter the path on
the **Options** tab; restart `dlp-tui` to apply palette changes:

```bash
DLP_TUI_THEME="$HOME/Загрузки/CaucasusSlopesDark-palette.txt" ./target/release/dlp-tui
```

```toml
theme = "auto"                                # auto | caucasus | caucasus-light
theme_file = "~/Загрузки/CaucasusSlopesDark-palette.txt"
```

Palette files are plain text with `name = #RRGGBB` (or `#RGB`) assignments.
Both ASCII role names and the supplied palette document format are accepted:

```text
panel_bg = #2B3026         # window background
text     = #D9DDD0         # main foreground
accent   = #A8BA84         # sage highlight
border   = #4A5143
select_bg = #5F6F3E        # selection background
select_fg = #F4F6EE        # selection text
```

The supplied `CaucasusSlopesDark-palette.txt` works as-is: `night-700` /
`window background` sets the panel background, `paper-200` / `window text` the
main text, `olive-600` / `selection background` the selection, `sage-300` the
accent, `slate-200` / `violet-300` the secondary accent, and `amber-300`,
`brick-300`, `teal-300` the status colors. Unspecified roles fall back to the
Caucasus palette; unreadable or empty palette files show a startup warning and
fall back to the default.

With `auto` (the default), `dlp-tui` asks the terminal for its background color
with an OSC 11 query, falls back to `COLORFGBG`, then to the desktop/terminal
color settings (KDE/TDE `kdeglobals`, GTK dark preference) for terminals such
as Trinity Konsole that do not answer OSC 11. Dark backgrounds select Caucasus
Slopes Dark; light backgrounds select the matching Caucasus Slopes Light
palette. If no hint is available it defaults to Caucasus Slopes Dark instead
of a light blue generic fallback. Foreground/background contrast is covered by
WCAG 2.x ratio checks in the unit tests for the built-in palettes and the
built Caucasus roles.

## Quick start

1. Start `dlp-tui`. On first run, set **Output directory** on tab 1
   (default: `~/Music/dlp-tui`, falling back to another configured music or
   download directory).
2. On **Add**, enter a video URL (row 1) or a batch file path (row 2).
3. Press **`g`** to fetch metadata:
   - a single video opens the **Format Inspector**; press `Esc` to close;
   - a playlist, channel, album, collection URL or `.txt` batch file fills
     the **Batch Browser** (tab 2). Check entries with `Space`, `a`, `i` or
     filter with `/`, then press `Enter` to queue each selected entry as its
     own job.
4. Or press **`s`** on tab 1 to enqueue immediately: a typed URL wins over a
   batch file when both are present.
5. Watch **Queue & Progress** (tab 3), cancel with `c`, retry with `r`/`R`,
   pause with `p`, or open logs for a job with `Enter`.
6. Review or adjust anything on **Options** (tab 4), including raw extra
   flags and presets. Settings are written to `config.toml` on quit, on
   preset save, and when the terminal disappears.
7. Press **`q`** to quit. If jobs are queued or running, a confirmation
   overlay asks before cancelling them.

## Download modes and option mapping

| Mode | Behaviour |
| --- | --- |
| **Audio** (default) | `-x` with `--audio-format` (`opus` default, or `m4a`, `flac`, `mp3`, `wav`, `best` to remux without re-encoding). `--audio-quality` accepts VBR `0`–`10` or a CBR target such as `128K`; it is omitted for lossless/`best` targets. Embedded metadata, thumbnail and `--convert-thumbnails jpg` are on by default. |
| **Video + Audio** | `bestvideo+bestaudio/best` with an optional height cap and `--merge-output-format` when a container is selected. Exact format IDs become `<video>+<audio>/<video>`. |
| **Video Only** | `bestvideo` with an optional height cap; a selected container is applied with `--remux-video`. |
| **Subtitles/Meta Only** | `--skip-download`; writes selected subtitles, thumbnail and/or info JSON. With nothing selected, info JSON is written so the job still produces a useful result. |

Other mappings:

- **Smart templates** (used when “Output template” is empty):
  - single track: `%(uploader)s/%(title)s.%(ext)s`
  - batch / collection: `%(uploader)s/%(title)s.%(ext)s` — every selected
    entry is saved as its own song file directly under the uploader folder,
    never grouped into an album folder or prefixed with track numbers.
    Set `output_template` or the batch template explicitly if you prefer
    numbered or album-grouped output.
- **Archive**: enabled by default under the XDG data directory.
  “Override archive this run” omits `--download-archive` for the current run
  and is never stored in presets. The archive path can be changed or the
  archive disabled entirely. `dlp-tui` keeps a `<archive>.files.json` sidecar
  mapping each archive entry to the final media path reported by yt-dlp; on
  startup (and before queueing when idle) it verifies the archive and removes
  records whose file is missing or unverified, so deleted/moved songs are
  downloaded again instead of being silently skipped. No media files are
  deleted by this check. After a job finishes, Jobs and their global logs
  remain until cleared with `X` on the Queue tab.
- **Subtitles**: manual and/or auto (`--write-subs`, `--write-auto-subs`),
  `--sub-langs`, and `--embed-subs` in downloadable modes. In
  Subtitles/Meta Only mode embedding is skipped because there is no media
  file to embed into.
- **SponsorBlock**: `remove` → `--sponsorblock-remove <categories>`,
  `mark` → `--sponsorblock-mark <categories>`; skipped in Subtitles/Meta Only
  mode.
- **Sidecars**: `--write-thumbnail`, `--write-info-json`, `--split-chapters`.
- **Network/queueing**: `--cookies-from-browser`, `--cookies`,
  `--proxy`, `--limit-rate`, `--retries`, `--fragment-retries`,
  `--sleep-interval`, `--sleep-requests`, and parallel jobs (1–4).
- **Raw extra flags**: split with POSIX shell-word rules (`shell-words`) and
  inserted after generated options, before the target. Invalid quoting is
  rejected before queueing or committing.
- **Targets**:
  - typed URL → `-- <url>` (playlists may expand)
  - selected batch entry → `[--parse-metadata <index>:playlist_index] --no-playlist -- <url>`
    (the scan position becomes `playlist_index`, so custom numbered batch
    templates get `01`, `02`, …; the default template ignores it)
  - batch file → `-a <expanded path>`
- **Progress protocol**: each job is launched with `--newline --color never`
  and a progress template that emits
  `DLP_PROGRESS|<status>|<downloaded>|<total>|<estimate>|<speed>|<eta>|<fragment_i>|<fragment_n>`.
  Those lines update progress bars; all other output is logged. Post-processing
  banners (e.g. `[ExtractAudio]`, `[Merger]`, `[EmbedThumbnail]`) update the
  visible stage.

## Keybindings

### Global

| Key | Action |
| --- | --- |
| `Tab` / `Shift+Tab` | Next / previous view (wraps) |
| `1` `2` `3` `4` `5` | Jump to Add, Batch, Queue, Options, Logs |
| `y` | Copy the live command preview to the clipboard (or OSC 52 fallback) |
| `Y` | Open the scrollable full-command overlay (`y` copies inside it) |
| `?` | Help overlay |
| `q` / `Ctrl+C` | Quit; asks for confirmation if jobs are queued or running |
| `Ctrl+Q` | Quit (same confirmation rule) |
| `Esc` | Close overlay, cancel edit, or clear the Batch filter |

Global shortcuts are handled outside overlays and text editors. While editing
a field, `Ctrl+C` cancels the edit instead of quitting; `Esc` does the same.

### Tab 1 · Add / Presets

| Key | Action |
| --- | --- |
| `j`/`k`, `↑`/`↓` | Move between rows |
| `h`/`l`, `←`/`→` | Cycle choices, toggle booleans, adjust audio quality (0–10) |
| `Enter` | Edit a text row (commit with `Enter`, cancel with `Esc`), or activate Fetch / Enqueue |
| `Space` | Toggle booleans and cycle choices |
| `g` | Fetch metadata/formats: single video → Format Inspector; collection/batch → Batch Browser |
| `s` | Enqueue the URL (or `-a` batch file) immediately |
| `v` | Reopen the Format Inspector for the last single-video scan |
| `y` / `Y` | Copy / inspect the live command |

### Tab 2 · Batch Browser

| Key | Action |
| --- | --- |
| `j`/`k`, `↑`/`↓`, `PgUp`/`PgDn`, `Home`/`End` | Move cursor through filtered entries |
| `Space` | Toggle selection of the entry under the cursor |
| `a` | Select all filtered entries |
| `i` | Invert selection among filtered entries |
| `/` | Edit filter (live while typing; `Enter` commits and trims; `Esc` restores) |
| `Enter` / `s` | Queue every selected entry as its own job and switch to Queue |
| `Esc` | Clear the active filter |

Filter terms are AND-ed. Multi-character terms match as substrings across
title, uploader, availability, `#index`, index and id; single-character terms
must start a word (so `chan a` finds “Chan A” without matching every title
containing an `a`).

### Tab 3 · Queue & Progress

| Key | Action |
| --- | --- |
| `j`/`k`, `↑`/`↓`, `PgUp`/`PgDn`, `Home`/`End` | Move cursor between jobs |
| `Enter` | Open Logs scoped to the selected job, with tail-follow |
| `c` | Cancel selected job: queued jobs stop immediately; running jobs get process-group `SIGTERM`, then `SIGKILL` after 3 s |
| `r` | Retry selected failed/cancelled job |
| `R` | Retry all failed/cancelled jobs |
| `X` | Clear finished jobs (completed, failed, cancelled) from the queue; global logs stay |
| `p` | Pause/resume dispatching queued jobs (running jobs continue) |

### Tab 4 · Options & Raw Flags

| Key | Action |
| --- | --- |
| `j`/`k`, `↑`/`↓`, `Home`/`End` | Move between option rows |
| `h`/`l`, `←`/`→` | Cycle choices/preset selector, adjust numbers, toggle booleans |
| `Enter` | Edit a text row; load selected preset on “Load preset”; save on “Save preset” |
| `Space` | Toggle booleans, cycle choices, step preset selector |

To save a preset: move to **Preset name**, press `Enter`, type a name, press
`Enter`; then move to **Save preset** and press `Enter`. Saving writes
`config.toml` immediately. Presets capture the whole profile except the
one-run archive override.

### Tab 5 · Logs

| Key | Action |
| --- | --- |
| `k`/`j`, `↑`/`↓`, `PgUp`/`PgDn` | Scroll older/newer; scrolling up pauses tail-follow |
| `g` / `G`, `Home` / `End` | Oldest line / newest line (resumes follow) |
| `h` / `l`, `←` / `→` | Cycle scope: All sources → each job |
| `Space` / `Enter` / `f` | Toggle tail-follow |

### Format Inspector

| Key | Action |
| --- | --- |
| `j`/`k`, `↑`/`↓`, `PgUp`/`PgDn`, `Home`/`End` | Move through formats (list scrolls) |
| `v` | Pin highlighted format as the exact video format ID; Audio / Subtitles-Meta modes switch to Video + Audio |
| `a` | Pin highlighted format as the exact audio format ID; Video Only / Subtitles-Meta switch to Video + Audio |
| `c` | Clear both pinned IDs and return to automatic selection |
| `Esc` / `Enter` / `q` | Close the inspector |

Format compatibility is enforced: audio-only formats cannot be pinned as
video and video-only formats cannot be pinned as audio.

### Overlays and text editor

- **Help**: `j`/`k`, `PgUp`/`PgDn`, `g`/`G`, `Space`; close with `Esc`, `Enter`,
  `q` or `?`.
- **Full command**: `j`/`k`, `PgUp`/`PgDn`, `g`/`G`; `y` copies; close with
  `Esc`, `Enter` or `q`.
- **Quit confirmation**: `y` or `Enter` quits and cancels active/queued jobs;
  `n` or `Esc` stays.
- **Editing any text field**: printable characters insert, `←`/`→` move,
  `Home`/`End` (or `Ctrl+A`/`Ctrl+E`) jump to the line ends,
  `Backspace`/`Delete` remove, `Ctrl+U`/`Ctrl+K` delete to line start/end,
  `Ctrl+W` deletes the previous word, bracketed paste is supported
  (newlines/tabs are flattened to spaces), `Enter` commits and `Esc` (or
  `Ctrl+C`) cancels. Validation errors keep the editor open with an
  explanation in the notice bar.

Footers are context-sensitive and wrap to two lines when needed; the command
preview and notice bar stay visible. Terminals smaller than 60 × 16 show a
“Terminal too small” message until resized.

## Files: config and archive

| What | Default location | Notes |
| --- | --- | --- |
| Config + presets | `~/.config/dlp-tui/config.toml` (via `dirs::config_dir()`) | Settings at top level, presets under `[presets.<name>]` |
| Download archive | `~/.local/share/dlp-tui/archive.txt` (via `dirs::data_dir()`) | Created on demand; overridable on Add/Options |
| Default output dir | `~/Music/dlp-tui` | Based on `dirs::audio_dir()`, then download dir, then home |

`config.toml` is human-readable TOML. Example excerpt:

```toml
theme = "auto"
theme_file = ""                # optional palette file; overrides theme
mode = "audio"
audio_format = "opus"          # opus | mp3 | m4a | flac | wav | best
audio_quality = "0"
embed_metadata = true
embed_thumbnail = true
convert_thumbnails_jpg = true
output_dir = "/home/user/Music/dlp-tui"
archive_enabled = true
archive_path = "/home/user/.local/share/dlp-tui/archive.txt"
concurrency = 2
retries = 10

[presets.Lossless]
mode = "audio"
audio_format = "flac"
audio_quality = "0"
# …
```

A malformed config is never overwritten on load: `dlp-tui` falls back to
defaults, opens normally, and shows a warning in the notice bar and Logs.
Out-of-range or invalid values (concurrency, retries, negative/NaN sleeps,
bad audio quality, empty required paths/templates) are repaired by
`sanitize()`.

## Project tree

```text
dlp-tui/
├── Cargo.toml
├── Cargo.lock
├── README.md
└── src/
    ├── main.rs          # CLI, terminal guard, panic hook, event loop, shutdown
    ├── app.rs           # Application state, input handling, events, previews, presets
    ├── archive.rs       # Download-archive verification and file-mapping sidecar
    ├── config.rs        # Settings/Config, load/save, paths, validation, tests
    ├── types.rs         # Modes, formats, jobs, progress, log types, tabs
    ├── events.rs        # AppEvent, JobOutcome, channel aliases
    ├── input.rs         # Unicode-aware single-line text editor
    ├── util.rs          # Shell quoting, width/truncation, wrapping, summaries
    ├── clipboard.rs     # wl-copy/xclip/xsel + OSC 52 base64 fallback
    ├── ytdlp.rs         # argv builders, metadata scan/JSON parsing, process groups
    └── ui/
        ├── mod.rs       # Layout, header/tabs, command strip, notice, footer
        ├── add.rs       # Tab 1: Add / Presets
        ├── batch.rs     # Tab 2: Batch Browser
        ├── queue.rs     # Tab 3: Queue & Progress
        ├── options.rs   # Tab 4: Options & Raw Flags
        ├── logs.rs      # Tab 5: Logs
        └── overlays.rs  # Help, Format Inspector, Full Command, Quit confirmation
```

`src/ytdlp.rs` and `src/app.rs` contain the bulk of the unit tests, including
argv generation for every mode, scan JSON parsing for single videos,
playlists and concatenated batch-file JSON, progress parsing, virtual-terminal
rendering across tabs/overlays/sizes, keyboard flows, config round-trips and
process-group cancellation.

## Troubleshooting

- **“yt-dlp was not found” / “ffmpeg was not found”** — install the packages
  above and ensure they are in `PATH` before launching `dlp-tui`. The header
  and Add side panel show tool versions or a missing-tool warning.
- **Yt-dlp extraction errors or an empty channel/playlist scan** — first
  upgrade `yt-dlp` (`yt-dlp -U` for the standalone binary, or install a fresh
  release via your package manager/pipx) and check `command -v yt-dlp`; a
  stale `/usr/bin/yt-dlp` earlier in `PATH` is used instead of `~/.local/bin`.
  Run `yt-dlp --flat-playlist --print title <URL>` in a terminal: if that is
  also empty, the site changed and `yt-dlp` needs updating; the Logs tab and
  job detail contain the full error and exit code.
- **`HTTP Error 403: Forbidden` / `No supported JavaScript runtime could be
  found` (including MP3 conversions)** — current `yt-dlp` releases need a
  JavaScript runtime for YouTube. Install Deno (`https://deno.com`) or Node.js
  so that `deno` or `node` is on `PATH` or in `~/.local/bin`, then verify with
  `deno --version` and `yt-dlp --js-runtimes deno -F <URL>`. `dlp-tui` adds
  `~/.local/bin` to `PATH` automatically and warns in the notice bar when no
  runtime is detected. A 403 can also be caused by a stale `yt-dlp`; keep it
  current (`yt-dlp -U`).
- **Channel scans show tabs instead of videos** — fixed in this version:
  yt-dlp reports channels as nested tab playlists (Videos, Shorts, …), and
  the scanner now flattens them recursively, inherits uploader/availability
  from the parent tab, and de-duplicates video IDs across tabs.
- **Theme file is ignored or rejected** — palette paths are read at startup;
  set `theme_file` in `config.toml` or `DLP_TUI_THEME=<path>` and restart.
  The file must contain at least one `name = #RRGGBB` assignment. Check the
  startup notice bar or Logs for the exact error; the default adaptive
  palette (Caucasus Slopes Dark on dark terminals, Caucasus Slopes Light on
  light terminals) is used when loading fails.
- **“Requested format is not available”** — a resolution cap or pinned format
  ID may not exist for that video. Open the Format Inspector (`g` or `v`) and
  press `c` to clear pinned IDs, or raise/clear the resolution cap on tab 1.
  Pinned IDs are passed verbatim.
- **A download is skipped immediately** — the URL is already in the archive
  and its recorded file still exists. Toggle “Override archive this run” on
  tab 1 (or tab 4) to ignore the archive for this run, or edit/remove the
  archive file. Stale records (missing/moved files and legacy entries without
  a file mapping) are pruned automatically on startup and before queueing.
- **Audio quality is rejected** — use a VBR integer `0`–`10` or a bitrate
  with `K`/`M` suffix and a non-zero value (for example `128K`, `320k`).
  Lossless (`flac`, `wav`) and `best` targets do not use the quality field.
- **Clipboard copy fails** — install `wl-clipboard` (Wayland) or `xclip` /
  `xsel` (X11). Without them, `dlp-tui` emits OSC 52 to the terminal; most
  modern terminals support it, but some (or tmux without clipboard
  configuration) may ignore it.
- **Copying a command from the preview** — the strip at the bottom truncates
  long commands horizontally; press `Y` for the scrollable full command, or
  `y` to copy it.
- **Broken config warning** — fix the TOML at
  `~/.config/dlp-tui/config.toml`; the existing file is left intact until you
  save settings or a preset from the TUI.
- **Terminal looks garbled after an abnormal termination** — `dlp-tui`
  restores raw mode, the alternate screen and bracketed paste on normal exit,
  errors and panics. If a launcher kills it with `SIGKILL`, run `reset` in
  that terminal.
- **Tiny window** — enlarge to at least 60 × 16; use at least 108–118 columns
  to see the side panels (live command/status on Add and profile on Options).
