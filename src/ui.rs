use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Position, Rect},
    style::{Color, Modifier, Style, Stylize},
    symbols::border,
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, List, ListItem, Padding, Paragraph},
};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Focus, FormKind, Mode, Phase, Row, StatsTab, TimerState};
use crate::input::Input;
use crate::model::{self, Stats, Task};
use crate::radio::RadioState;

// Tokyo Night inspired palette
const FG: Color = Color::Rgb(192, 202, 245);
const DIM: Color = Color::Rgb(86, 95, 137);
const FAINT: Color = Color::Rgb(59, 66, 97);
const SEL_BG: Color = Color::Rgb(41, 46, 66);
const ACCENT: Color = Color::Rgb(187, 154, 247);
const RED: Color = Color::Rgb(247, 118, 142);
const GREEN: Color = Color::Rgb(158, 206, 106);
const BLUE: Color = Color::Rgb(122, 162, 247);
const YELLOW: Color = Color::Rgb(224, 175, 104);
const CYAN: Color = Color::Rgb(125, 207, 255);
const ORANGE: Color = Color::Rgb(255, 158, 100);
const DARK: Color = Color::Rgb(26, 27, 38);

const TAG_COLORS: [Color; 8] = [
    CYAN,
    YELLOW,
    GREEN,
    ACCENT,
    ORANGE,
    BLUE,
    Color::Rgb(115, 218, 202),
    Color::Rgb(255, 117, 127),
];

fn tag_color(tag: &str) -> Color {
    // Subfolders share the colour of their root folder.
    let root = tag.split('/').next().unwrap_or(tag).to_lowercase();
    let h = root.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    TAG_COLORS[h as usize % TAG_COLORS.len()]
}

fn phase_color(p: Phase) -> Color {
    match p {
        Phase::Work => RED,
        Phase::Short => GREEN,
        Phase::Long => BLUE,
    }
}

fn panel(title: String, focused: bool) -> Block<'static> {
    panel_spans(vec![Span::raw(title)], focused)
}

/// Like `panel`, but the title can have differently styled parts.
fn panel_spans(mut title: Vec<Span<'static>>, focused: bool) -> Block<'static> {
    title.insert(0, Span::raw(" "));
    title.push(Span::raw(" "));
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if focused { ACCENT } else { FAINT }))
        .title(Line::from(title).style(Style::default().fg(if focused { ACCENT } else { DIM }).bold()))
}

fn key_hint(spans: &mut Vec<Span<'static>>, k: &'static str, d: &'static str) {
    spans.push(Span::styled(k, Style::default().fg(ACCENT)));
    spans.push(Span::styled(format!(" {d}  "), Style::default().fg(DIM)));
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let [main, status] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(f.area());
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(main);
    let today_h = (left.height * 2 / 5).max(5);
    let [today_area, tree_area] =
        Layout::vertical([Constraint::Length(today_h), Constraint::Min(0)]).areas(left);
    let [timer_area, stats_area, radio_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(7), Constraint::Length(5)]).areas(right);

    draw_today(f, app, today_area);
    draw_tree(f, app, tree_area);
    draw_timer(f, app, timer_area);
    draw_stats(f, app, stats_area);
    draw_radio(f, app, radio_area);
    draw_status(f, app, status);

    match app.mode {
        Mode::Form => draw_form(f, app),
        Mode::Settings => draw_settings(f, app),
        Mode::Radio => draw_radio_picker(f, app),
        Mode::FolderStats => draw_stats_popup(f, app),
        _ => {}
    }
}

// ---------------------------------------------------------------- task rows

fn truncate(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

fn deadline_style(dl: NaiveDateTime, now: NaiveDateTime, done: bool) -> Style {
    let left = dl - now;
    let c = if done {
        FAINT
    } else if left.num_seconds() < 0 {
        RED
    } else if left.num_hours() < 24 {
        ORANGE
    } else if left.num_days() < 3 {
        YELLOW
    } else {
        DIM
    };
    let s = Style::default().fg(c);
    if !done && left.num_seconds() < 0 { s.bold() } else { s }
}

struct RowOpts {
    indent: usize,
    number: Option<usize>,
    show_tags: bool,
    today_mark: bool,
    selected: bool,
}

fn task_line(app: &App, t: &Task, width: usize, o: RowOpts) -> Line<'static> {
    let now = Local::now().naive_local();
    let is_active = app.timer.task == Some(t.id);
    let (mark, mark_style) = if t.done {
        ("✔ ", Style::default().fg(GREEN))
    } else if is_active {
        ("▶ ", Style::default().fg(phase_color(app.timer.phase)).bold())
    } else {
        ("○ ", Style::default().fg(DIM))
    };

    // right-aligned part: deadline and time spent
    let mut right: Vec<Span<'static>> = Vec::new();
    if let Some(dl) = t.deadline {
        let overdue = !t.done && dl < now;
        let text = format!("{}{}", if overdue { "overdue " } else { "due " }, model::fmt_deadline(dl, now));
        right.push(Span::styled(text, deadline_style(dl, now, t.done)));
    }
    let spent = app.task_spent(t);
    if spent > 0 {
        if !right.is_empty() {
            right.push(Span::raw("  "));
        }
        let style = Style::default().fg(if is_active { phase_color(app.timer.phase) } else { DIM });
        right.push(Span::styled(format!("{:>7}", model::fmt_duration(spent)), style));
    }
    let right_w: usize = right.iter().map(|s| s.width()).sum::<usize>() + usize::from(!right.is_empty());

    let number = o.number.map(|n| format!("{n:>2}. ")).unwrap_or_default();
    let mut spans = vec![
        Span::styled(if o.selected { "▌ " } else { "  " }, Style::default().fg(ACCENT)),
        Span::raw(" ".repeat(o.indent)),
        Span::styled(number, Style::default().fg(FAINT)),
        Span::styled(mark, mark_style),
    ];
    let mut used: usize = spans.iter().map(|s| s.width()).sum();
    let avail = width.saturating_sub(used + right_w);

    let title_style = if t.done {
        Style::default().fg(DIM).add_modifier(Modifier::CROSSED_OUT)
    } else if is_active {
        Style::default().fg(FG).bold()
    } else {
        Style::default().fg(FG)
    };
    let title = truncate(&t.title, avail.max(4));
    used += title.width();
    spans.push(Span::styled(title, title_style));

    let mut extras: Vec<(String, Color)> = Vec::new();
    if o.today_mark && app.is_today(t.id) {
        extras.push((" ★".to_string(), YELLOW));
    }
    if o.show_tags {
        for tag in &t.tags {
            extras.push((format!(" #{tag}"), if t.done { FAINT } else { tag_color(tag) }));
        }
    }
    for (s, c) in extras {
        if used + s.width() + right_w > width {
            break;
        }
        used += s.width();
        spans.push(Span::styled(s, Style::default().fg(c)));
    }

    spans.push(Span::raw(" ".repeat(width.saturating_sub(used + right_w) + usize::from(!right.is_empty()))));
    spans.extend(right);
    Line::from(spans)
}

fn empty_message(f: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let h = lines.len() as u16;
    let y = area.y + area.height.saturating_sub(h) / 2;
    f.render_widget(
        Paragraph::new(lines).alignment(Alignment::Center),
        Rect { y, height: h.min(area.height), ..area },
    );
}

