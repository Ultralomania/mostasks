# mostasks
## COMPLETELY AI GENERATED
A keyboard-driven terminal app for studying: a task list organised in folders, a daily plan, a pomodoro timer, study-time stats with streaks, and built-in lofi radio.

```
╭ today · Sun 29 Nov ───────────────────────────── 0/2 done ╮╭ pomodoro ──────────────────────────── 25·5·15 ╮
│    1. ▶ Learn cuts #LP/Prolog             due 25/12 14:00 ││               FOCUS    ◉ ○ ○ ○                │
│    2. ○ Linear algebra hw #Math                           ││                                               │
│                                                           ││      ██████  ██████      ██████  ██████       │
│                                                           ││          ██  ██      ██  ██  ██  ██  ██       │
│                                                           ││      ██████  ██████      ██  ██  ██  ██       │
│                                                           ││      ██          ██  ██  ██  ██  ██  ██       │
│                                                           ││      ██████  ██████      ██████  ██████       │
│                                                           ││                                               │
│                                                           ││ ───────────────────────────────────────   0%  │
╰───────────────────────────────────────────────────────────╯│                                               │
╭ folders ───────────────────────────────── 4 open · 0 done ╮│            ▶ Learn cuts #LP/Prolog            │
│   ▾ LP  2                                             50m ││                due 25/12 14:00                │
│     ▾ Haskell  1                                      50m ││                                               │
│       ○ Haskell monads                                    ││          p pause  s skip  c config            │
│     ▾ Prolog  1                                           ││                                               │
│       ▶ Learn cuts ★                      due 25/12 14:00 │╰───────────────────────────────────────────────╯
│   ▾ Math  1                                        1h 23m │╭ study time ───────────────────── t  by folder ╮
│ ▌   ○ Linear algebra hw ★                                 ││ Today      50m                         ██     │
│   ○ Groceries                                             ││ This week  2h 13m                      ██ ▃▃  │
│                                                           ││ Lifetime   2h 13m                      ██ ██  │
│                                                           ││ Streak     2 days       ▁▁ ▁▁ ▁▁ ▁▁ ▁▁ ██ ██  │
│                                                           ││                         Mo Tu We Th Fr Sa Su  │
│                                                           │╰───────────────────────────────────────────────╯
│                                                           │╭ radio ──────────────────────────────── ● live ╮
│                                                           ││ ▄▃▂▁▇ Lofi Hip Hop · laut.fm                  │
│                                                           ││ ♪ Kupla - Owls of the Night                   │
│                                                           ││ vol ▮▮▮▮▮▮▯▯▯▯  60%                r stations │
╰───────────────────────────────────────── v  see all tasks ╯╰───────────────────────────────────────────────╯
```

## Features

- **Folders.** Tag a task with `#LP/Prolog` and it goes into an `LP ▸ Prolog` folder tree. Each folder shows how much time you've spent on it.
- **Today list.** Pick the tasks you want to do today and put them in your own order. At midnight, finished tasks drop off and unfinished ones carry over.
- **All tasks view.** Switch the folder tree to a flat list of every task with one key.
- **Deadlines (optional).** For example `25/12 14:00`. They turn yellow, then orange, then red as the deadline gets closer or passes.
- **Pomodoro timer.** Focus, short break and long break. Finishing or switching tasks pauses or continues the current pomodoro instead of resetting it.
- **Study stats.** Time for today, this week and lifetime, a weekly chart, and a streak with a daily goal you choose. There's also a per-folder breakdown (today, week, total).
- **Radio.** Lofi and chill internet radio stations, played in the background through `mpv`.
- **No setup.** Everything is saved to a single JSON file, with no account and no server.

## Install