fn draw_today(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Today;
    let total = app.data.today.len();
    let done = app.data.today.iter().filter(|&&id| app.task(id).is_some_and(|t| t.done)).count();
    let now = Local::now();
    let mut title = vec![Span::raw(format!("today · {} · ", now.format("%a %d %b")))];
    title.push(Span::styled(now.format("%H:%M:%S").to_string(), Style::default().fg(FG)));
    if let Some(b) = app.battery {
        let color = match b.percent {
            0..=15 if !b.charging => RED,
            16..=30 if !b.charging => YELLOW,
            _ => GREEN,
        };
        title.push(Span::raw(" · "));
        title.push(Span::styled(
            format!("battery {}%{}", b.percent, if b.charging { " charging" } else { "" }),
            Style::default().fg(color),
        ));
    }
    let block = panel_spans(title, focused)
        .title(
            Line::from(Span::styled(
                format!(" {done}/{total} done "),
                Style::default().fg(if total > 0 && done == total { GREEN } else { DIM }),
            ))
            .right_aligned(),
        )
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if total == 0 {
        empty_message(
            f,
            inner,
            vec![
                Line::from(Span::styled("Nothing planned for today", Style::default().fg(FG).bold())),
                Line::from(vec![
                    Span::styled("pick tasks in the folders below with ", Style::default().fg(DIM)),
                    Span::styled("space", Style::default().fg(ACCENT).bold()),
                ]),
            ],
        );
        return;
    }

    let width = inner.width as usize;
    let selected = app.today_state.selected();
    let items: Vec<ListItem> = app
        .data
        .today
        .iter()
        .enumerate()
        .filter_map(|(i, &id)| {
            let t = app.task(id)?;
            let sel = focused && selected == Some(i);
            let opts = RowOpts {
                indent: 0,
                number: Some(i + 1),
                show_tags: true,
                today_mark: false,
                selected: sel,
            };
            let mut line = task_line(app, t, width, opts);
            if sel && app.grabbing {
                line.spans[0] = Span::styled("↕ ", Style::default().fg(YELLOW).bold());
            }
            Some(ListItem::new(line))
        })
        .collect();
    let hl = if app.grabbing { Color::Rgb(62, 56, 40) } else if focused { SEL_BG } else { Color::Reset };
    let list = List::new(items).highlight_style(Style::default().bg(hl));
    f.render_stateful_widget(list, inner, &mut app.today_state);
}

fn draw_tree(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Tree;
    let all = app.data.all_tasks_view;
    let rows = app.tree_rows();
    let open = app.data.tasks.iter().filter(|t| !t.done).count();
    let done = app.data.tasks.len() - open;

    let switch = Line::from(vec![
        Span::styled(" v ", Style::default().fg(DARK).bg(if focused { ACCENT } else { DIM }).bold()),
        Span::styled(if all { " show folders " } else { " see all tasks " }, Style::default().fg(DIM)),
    ])
    .right_aligned();
    let block = panel(if all { "all tasks".into() } else { "folders".into() }, focused)
        .title(
            Line::from(vec![
                Span::styled(format!(" {open} open "), Style::default().fg(FG)),
                Span::styled(format!("· {done} done "), Style::default().fg(DIM)),
            ])
            .right_aligned(),
        )
        .title_bottom(switch)
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if rows.is_empty() {
        let lines = if app.data.tasks.is_empty() {
            vec![
                Line::from(Span::styled("No tasks yet", Style::default().fg(FG).bold())),
                Line::from(""),
                Line::from(vec![
                    Span::styled("press ", Style::default().fg(DIM)),
                    Span::styled("a", Style::default().fg(ACCENT).bold()),
                    Span::styled(" to add one — put it in a folder with #", Style::default().fg(DIM)),
                ]),
                Line::from(Span::styled("Learn cuts #LP/Prolog", Style::default().fg(CYAN))),
            ]
        } else {
            vec![Line::from(Span::styled("All tasks are done and hidden", Style::default().fg(DIM)))]
        };
        empty_message(f, inner, lines);
        return;
    }

    let width = inner.width as usize;
    let live = app.live_session();
    let folder_time = { let t = Local::now().date_naive(); model::folder_totals(&app.data, live.as_ref(), t, t.year()) };
    let selected = app.tree_state.selected();
    let items: Vec<ListItem> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| {
            let sel = focused && selected == Some(i);
            let line = match row {
                Row::Folder { path, depth, open, count } => {
                    let c = tag_color(path);
                    let mut spans = vec![
                        Span::styled(if sel { "▌ " } else { "  " }, Style::default().fg(ACCENT)),
                        Span::raw("  ".repeat(*depth)),
                        Span::styled(if *open { "▾ " } else { "▸ " }, Style::default().fg(DIM)),
                        Span::styled(model::folder_name(path).to_string(), Style::default().fg(c).bold()),
                        Span::styled(
                            if *count > 0 { format!("  {count}") } else { String::new() },
                            Style::default().fg(FAINT),
                        ),
                    ];
                    if let Some(t) = folder_time.get(path).filter(|t| t.total > 0) {
                        let time = format!("{:>7}", model::fmt_duration(t.total));
                        let used: usize = spans.iter().map(|s| s.width()).sum();
                        spans.push(Span::raw(" ".repeat(width.saturating_sub(used + time.width()))));
                        spans.push(Span::styled(time, Style::default().fg(c)));
                    }
                    Line::from(spans)
                }
                Row::Task { id, depth, .. } => {
                    let t = app.task(*id)?;
                    let opts = RowOpts {
                        indent: depth * 2,
                        number: None,
                        show_tags: all,
                        today_mark: true,
                        selected: sel,
                    };
                    task_line(app, t, width, opts)
                }
            };
            Some(ListItem::new(line))
        })
        .collect();
    let list = List::new(items).highlight_style(Style::default().bg(if focused { SEL_BG } else { Color::Reset }));
    f.render_stateful_widget(list, inner, &mut app.tree_state);
}

// ---------------------------------------------------------------- timer

const DIGITS: [[&str; 5]; 10] = [
    ["###", "#.#", "#.#", "#.#", "###"],
    ["##.", ".#.", ".#.", ".#.", "###"],
    ["###", "..#", "###", "#..", "###"],
    ["###", "..#", "###", "..#", "###"],
    ["#.#", "#.#", "###", "..#", "..#"],
    ["###", "#..", "###", "..#", "###"],
    ["###", "#..", "###", "#.#", "###"],
    ["###", "..#", "..#", "..#", "..#"],
    ["###", "#.#", "###", "#.#", "###"],
    ["###", "#.#", "###", "..#", "###"],
];
const COLON: [&str; 5] = [".", "#", ".", "#", "."];

fn glyph(c: char) -> &'static [&'static str; 5] {
    match c {
        '0'..='9' => &DIGITS[c as usize - '0' as usize],
        _ => &COLON,
    }
}

/// Renders `text` (digits and ':') as big block characters.
fn big_text(text: &str, px: usize, color: Color, colon_color: Color) -> Vec<Line<'static>> {
    let mut rows: Vec<Vec<Span>> = vec![Vec::new(); 5];
    let chars: Vec<char> = text.chars().collect();
    for (ci, c) in chars.iter().enumerate() {
        let g = glyph(*c);
        let col = if *c == ':' { colon_color } else { color };
        for (r, row) in g.iter().enumerate() {
            let mut s = String::new();
            for p in row.chars() {
                s.push_str(&if p == '#' { "█".repeat(px) } else { " ".repeat(px) });
            }
            rows[r].push(Span::styled(s, Style::default().fg(col)));
            if ci + 1 < chars.len() {
                rows[r].push(Span::raw(" ".repeat(px)));
            }
        }
    }
    rows.into_iter().map(Line::from).collect()
}

fn progress_bar(width: usize, ratio: f64, color: Color) -> Line<'static> {
    const PARTS: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let ratio = ratio.clamp(0.0, 1.0);
    let eighths = (ratio * width as f64 * 8.0).round() as usize;
    let full = eighths / 8;
    let part = eighths % 8;
    let mut filled = "█".repeat(full);
    filled.push_str(PARTS[part]);
    let used = full + usize::from(part > 0);
    Line::from(vec![
        Span::styled(filled, Style::default().fg(color)),
        Span::styled("─".repeat(width.saturating_sub(used)), Style::default().fg(FAINT)),
    ])
}

fn draw_timer(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.timer;
    let color = phase_color(t.phase);
    let idle = t.state == TimerState::Idle;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if idle { FAINT } else { color }))
        .title(Span::styled(" pomodoro ", Style::default().fg(if idle { DIM } else { color }).bold()))
        .title(
            Line::from(Span::styled(
                format!(
                    " {}·{}·{} ",
                    app.data.settings.work_min, app.data.settings.short_min, app.data.settings.long_min
                ),
                Style::default().fg(DIM),
            ))
            .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let secs = t.remaining.max(0.0).ceil() as u64;
    let clock = format!("{:02}:{:02}", secs / 60, secs % 60);
    let px = if inner.width as usize >= 4 * 7 + 4 + 6 { 2 } else { 1 };
    let blink_off = t.state == TimerState::Paused && (Local::now().timestamp_millis() / 600) % 2 == 0;
    let digit_color = match t.state {
        TimerState::Idle => FAINT,
        TimerState::Paused => DIM,
        TimerState::Running => color,
    };
    let colon_color = if blink_off { Color::Reset } else { digit_color };
    let big = big_text(&clock, px, digit_color, colon_color);

    let every = app.data.settings.long_every.max(1);
    let state_label = match t.state {
        TimerState::Idle => " READY ".to_string(),
        TimerState::Paused => format!(" {} · PAUSED ", t.phase.label()),
        TimerState::Running => format!(" {} ", t.phase.label()),
    };
    let pill_bg = if idle { FAINT } else if t.state == TimerState::Paused { DIM } else { color };
    let mut header = vec![
        Span::styled(state_label, Style::default().fg(DARK).bg(pill_bg).bold()),
        Span::raw("   "),
    ];
    for i in 0..every {
        let current = i == t.cycle_done && t.phase == Phase::Work && !idle;
        let (sym, c) = if i < t.cycle_done {
            ("●", RED)
        } else if current {
            ("◉", RED)
        } else {
            ("○", FAINT)
        };
        header.push(Span::styled(format!("{sym} "), Style::default().fg(c)));
    }

    let bar_w = (inner.width as usize).saturating_sub(8).min(44);
    let ratio = if t.length > 0.0 { 1.0 - t.remaining / t.length } else { 0.0 };
    let mut bar = progress_bar(bar_w, if idle { 0.0 } else { ratio }, color);
    bar.spans.push(Span::styled(
        format!(" {:>3.0}%", if idle { 0.0 } else { ratio.clamp(0.0, 1.0) * 100.0 }),
        Style::default().fg(DIM),
    ));

    let task_line = match app.active_task() {
        Some(task) => {
            let mut spans = vec![
                Span::styled(if t.phase == Phase::Work { "▶ " } else { "⏸ next: " }, Style::default().fg(color)),
                Span::styled(truncate(&task.title, inner.width as usize / 2), Style::default().fg(FG).bold()),
            ];
            for tag in task.tags.iter().take(2) {
                spans.push(Span::styled(format!(" #{tag}"), Style::default().fg(tag_color(tag))));
            }
            Line::from(spans)
        }
        None => Line::from(vec![
            Span::styled("no active task — select one and press ", Style::default().fg(DIM)),
            Span::styled("⏎", Style::default().fg(ACCENT).bold()),
        ]),
    };
    let deadline_line = app.active_task().and_then(|task| {
        let dl = task.deadline?;
        let now = Local::now().naive_local();
        Some(Line::from(Span::styled(
            format!("due {}", model::fmt_deadline(dl, now)),
            deadline_style(dl, now, false),
        )))
    });

    let mut hint = Vec::new();
    key_hint(&mut hint, "p", if t.state == TimerState::Running { "pause" } else { "play" });
    key_hint(&mut hint, "s", "skip");
    key_hint(&mut hint, "+/-", "1 min");
    key_hint(&mut hint, "c", "config");

    let has_dl = deadline_line.is_some();
    let needed = 9 + usize::from(has_dl);
    let spare = (inner.height as usize).saturating_sub(needed);
    let gap = |lines: &mut Vec<Line>, n: usize| {
        if spare >= n {
            lines.push(Line::from(""));
        }
    };
    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(header));
    gap(&mut lines, 1);
    lines.extend(big);
    gap(&mut lines, 2);
    lines.push(bar);
    gap(&mut lines, 3);
    lines.push(task_line);
    if let Some(l) = deadline_line {
        lines.push(l);
    }
    gap(&mut lines, 4);
    lines.push(Line::from(hint));
    let h = lines.len() as u16;
    let y = inner.y + inner.height.saturating_sub(h) / 2;
    f.render_widget(
        Paragraph::new(lines).alignment(Alignment::Center),
        Rect { y, height: h.min(inner.height), ..inner },
    );
}

// ---------------------------------------------------------------- stats

fn week_chart(stats: &Stats, height: usize) -> Vec<Line<'static>> {
    const LEVELS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let max = stats.week_days.iter().copied().max().unwrap_or(0).max(1);
    let mut lines = Vec::new();
    for row in 0..height {
        let from_bottom = height - 1 - row;
        let mut spans = Vec::new();
        for (d, &v) in stats.week_days.iter().enumerate() {
            let level = if v == 0 { 0 } else { ((v as f64 / max as f64) * (height * 8) as f64).round().max(1.0) as usize };
            let amt = level.saturating_sub(from_bottom * 8).min(8);
            let ch = if amt == 0 && from_bottom == 0 { "▁" } else { LEVELS[amt] };
            let c = if amt == 0 {
                FAINT
            } else if d == stats.today_idx {
                ACCENT
            } else if stats.goal_secs > 0 && v >= stats.goal_secs {
                GREEN
            } else {
                BLUE
            };
            spans.push(Span::styled(ch.repeat(2), Style::default().fg(c)));
            spans.push(Span::raw(" "));
        }
        lines.push(Line::from(spans));
    }
    let labels = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
    lines.push(Line::from(
        labels
            .iter()
            .enumerate()
            .flat_map(|(d, l)| {
                let st = if d == stats.today_idx { Style::default().fg(ACCENT).bold() } else { Style::default().fg(DIM) };
                [Span::styled(*l, st), Span::raw(" ")]
            })
            .collect::<Vec<_>>(),
    ));
    lines
}

fn draw_stats(f: &mut Frame, app: &App, area: Rect) {
    let live = app.live_session();
    let stats = model::compute_stats(&app.data, live.as_ref(), Local::now().date_naive());
    let block = panel("study time".into(), false)
        .title(
            Line::from(vec![
                Span::styled(" t ", Style::default().fg(DARK).bg(DIM).bold()),
                Span::styled(" by folder ", Style::default().fg(DIM)),
            ])
            .right_aligned(),
        )
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let row = |label: &'static str, value: String, color: Color| {
        Line::from(vec![
            Span::styled(format!("{label:<11}"), Style::default().fg(DIM)),
            Span::styled(value, Style::default().fg(color).bold()),
        ])
    };
    let mut streak = vec![
        Span::styled(format!("{:<11}", "Streak"), Style::default().fg(DIM)),
        Span::styled(
            format!("{} day{}", stats.streak, if stats.streak == 1 { "" } else { "s" }),
            Style::default().fg(ORANGE).bold(),
        ),
    ];
    let with_chart = inner.width >= 44;
    if stats.goal_secs > 0 && (!with_chart || inner.width >= 52) {
        let reached = stats.totals.today >= stats.goal_secs;
        let (text, c) = if reached {
            ("  ✓ goal met".to_string(), GREEN)
        } else {
            (
                format!("  {} to go", model::fmt_duration(stats.goal_secs - stats.totals.today)),
                DIM,
            )
        };
        streak.push(Span::styled(text, Style::default().fg(c)));
    }
    let summary = vec![
        row("Today", model::fmt_duration(stats.totals.today), ACCENT),
        row("This week", model::fmt_duration(stats.totals.week), BLUE),
        row("Lifetime", model::fmt_duration(stats.totals.total), CYAN),
        Line::from(streak),
    ];

    if with_chart {
        let [l, r] = Layout::horizontal([Constraint::Min(22), Constraint::Length(21)]).areas(inner);
        f.render_widget(Paragraph::new(summary), Rect { y: l.y + inner.height.saturating_sub(4) / 2, ..l });
        f.render_widget(Paragraph::new(week_chart(&stats, inner.height.saturating_sub(1).max(1) as usize)), r);
    } else {
        f.render_widget(Paragraph::new(summary), inner);
    }
}

fn bar(value: u64, max: u64, width: usize, color: Color) -> Vec<Span<'static>> {
    let filled = if value == 0 || max == 0 {
        0
    } else {
        (((value as f64 / max as f64) * width as f64).round() as usize).clamp(1, width)
    };
    vec![
        Span::styled("█".repeat(filled), Style::default().fg(color)),
        Span::styled("░".repeat(width - filled), Style::default().fg(FAINT)),
    ]
}