You need [Rust](https://rustup.rs) (stable, 1.88 or newer).

```bash
git clone https://github.com/<you>/mostasks.git
cd mostasks
cargo install --path .
```

This puts a `mostasks` binary in `~/.cargo/bin`, so you can start it from any folder by typing `mostasks`. To update later, pull the new code and run `cargo install --path .` again.

### Radio (optional)

The radio uses [mpv](https://mpv.io):

```bash
sudo apt install mpv        # Debian / Ubuntu / Mint
sudo pacman -S mpv          # Arch
brew install mpv            # macOS
```

The **Lofi Girl (YouTube)** station also needs an up-to-date [yt-dlp](https://github.com/yt-dlp/yt-dlp). Distro packages are often too old; `pipx install yt-dlp` gets the latest. All the other stations are plain internet radio and only need mpv.

### Portable build

To get one self-contained file that runs on basically any 64-bit Linux:

```bash
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
# → target/x86_64-unknown-linux-musl/release/mostasks
```

## Usage

The keys you can press are always shown at the bottom of the screen.

### Tasks

| Key | Action |
|---|---|
| `a` | Add a task. Inside a folder, that folder is filled in for you. In the Today pane, the new task goes straight into Today. |
| `e` | Edit the task (title, folders, deadline). On a folder: rename it. |
| `d` | Delete the task (asks for confirmation) |
| `x` | Mark done / reopen |
| `⏎` | Start focusing on the task, or pause if it's already active |
| `space` | Add to Today / remove from Today. On a folder: open or close it. |
| `m` | Reorder Today: pick the task up, move it with `↑` `↓`, drop it with `⏎` |
| `v` | Switch between the folder tree and all tasks |
| `tab` | Switch between the Today and folders panes |
| `↑` `↓` / `j` `k` | Move the cursor |
| `←` `→` / `h` `l` | Close or open a folder, or jump to the parent folder |

When adding or editing, write the title followed by its folders:

```
Learn cuts #LP/Prolog
Linear algebra homework #Math #uni
```

`tab` completes a folder name as you type it. Use `↑` `↓` to move to the **Deadline** field. It accepts `25/12`, `25/12 14:00`, `25/12/14:00`, `25/12/2027 09:00`, or just `18:00` (today). Leave it empty for no deadline. A date without a time means 23:59, and a date without a year means its next occurrence.

### Timer, stats and radio

| Key | Action |
|---|---|
| `p` | Play / pause. With nothing active, starts the selected task (or the first unfinished one in Today). |
| `s` | Skip to the next phase |
| `c` | Config: session lengths, streak goal, auto-start, bell, desktop notifications, show or hide completed tasks |
| `t` | Study time by folder |
| `r` | Radio stations: `⏎` play/stop, `←` `→` volume |
| `q` | Quit |

**Streak.** A day counts towards your streak once you've studied for at least the *streak goal* (set in config, default 30 minutes; 0 means any amount of study counts). Today never breaks your streak while it's still in progress.

**Pomodoro and tasks.** Marking the active task done pauses the timer and keeps the time left. Starting another task picks up where it left off, and so does switching tasks mid-session. Study time is always counted to the task you were actually working on.

## Data

Everything lives in one JSON file:

| OS | Default location |
|---|---|
| Linux | `~/.local/share/mostasks/data.json` |
| macOS | `~/Library/Application Support/mostasks/data.json` |

`mostasks --help` prints the exact path. To use a different file (for example in a synced folder, so several machines share the same tasks):

```bash
MOSTASKS_DATA=~/Dropbox/mostasks.json mostasks
```

The file is written atomically, and if it can't be read the app refuses to start rather than overwrite it.

### Custom radio stations

Edit the `stations` list in the data file (while mostasks isn't running):

```json
"stations": [
  { "name": "My station", "url": "https://example.com/stream.mp3" }
]
```

Anything mpv can play works: direct streams, playlists, and YouTube links (with yt-dlp).

## Development

```bash
cargo run              # run from source
cargo test             # run the tests
cargo test preview -- --ignored --nocapture   # print rendered screens to the terminal
```

| File | Contents |
|---|---|
| `src/model.rs` | Data types, saving and loading, parsing (tags, deadlines), stats |
| `src/app.rs` | App state, key handling, timer logic |
| `src/ui.rs` | Drawing with [ratatui](https://ratatui.rs) |
| `src/radio.rs` | Controls a background `mpv` over its JSON IPC socket |
| `src/input.rs` | The single-line text editor used in forms |