fn draw_stats_popup(f: &mut Frame, app: &mut App) {
    let live = app.live_session();
    let today = Local::now().date_naive();
    let year = app.stats_year;
    let ys = model::year_stats(&app.data, live.as_ref(), year);
    let first = model::first_year(&app.data, today.year());

    let area = centered(f.area(), 84.min(f.area().width), 30.min(f.area().height));
    f.render_widget(Clear, area);
    let block = popup_block("statistics", ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let w = inner.width as usize;
    let dim = Style::default().fg(DIM);
    let dim_bold = dim.bold();

    // Tabs on the left, the year picker on the right.
    let mut tabs = Vec::new();
    for (i, t) in StatsTab::ALL.iter().enumerate() {
        let style = if *t == app.stats_tab {
            Style::default().fg(Color::Black).bg(ACCENT).bold()
        } else {
            dim
        };
        tabs.push(Span::styled(format!(" {} {} ", i + 1, t.label()), style));
        tabs.push(Span::raw(" "));
    }
    let arrow = |on: bool, c: &'static str| Span::styled(c, Style::default().fg(if on { ACCENT } else { FAINT }).bold());
    let picker = vec![
        arrow(year > first, "◀ "),
        Span::styled(year.to_string(), Style::default().fg(FG).bold()),
        arrow(year < today.year(), " ▶"),
    ];
    let used: usize = tabs.iter().map(|s| s.width()).sum::<usize>() + picker.iter().map(|s| s.width()).sum::<usize>();
    tabs.push(Span::raw(" ".repeat(w.saturating_sub(used))));
    tabs.extend(picker);

    let avg = if ys.days_studied > 0 { ys.total / ys.days_studied as u64 } else { 0 };
    let mut summary = vec![
        Span::styled(model::fmt_duration(ys.total), Style::default().fg(GREEN).bold()),
        Span::styled(format!(" in {year}"), dim),
        Span::styled(format!(" · {} days", ys.days_studied), dim),
        Span::styled(format!(" · avg {}", model::fmt_duration(avg)), dim),
    ];
    if let Some((d, secs)) = ys.best_day {
        summary.push(Span::styled(
            format!(" · best {} {}", d.format("%d %b"), model::fmt_duration(secs)),
            dim,
        ));
    }
    if ys.longest_streak > 1 {
        summary.push(Span::styled(format!(" · streak {}d", ys.longest_streak), dim));
    }

    let sep = Line::from(Span::styled("─".repeat(w), Style::default().fg(FAINT)));
    let [main_area, keys_area] = Layout::vertical([Constraint::Min(0), Constraint::Length(2)]).areas(inner);
    let mut head = vec![Line::from(tabs), Line::from(summary), sep.clone()];
    let mut rows: Vec<Line> = Vec::new();
    let mut scroll_to: Option<usize> = None;

    match app.stats_tab {
        StatsTab::Days => {
            let goal = app.data.settings.streak_min as u64 * 60;
            head.push(Line::from(vec![
                Span::styled(format!("{:<12}", "DAY"), dim_bold),
                Span::styled(format!("TIME PER DAY  (goal {})", model::fmt_duration(goal)), dim_bold),
            ]));
            let past: Vec<&(NaiveDate, u64)> = ys.days.iter().filter(|(d, _)| *d <= today).rev().collect();
            let max = past.iter().map(|(_, s)| *s).max().unwrap_or(0).max(goal);
            let bar_w = w.saturating_sub(12 + 9 + 25).clamp(10, 50);
            for (d, secs) in past {
                let (d, secs) = (*d, *secs);
                let is_today = d == today;
                let met = goal > 0 && secs >= goal;
                let name_style = if is_today { Style::default().fg(ACCENT).bold() } else if secs == 0 { Style::default().fg(FAINT) } else { Style::default().fg(FG) };
                let mut line = vec![Span::styled(format!("{:<12}", d.format("%a %d %b")), name_style)];
                line.extend(bar(secs, max, bar_w, if met { GREEN } else if is_today { ACCENT } else { BLUE }));
                line.push(Span::styled(
                    format!("{:>9}", if secs == 0 { "·".to_string() } else { model::fmt_duration(secs) }),
                    Style::default().fg(if secs == 0 { FAINT } else { FG }),
                ));
                if met {
                    line.push(Span::styled("  ✓ goal", Style::default().fg(GREEN)));
                } else if secs > 0 && goal > 0 {
                    line.push(Span::styled(
                        format!("  {} short", model::fmt_duration(goal - secs)),
                        Style::default().fg(if is_today { DIM } else { YELLOW }),
                    ));
                }
                if is_today {
                    line.push(Span::styled("  today", dim));
                } else if d == today - chrono::Duration::days(1) {
                    line.push(Span::styled("  yesterday", dim));
                }
                rows.push(Line::from(line));
            }
        }
        StatsTab::Months => {
            head.push(Line::from(vec![
                Span::styled(format!("{:<6}", "MONTH"), dim_bold),
                Span::styled("TIME PER MONTH", dim_bold),
            ]));
            let max = ys.months.iter().copied().max().unwrap_or(0);
            let bar_w = w.saturating_sub(6 + 9 + 10).clamp(10, 50);
            for m in 0..12usize {
                let first_day = NaiveDate::from_ymd_opt(year, m as u32 + 1, 1).unwrap();
                let future = first_day > today;
                let current = first_day.year() == today.year() && first_day.month() == today.month();
                let secs = ys.months[m];
                let name_style = if current { Style::default().fg(ACCENT).bold() } else if future { Style::default().fg(FAINT) } else { Style::default().fg(FG) };
                let mut line = vec![Span::styled(format!("{:<6}", first_day.format("%b")), name_style)];
                line.extend(bar(secs, max, bar_w, if current { ACCENT } else { BLUE }));
                line.push(Span::styled(
                    format!("{:>9}", if secs == 0 { "·".to_string() } else { model::fmt_duration(secs) }),
                    Style::default().fg(if secs == 0 { FAINT } else { FG }),
                ));
                if ys.month_days[m] > 0 {
                    line.push(Span::styled(format!("  {}d", ys.month_days[m]), dim));
                }
                rows.push(Line::from(line));
            }
        }
        StatsTab::Weeks => {
            head.push(Line::from(vec![
                Span::styled(format!("{:<5}{:<8}", "WEEK", "FROM"), dim_bold),
                Span::styled("TIME PER WEEK", dim_bold),
            ]));
            let max = ys.weeks.iter().map(|w| w.secs).max().unwrap_or(0);
            let bar_w = w.saturating_sub(13 + 9 + 10).clamp(10, 50);
            for wk in &ys.weeks {
                let current = today >= wk.start && today < wk.start + chrono::Duration::days(7);
                let future = wk.start > today;
                if current {
                    scroll_to = Some(rows.len());
                }
                let name_style = if current { Style::default().fg(ACCENT).bold() } else if future { Style::default().fg(FAINT) } else { Style::default().fg(FG) };
                let mut line = vec![
                    Span::styled(format!("{:<5}", format!("W{:02}", wk.week)), name_style),
                    Span::styled(format!("{:<8}", wk.start.format("%d %b")), if future { Style::default().fg(FAINT) } else { dim }),
                ];
                line.extend(bar(wk.secs, max, bar_w, if current { ACCENT } else { BLUE }));
                line.push(Span::styled(
                    format!("{:>9}", if wk.secs == 0 { "·".to_string() } else { model::fmt_duration(wk.secs) }),
                    Style::default().fg(if wk.secs == 0 { FAINT } else { FG }),
                ));
                if wk.days > 0 {
                    line.push(Span::styled(format!("  {}d", wk.days), dim));
                }
                rows.push(Line::from(line));
            }
        }
        StatsTab::Folders => {
            let stats = model::folder_stats(&app.data, live.as_ref(), today, year);
            let col = 8usize;
            let bar_w = 10usize;
            let name_w = w.saturating_sub(col * 4 + bar_w + 1);
            let year_label = year.to_string();
            head.push(Line::from(vec![
                Span::styled(format!("{:<name_w$}", "FOLDER"), dim_bold),
                Span::styled(format!("{:>col$}", "today"), dim_bold),
                Span::styled(format!("{:>col$}", "week"), dim_bold),
                Span::styled(format!("{:>col$}", year_label), dim_bold),
                Span::styled(format!("{:>col$}", "total"), dim_bold),
                Span::styled(format!(" {:<bar_w$}", "share"), dim_bold),
            ]));
            let grand: u64 = stats.iter().filter(|r| r.depth == 0).map(|r| r.totals.year).sum::<u64>().max(1);
            if stats.is_empty() {
                rows.push(Line::from(Span::styled("Nothing tracked yet — focus on a task to start.", dim)));
            }
            let mut open_levels: Vec<bool> = Vec::new();
            for r in &stats {
                open_levels.truncate(r.depth);
                let mut prefix = String::new();
                for &open in open_levels.iter().skip(1) {
                    prefix.push_str(if open { "│ " } else { "  " });
                }
                if r.depth > 0 {
                    prefix.push_str(if r.last_child { "└ " } else { "├ " });
                }
                open_levels.push(!r.last_child);

                let none = r.path == model::NO_FOLDER;
                let name = truncate(model::folder_name(&r.path), name_w.saturating_sub(prefix.width() + 1));
                let pad = name_w.saturating_sub(prefix.width() + name.width());
                let color = if none { DIM } else { tag_color(&r.path) };
                let name_style = if r.depth == 0 { Style::default().fg(color).bold() } else { Style::default().fg(color) };
                let fmt = |s: u64| if s == 0 { "·".to_string() } else { model::fmt_duration(s) };
                let val = |s: u64, c: Color| Style::default().fg(if s == 0 { FAINT } else { c });
                let mut line = vec![
                    Span::styled(prefix, Style::default().fg(FAINT)),
                    Span::styled(name, name_style),
                    Span::raw(" ".repeat(pad)),
                    Span::styled(format!("{:>col$}", fmt(r.totals.today)), val(r.totals.today, ACCENT)),
                    Span::styled(format!("{:>col$}", fmt(r.totals.week)), val(r.totals.week, BLUE)),
                    Span::styled(format!("{:>col$}", fmt(r.totals.year)), val(r.totals.year, GREEN)),
                    Span::styled(format!("{:>col$}", fmt(r.totals.total)), val(r.totals.total, FG)),
                    Span::raw(" "),
                ];
                line.extend(bar(r.totals.year, grand, bar_w, color));
                rows.push(Line::from(line));
            }
        }
    }

    head.push(sep);
    let head_h = head.len() as u16;
    let [head_area, body_area] = Layout::vertical([Constraint::Length(head_h), Constraint::Min(0)]).areas(main_area);
    f.render_widget(Paragraph::new(head), head_area);

    let height = body_area.height as usize;
    if app.stats_jump {
        app.stats_jump = false;
        app.stats_scroll = match (app.stats_tab, scroll_to) {
            (StatsTab::Weeks, Some(i)) => i.saturating_sub(height / 2) as u16,
            _ => 0,
        };
    }
    let max_scroll = rows.len().saturating_sub(height) as u16;
    app.stats_scroll = app.stats_scroll.min(max_scroll);
    f.render_widget(Paragraph::new(rows).scroll((app.stats_scroll, 0)), body_area);

    let mut keys = Vec::new();
    key_hint(&mut keys, "←→", "year");
    key_hint(&mut keys, "tab", "view");
    if max_scroll > 0 {
        key_hint(&mut keys, "↑↓", "scroll");
    }
    key_hint(&mut keys, "esc", "close");
    f.render_widget(Paragraph::new(vec![Line::from(""), Line::from(keys)]), keys_area);
}

// ---------------------------------------------------------------- radio

fn volume_bar(v: u32, width: usize) -> Vec<Span<'static>> {
    let filled = (v as usize * width).div_ceil(100);
    vec![
        Span::styled("vol ", Style::default().fg(DIM)),
        Span::styled("▮".repeat(filled), Style::default().fg(ACCENT)),
        Span::styled("▯".repeat(width - filled), Style::default().fg(FAINT)),
        Span::styled(format!(" {v:>3}%"), Style::default().fg(DIM)),
    ]
}

/// A little animated equaliser shown while music plays.
fn equaliser() -> Span<'static> {
    const BARS: [char; 7] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇'];
    let t = (Local::now().timestamp_millis() / 200) as usize;
    let s: String = (0..5).map(|i| BARS[(t * (i + 3) + i * 5) % BARS.len()]).collect();
    Span::styled(s, Style::default().fg(GREEN))
}

fn draw_radio(f: &mut Frame, app: &App, area: Rect) {
    let r = &app.radio;
    let (state, color) = match &r.state {
        RadioState::Off => ("off", DIM),
        RadioState::Connecting => ("tuning in…", YELLOW),
        RadioState::Playing => ("live", GREEN),
        RadioState::Error(_) => ("error", RED),
    };
    let playing = r.state == RadioState::Playing;
    let block = panel("radio".into(), playing)
        .border_style(Style::default().fg(if playing { GREEN } else { FAINT }))
        .title(Line::from(Span::styled(format!(" ● {state} "), Style::default().fg(color))).right_aligned())
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let w = inner.width as usize;

    let mut first = Vec::new();
    match (&r.state, &r.station) {
        (RadioState::Error(e), _) => first.push(Span::styled(truncate(e, w), Style::default().fg(RED))),
        (RadioState::Off, _) => first.push(Span::styled("lofi & chill radio for studying", Style::default().fg(DIM))),
        (_, Some(st)) => {
            if playing {
                first.push(equaliser());
                first.push(Span::raw(" "));
            }
            first.push(Span::styled(truncate(&st.name, w.saturating_sub(6)), Style::default().fg(FG).bold()));
        }
        _ => {}
    }
    let second = match (&r.title, &r.state) {
        (Some(t), RadioState::Playing | RadioState::Connecting) => {
            Line::from(Span::styled(format!("♪ {}", truncate(t, w.saturating_sub(2))), Style::default().fg(CYAN)))
        }
        (None, RadioState::Connecting) if r.preparing() => Line::from(Span::styled(
            "setting up YouTube support (one-time download)…",
            Style::default().fg(YELLOW),
        )),
        (None, RadioState::Connecting) => Line::from(Span::styled("connecting to the stream…", Style::default().fg(DIM))),
        _ => Line::from(""),
    };
    let mut third = volume_bar(app.data.settings.radio_volume, 10);
    let mut hint = Vec::new();
    key_hint(&mut hint, "r", "stations");
    let used: usize = third.iter().map(|s| s.width()).sum::<usize>() + hint.iter().map(|s| s.width()).sum::<usize>();
    third.push(Span::raw(" ".repeat(w.saturating_sub(used - 2))));
    third.extend(hint);
    f.render_widget(Paragraph::new(vec![Line::from(first), second, Line::from(third)]), inner);
}

fn draw_radio_picker(f: &mut Frame, app: &App) {
    let stations = &app.data.stations;
    let area = centered(f.area(), 64, stations.len().max(1) as u16 + 7);
    f.render_widget(Clear, area);
    let block = popup_block("radio stations", GREEN);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines = vec![Line::from("")];
    if stations.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("  No stations — press ", Style::default().fg(DIM)),
            Span::styled("a", Style::default().fg(ACCENT).bold()),
            Span::styled(" to add a YouTube playlist or radio link", Style::default().fg(DIM)),
        ]));
    }
    for (i, st) in stations.iter().enumerate() {
        let sel = i == app.radio_sel;
        let current = app.radio.is_on() && app.radio.station.as_ref() == Some(st);
        let bg = if sel { SEL_BG } else { Color::Reset };
        let (mark, mc) = if current { ("▶ ", GREEN) } else { ("  ", DIM) };
        let name = truncate(&st.name, (inner.width as usize).saturating_sub(4));
        let pad = (inner.width as usize).saturating_sub(3 + name.width());
        lines.push(Line::from(vec![
            Span::styled(if sel { "▌" } else { " " }, Style::default().fg(ACCENT).bg(bg)),
            Span::styled(mark, Style::default().fg(mc).bg(bg)),
            Span::styled(name, Style::default().fg(if current { GREEN } else if sel { FG } else { DIM }).bg(bg).bold()),
            Span::styled(" ".repeat(pad), Style::default().bg(bg)),
        ]));
    }
    lines.push(Line::from(""));
    let mut vol = volume_bar(app.data.settings.radio_volume, 20);
    if app.radio.is_on() && app.radio.station.as_ref().is_some_and(|s| crate::ytdlp::is_youtube(&s.url)) {
        vol.push(Span::raw("    "));
        key_hint(&mut vol, "n", "next song");
    }
    lines.push(Line::from(vol));
    let mut keys = Vec::new();
    if let Some(i) = app.radio_confirm {
        let name = stations.get(i).map(|s| s.name.as_str()).unwrap_or("");
        keys.push(Span::styled(format!("Delete '{}'? ", truncate(name, 30)), Style::default().fg(RED).bold()));
        key_hint(&mut keys, "y", "yes");
        key_hint(&mut keys, "any key", "no");
    } else {
        key_hint(&mut keys, "⏎", "play/stop");
        key_hint(&mut keys, "←→", "vol");
        key_hint(&mut keys, "a", "add");
        key_hint(&mut keys, "e", "edit");
        key_hint(&mut keys, "d", "delete");
        key_hint(&mut keys, "esc", "close");
    }
    lines.push(Line::from(keys));
    f.render_widget(Paragraph::new(lines), inner);
}

// ---------------------------------------------------------------- status line

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let mut spans: Vec<Span<'static>> = vec![Span::raw(" ")];
    if let Mode::ConfirmDelete(id) = app.mode {
        let title = app.task(id).map(|t| t.title.clone()).unwrap_or_default();
        spans.push(Span::styled(format!("Delete '{title}'? "), Style::default().fg(RED).bold()));
        key_hint(&mut spans, "y", "yes");
        key_hint(&mut spans, "any other key", "no");
    } else if let Some(m) = &app.message {
        spans.push(Span::styled(m.text.clone(), Style::default().fg(if m.error { RED } else { FG })));
    } else if app.grabbing {
        spans.push(Span::styled("Moving task ", Style::default().fg(YELLOW).bold()));
        key_hint(&mut spans, "↑↓", "move it");
        key_hint(&mut spans, "⏎", "drop");
    } else if app.mode == Mode::Normal {
        key_hint(&mut spans, "a", "add");
        key_hint(&mut spans, "e", "edit");
        key_hint(&mut spans, "d", "delete");
        key_hint(&mut spans, "x", "done");
        key_hint(&mut spans, "⏎", "focus");
        match app.focus {
            Focus::Today => {
                key_hint(&mut spans, "␣", "unselect");
                key_hint(&mut spans, "m", "move up/down");
            }
            Focus::Tree => key_hint(&mut spans, "␣", "select for today"),
        }
        key_hint(&mut spans, "tab", "switch pane");
        key_hint(&mut spans, "q", "quit");
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ---------------------------------------------------------------- popups

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

fn popup_block(title: &str, color: Color) -> Block<'_> {
    Block::default()
        .borders(Borders::ALL)
        .border_set(border::ROUNDED)
        .border_style(Style::default().fg(color))
        .title(Span::styled(format!(" {title} "), Style::default().fg(color).bold()))
        .padding(Padding::horizontal(1))
}

/// Colours `#folder` words inline while typing.
fn highlight_tags(text: &str) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut word = String::new();
    let flush = |w: &mut String, spans: &mut Vec<Span<'static>>| {
        if w.is_empty() {
            return;
        }
        let style = match w.strip_prefix('#') {
            Some(tag) => Style::default().fg(tag_color(tag)),
            None => Style::default().fg(FG),
        };
        spans.push(Span::styled(std::mem::take(w), style));
    };
    for c in text.chars() {
        if c.is_whitespace() {
            flush(&mut word, &mut spans);
            spans.push(Span::raw(c.to_string()));
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut spans);
    spans
}

const LABEL_W: usize = 10;

/// The part of an input that fits in `width` columns, scrolled so the cursor stays visible,
/// and the cursor's column within it.
fn visible_input(input: &Input, width: usize) -> (String, u16) {
    let chars: Vec<char> = input.text.chars().collect();
    let cw = |c: &char| unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
    let mut start = 0;
    let before = |start: usize| chars[start..input.cursor].iter().map(cw).sum::<usize>();
    while start < input.cursor && before(start) + 1 > width {
        start += 1;
    }
    let mut out = String::new();
    let mut w = 0;
    for c in &chars[start..] {
        if w + cw(c) > width {
            break;
        }
        w += cw(c);
        out.push(*c);
    }
    (out, before(start) as u16)
}

fn draw_form(f: &mut Frame, app: &App) {
    let Some(form) = &app.form else { return };
    let single = form.fields.len() == 1;
    let (title, labels, placeholder): (&str, [&str; 2], &str) = match form.kind {
        FormKind::AddTask { today: true } => ("new task for today", ["Task", "Deadline"], "optional — dd/mm or dd/mm HH:MM"),
        FormKind::AddTask { today: false } => ("new task", ["Task", "Deadline"], "optional — dd/mm or dd/mm HH:MM"),
        FormKind::EditTask(_) => ("edit task", ["Task", "Deadline"], "optional — dd/mm or dd/mm HH:MM"),
        FormKind::RenameFolder(_) => ("rename folder", ["Folder", ""], ""),
        FormKind::AddStation => ("add station", ["Name", "Link"], "YouTube playlist / video / live, or a radio stream URL"),
        FormKind::EditStation(_) => ("edit station", ["Name", "Link"], "YouTube playlist / video / live, or a radio stream URL"),
    };
    let area = centered(f.area(), (f.area().width * 6 / 10).max(60), if single { 7 } else { 9 });
    f.render_widget(Clear, area);
    let block = popup_block(title, GREEN);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let avail = (inner.width as usize).saturating_sub(LABEL_W + 2);
    let mut cursor_x = 0;
    let mut lines = vec![Line::from("")];
    for (i, input) in form.fields.iter().enumerate() {
        let active = form.active == i;
        let (text, cx) = visible_input(input, avail);
        if active {
            cursor_x = cx;
        }
        let spans = if text.is_empty() && i == 0 && form.kind.is_station() {
            vec![Span::styled("optional — a name for the list", Style::default().fg(FAINT))]
        } else if text.is_empty() && i == 1 {
            vec![Span::styled(placeholder, Style::default().fg(FAINT))]
        } else if form.kind.is_station() {
            vec![Span::styled(text, Style::default().fg(FG))]
        } else {
            highlight_tags(&text)
        };
        let mut line = vec![
            Span::styled(
                format!("{:<LABEL_W$}", labels[i]),
                Style::default().fg(if active { ACCENT } else { DIM }).bold(),
            ),
            Span::styled("❯ ", Style::default().fg(if active { GREEN } else { FAINT }).bold()),
        ];
        line.extend(spans);
        lines.push(Line::from(line));
    }
    lines.push(Line::from(""));

    let dim = |t: &'static str| Line::from(Span::styled(t, Style::default().fg(DIM)));
    if let Some(e) = &form.error {
        lines.push(Line::from(Span::styled(e.clone(), Style::default().fg(RED))));
    } else if single {
        lines.push(dim("renames it for every task inside, e.g. LP/Prolog"));
    } else if form.kind.is_station() {
        lines.push(dim(if form.active == 0 {
            "leave empty to name it automatically"
        } else {
            "playlists loop and n skips a song · paste with ctrl+shift+v"
        }));
    } else if form.active == 0 {
        let cands = app.tag_candidates();
        let mut sugg = vec![Span::styled("folders: ", Style::default().fg(DIM))];
        if cands.is_empty() {
            let known = app.data.known_tags();
            if known.is_empty() {
                sugg.push(Span::styled("none yet — type #name or #name/sub", Style::default().fg(FAINT)));
            }
            for t in known.iter().take(10) {
                sugg.push(Span::styled(format!("#{t} "), Style::default().fg(FAINT)));
            }
        } else {
            for t in cands.iter().take(10) {
                sugg.push(Span::styled(format!("#{t} "), Style::default().fg(tag_color(t))));
            }
        }
        lines.push(Line::from(sugg));
    } else {
        lines.push(dim("e.g. 25/12 14:00 · 3/1 · 18:00 (today) · leave empty for none"));
    }

    let mut keys = Vec::new();
    key_hint(&mut keys, "⏎", "save");
    key_hint(&mut keys, "esc", "cancel");
    if !single {
        key_hint(&mut keys, "↑↓", "field");
    }
    if form.kind.is_task() {
        key_hint(&mut keys, "tab", "complete #folder");
    }
    lines.push(Line::from(keys));
    f.render_widget(Paragraph::new(lines), inner);

    let x = inner.x + LABEL_W as u16 + 2 + cursor_x;
    f.set_cursor_position(Position::new(
        x.min(inner.right().saturating_sub(1)),
        inner.y + 1 + form.active as u16,
    ));
}

fn draw_settings(f: &mut Frame, app: &App) {
    let s = &app.data.settings;
    let onoff = |b: bool| if b { "on".to_string() } else { "off".to_string() };
    let streak = if s.streak_min == 0 { "any time".to_string() } else { format!("{} min/day", s.streak_min) };
    let rows: [(&str, String, bool); crate::app::SETTINGS_ROWS] = [
        ("Focus length", format!("{} min", s.work_min), true),
        ("Short break", format!("{} min", s.short_min), true),
        ("Long break", format!("{} min", s.long_min), true),
        ("Long break every", format!("{} pomodoros", s.long_every), true),
        ("Streak goal", streak, true),
        ("Auto-start breaks", onoff(s.auto_start_breaks), false),
        ("Auto-start focus", onoff(s.auto_start_work), false),
        ("Sound", onoff(s.bell), false),
        ("Desktop notification", onoff(s.notify), false),
        ("Show completed tasks", onoff(s.show_done), false),
    ];
    let area = centered(f.area(), 54, rows.len() as u16 + 5);
    f.render_widget(Clear, area);
    let block = popup_block("config", CYAN);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines = vec![Line::from("")];
    for (i, (label, value, numeric)) in rows.iter().enumerate() {
        let sel = i == app.settings_sel;
        let bg = if sel { SEL_BG } else { Color::Reset };
        let arrow = |a: &'static str| Span::styled(a, Style::default().fg(if sel { ACCENT } else { FAINT }).bg(bg));
        let value_style = Style::default().fg(if sel { FG } else { DIM }).bg(bg).bold();
        let val = if *numeric {
            vec![arrow("◂ "), Span::styled(format!("{value:^14}"), value_style), arrow(" ▸")]
        } else {
            let c = if value == "on" { GREEN } else { DIM };
            vec![Span::styled(format!("  {value:^14}  "), value_style.fg(c))]
        };
        let lw = (inner.width as usize).saturating_sub(18);
        let mut spans = vec![Span::styled(
            format!("{}{label:<w$}", if sel { "▌" } else { " " }, w = lw.saturating_sub(1)),
            Style::default().fg(if sel { ACCENT } else { FG }).bg(bg),
        )];
        spans.extend(val);
        lines.push(Line::from(spans));
    }
    lines.push(Line::from(""));
    let mut keys = Vec::new();
    key_hint(&mut keys, "↑↓", "move");
    key_hint(&mut keys, "←→", "change");
    key_hint(&mut keys, "esc", "close");
    lines.push(Line::from(keys));
    f.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Data;
    use ratatui::{Terminal, backend::TestBackend, crossterm::event::{KeyCode, KeyEvent, KeyModifiers}};

    fn keys(app: &mut App, s: &str) {
        for c in s.chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
    }
    fn key(app: &mut App, k: KeyCode) {
        app.on_key(KeyEvent::new(k, KeyModifiers::NONE));
    }

    fn render(app: &mut App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buf = term.backend().buffer();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n")
            .collect()
    }

    fn sample() -> App {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("mostasks-test-{}-{n}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut app = App::new(Data::default(), path);
        app.data.settings.notify = false;
        app.data.settings.bell = false;
        app.focus = Focus::Tree;
        for (t, dl) in [
            ("Learn cuts #LP/Prolog", "25/12 14:00"),
            ("Haskell monads #LP/Haskell", ""),
            ("Linear algebra hw #Math", ""),
            ("Groceries", ""),
        ] {
            keys(&mut app, "a");
            app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
            keys(&mut app, t);
            if !dl.is_empty() {
                key(&mut app, KeyCode::Down);
                keys(&mut app, dl);
            }
            key(&mut app, KeyCode::Enter);
            assert_eq!(app.mode, Mode::Normal, "form should close");
        }
        app
    }

    #[test]
    fn tree_select_and_reorder() {
        let mut app = sample();
        // rows: LP, Haskell, monads, Prolog, cuts, Math, algebra, Groceries
        assert_eq!(app.tree_rows().len(), 8);
        key(&mut app, KeyCode::Home);
        keys(&mut app, "jj ");
        keys(&mut app, "jj ");
        assert_eq!(app.data.today.len(), 2);
        let first = app.data.today[0];
        // ← from a task: go to Prolog, collapse it, go up to LP, collapse it
        for _ in 0..4 {
            key(&mut app, KeyCode::Left);
        }
        assert!(app.data.collapsed.contains("LP"));
        assert!(app.data.collapsed.contains("LP/Prolog"));
        key(&mut app, KeyCode::Right);
        assert_eq!(app.tree_rows().len(), 7);
        key(&mut app, KeyCode::Left);
        assert_eq!(app.tree_rows().len(), 4);

        key(&mut app, KeyCode::Tab);
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
        assert_eq!(app.data.today[1], first);

        keys(&mut app, "v");
        assert_eq!(app.tree_rows().len(), 4);

        // adding inside a folder pre-fills it
        keys(&mut app, "v");
        key(&mut app, KeyCode::Home);
        keys(&mut app, "aRecursion");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.data.tasks.last().unwrap().tags, vec!["LP"]);

        keys(&mut app, "d");
        keys(&mut app, "y");
        assert_eq!(app.data.tasks.len(), 4);
    }

    #[test]
    fn done_pauses_and_next_task_continues_pomodoro() {
        let mut app = sample();
        let (a, b) = (app.data.tasks[0].id, app.data.tasks[1].id);
        app.focus = Focus::Today;
        app.data.today = vec![a, b];
        app.today_state.select(Some(0));
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.timer.state, TimerState::Running);
        app.timer.remaining = 600.0;

        keys(&mut app, "x");
        assert_eq!(app.timer.state, TimerState::Paused);
        assert_eq!(app.timer.task, None);
        assert_eq!(app.timer.remaining, 600.0);

        // `p` with no task attached picks the selected open task and resumes
        keys(&mut app, "j");
        keys(&mut app, "p");
        assert_eq!(app.timer.task, Some(b));
        assert_eq!(app.timer.state, TimerState::Running);
        assert!(app.timer.remaining <= 600.0 && app.timer.remaining > 599.0);

        // switching while paused keeps the progress too
        keys(&mut app, "p");
        app.timer.remaining = 300.0;
        app.focus = Focus::Tree;
        app.select_task_in_tree(a);
        keys(&mut app, "x"); // reopen a
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.timer.task, Some(a));
        assert_eq!(app.timer.state, TimerState::Running);
        assert!(app.timer.remaining <= 300.0 && app.timer.remaining > 299.0);
    }

    #[test]
    fn move_mode_reorders_today() {
        let mut app = sample();
        let ids: Vec<u64> = app.data.tasks.iter().map(|t| t.id).collect();
        app.data.today = ids[..3].to_vec();
        app.focus = Focus::Today;
        app.today_state.select(Some(0));
        keys(&mut app, "m");
        assert!(app.grabbing);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        assert!(!app.grabbing);
        assert_eq!(app.data.today, vec![ids[1], ids[2], ids[0]]);
        assert_eq!(app.today_state.selected(), Some(2));
        // Enter only dropped it; the timer was not started
        assert_eq!(app.timer.state, TimerState::Idle);

        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        assert_eq!(app.data.today, vec![ids[1], ids[0], ids[2]]);

        // from the folder tree, `m` jumps to the task in Today
        app.focus = Focus::Tree;
        app.select_task_in_tree(ids[2]);
        keys(&mut app, "m");
        assert_eq!(app.focus, Focus::Today);
        assert_eq!(app.today_state.selected(), Some(2));
        key(&mut app, KeyCode::Home);
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.data.today[0], ids[2]);
    }

    #[test]
    fn plus_minus_adjust_the_timer() {
        let mut app = sample();
        let full = app.timer.remaining;
        keys(&mut app, "++-+");
        assert_eq!(app.timer.remaining, full + 120.0);
        // the adjusted length is kept when the session starts
        app.focus = Focus::Today;
        app.data.today = vec![app.data.tasks[0].id];
        app.today_state.select(Some(0));
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.timer.state, TimerState::Running);
        assert!(app.timer.remaining > full + 119.0);
        keys(&mut app, "-");
        assert!(app.timer.remaining > full + 59.0 && app.timer.remaining <= full + 60.0);
        // can't go below a second; the phase then simply ends
        for _ in 0..60 {
            keys(&mut app, "-");
        }
        assert!(app.timer.remaining >= 1.0);
    }

    fn history(app: &mut App) {
        let today = Local::now().date_naive();
        for (days_ago, mins) in [(0, 40), (1, 221), (3, 90), (40, 120), (41, 30), (200, 60), (400, 75), (800, 20)] {
            app.data.sessions.push(crate::model::Session {
                task_id: 1,
                title: "x".into(),
                tags: vec!["Math".into()],
                date: today - chrono::Duration::days(days_ago),
                secs: mins * 60,
            });
        }
    }

    #[test]
    fn stats_popup_browses_years_months_and_weeks() {
        let mut app = sample();
        history(&mut app);
        app.data.settings.streak_min = 240;
        let this_year = Local::now().date_naive().year();
        keys(&mut app, "t");
        assert_eq!(app.mode, Mode::FolderStats);
        assert_eq!(app.stats_tab, crate::app::StatsTab::Days);
        let days = render(&mut app, 120, 40);
        assert!(days.contains("today") && days.contains("yesterday"), "{days}");
        assert!(days.contains("short"), "days under the goal show how far off they were");
        keys(&mut app, "3");
        let months = render(&mut app, 120, 40);
        assert!(months.contains(&this_year.to_string()) && months.contains("Jan") && months.contains("Dec"));
        key(&mut app, KeyCode::Right);
        assert_eq!(app.stats_year, this_year, "can't go past this year");
        key(&mut app, KeyCode::Left);
        assert_eq!(app.stats_year, this_year - 1);
        for _ in 0..10 {
            key(&mut app, KeyCode::Left);
        }
        assert_eq!(app.stats_year, this_year - 2, "stops at the first year with data");
        key(&mut app, KeyCode::BackTab);
        assert_eq!(app.stats_tab, crate::app::StatsTab::Weeks);
        assert!(render(&mut app, 120, 40).contains("W0"));
        keys(&mut app, "4");
        assert!(render(&mut app, 120, 40).contains("Math"));
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.mode, Mode::Normal);
        // reopening goes back to the current year
        keys(&mut app, "t");
        assert_eq!(app.stats_year, this_year);
    }

    #[test]
    fn stats_weeks_scroll_to_the_current_week() {
        let mut app = sample();
        history(&mut app);
        keys(&mut app, "t2");
        let out = render(&mut app, 120, 24);
        let w = Local::now().date_naive().iso_week().week();
        assert!(out.contains(&format!("W{w:02}")), "current week is visible:\n{out}");
    }

    #[test]
    fn running_pomodoro_is_not_reset_by_midnight() {
        let mut app = sample();
        let id = app.data.tasks[0].id;
        app.start_task_for_test(id);
        app.timer_remaining_for_test(900.0);
        app.cross_midnight_for_test();
        app.tick();
        assert_eq!(app.timer.state, crate::app::TimerState::Running);
        assert_eq!(app.timer.task, Some(id));
        assert!(app.timer.remaining < 900.0 && app.timer.remaining > 800.0, "{}", app.timer.remaining);
        assert_eq!(app.timer.pending_date, Local::now().date_naive());
    }

    #[test]
    fn pomodoro_survives_restart_on_the_same_day_only() {
        let mut app = sample();
        let id = app.data.tasks[0].id;
        app.start_task_for_test(id);
        app.timer_remaining_for_test(600.0);
        app.save_for_test();
        let path = app.path_for_test();

        let back = App::new(Data::load(&path).unwrap(), path.clone());
        assert_eq!(back.timer.task, Some(id));
        assert_eq!(back.timer.remaining, 600.0);
        assert_eq!(back.timer.state, crate::app::TimerState::Paused, "a running timer comes back paused");

        // a snapshot from yesterday is ignored
        let mut data = Data::load(&path).unwrap();
        data.timer.as_mut().unwrap().date = Local::now().date_naive() - chrono::Duration::days(1);
        let fresh = App::new(data, path);
        assert_eq!(fresh.timer.state, crate::app::TimerState::Idle);
        assert_eq!(fresh.timer.remaining, fresh.timer.length);
    }

    #[test]
    fn add_edit_delete_stations() {
        let mut app = sample();
        let n = app.data.stations.len();
        assert!(n > 0, "built-in stations are there");
        keys(&mut app, "r");
        keys(&mut app, "a");
        assert_eq!(app.mode, Mode::Form);
        // a link is required
        key(&mut app, KeyCode::Enter);
        assert!(app.form.as_ref().unwrap().error.is_some());
        assert_eq!(app.form.as_ref().unwrap().active, 1, "cursor jumps to the link field");
        keys(&mut app, "https://www.youtube.com/playlist?list=PL123");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.mode, Mode::Radio, "back in the station list");
        assert_eq!(app.data.stations.len(), n + 1);
        assert_eq!(app.data.stations[n].name, "YouTube playlist");
        assert_eq!(app.radio_sel, n);

        keys(&mut app, "e");
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        keys(&mut app, "My study mix");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.data.stations[n].name, "My study mix");

        // delete a built-in one; "no" keeps it
        app.radio_sel = 0;
        keys(&mut app, "dn");
        assert_eq!(app.data.stations.len(), n + 1);
        keys(&mut app, "dy");
        assert_eq!(app.data.stations.len(), n);
        assert_eq!(app.mode, Mode::Radio);

        // deleting everything sticks: the built-ins don't come back on restart
        app.data.stations.clear();
        app.save_for_test();
        let reloaded = App::new(crate::model::Data::load(&app.path_for_test()).unwrap(), app.path_for_test());
        assert!(reloaded.data.stations.is_empty());
    }

    #[test]
    fn bad_deadline_keeps_form_open() {
        let mut app = sample();
        keys(&mut app, "aThing");
        key(&mut app, KeyCode::Tab);
        keys(&mut app, "99/99");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.mode, Mode::Form);
        assert!(app.form.as_ref().unwrap().error.is_some());
    }

    #[test]
    #[ignore]
    fn preview() {
        let mut app = sample();
        app.data.sessions.push(crate::model::Session { task_id: 2, title: "x".into(), tags: vec!["LP/Haskell".into()], date: Local::now().date_naive(), secs: 3000 });
        app.data.sessions.push(crate::model::Session { task_id: 3, title: "x".into(), tags: vec!["Math".into()], date: Local::now().date_naive() - chrono::Duration::days(1), secs: 5000 });
        key(&mut app, KeyCode::Home);
        keys(&mut app, "jjjj ");
        keys(&mut app, "jj ");
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Enter);
        history(&mut app);
        keys(&mut app, "t");
        print!("@@DAYS\n{}", render(&mut app, 110, 32));
        keys(&mut app, "3");
        print!("@@MONTHS\n{}", render(&mut app, 110, 32));
        keys(&mut app, "h2");
        print!("@@WEEKS\n{}", render(&mut app, 110, 32));
        keys(&mut app, "4");
        print!("@@FOLDERS\n{}", render(&mut app, 110, 32));
        key(&mut app, KeyCode::Esc);
        print!("{}", render(&mut app, 130, 36));
        key(&mut app, KeyCode::Tab);
        keys(&mut app, "e");
        print!("{}", render(&mut app, 130, 36));
        key(&mut app, KeyCode::Esc);
        keys(&mut app, "vc");
        print!("{}", render(&mut app, 110, 30));
        key(&mut app, KeyCode::Esc);
        app.radio.station = Some(app.data.stations[1].clone());
        app.radio.state = RadioState::Playing;
        app.radio.title = Some("Kupla - Owls of the Night".into());
        print!("{}", render(&mut app, 110, 30));
        keys(&mut app, "r");
        print!("{}", render(&mut app, 110, 30));
        key(&mut app, KeyCode::Esc);
        keys(&mut app, "v");
        print!("{}", render(&mut app, 110, 30));
        keys(&mut app, "t");
        print!("{}", render(&mut app, 110, 30));
    }
}
