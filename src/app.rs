use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

use crate::input::Input;
use crate::model::{self, Data, Session, Task};
use crate::radio::Radio;
use crate::sound::{self, Chime};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Work,
    Short,
    Long,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Work => "FOCUS",
            Phase::Short => "SHORT BREAK",
            Phase::Long => "LONG BREAK",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StatsTab {
    Days,
    Weeks,
    Months,
    Folders,
}

impl StatsTab {
    pub const ALL: [StatsTab; 4] = [StatsTab::Days, StatsTab::Weeks, StatsTab::Months, StatsTab::Folders];

    pub fn label(self) -> &'static str {
        match self {
            StatsTab::Days => "Days",
            StatsTab::Weeks => "Weeks",
            StatsTab::Months => "Months",
            StatsTab::Folders => "Folders",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimerState {
    Idle,
    Running,
    Paused,
}

pub struct Timer {
    pub phase: Phase,
    pub state: TimerState,
    pub remaining: f64,
    pub length: f64,
    /// Focus sessions completed in the current long-break cycle.
    pub cycle_done: u32,
    pub task: Option<u64>,
    /// Focus seconds not yet written into the session log.
    pub pending: f64,
    pub pending_date: NaiveDate,
    last_tick: Instant,
    last_flush: Instant,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FormKind {
    AddTask { today: bool },
    EditTask(u64),
    RenameFolder(String),
    AddStation,
    EditStation(usize),
}

impl FormKind {
    pub fn is_task(&self) -> bool {
        matches!(self, FormKind::AddTask { .. } | FormKind::EditTask(_))
    }

    pub fn is_station(&self) -> bool {
        matches!(self, FormKind::AddStation | FormKind::EditStation(_))
    }
}

/// The add/edit popup: field 0 is the title (or folder name), field 1 the deadline.
pub struct Form {
    pub kind: FormKind,
    pub fields: Vec<Input>,
    pub active: usize,
    pub error: Option<String>,
    orig_deadline: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    Form,
    ConfirmDelete(u64),
    Settings,
    Radio,
    FolderStats,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Today,
    Tree,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Row {
    Folder { path: String, depth: usize, open: bool, count: usize },
    Task { id: u64, depth: usize, parent: String },
}

struct Completion {
    start: usize,
    partial: String,
    idx: usize,
}

pub struct Message {
    pub text: String,
    pub error: bool,
    at: Instant,
}

pub const SETTINGS_ROWS: usize = 10;

pub struct App {
    pub data: Data,
    path: PathBuf,
    pub timer: Timer,
    pub mode: Mode,
    pub form: Option<Form>,
    pub focus: Focus,
    pub today_state: ListState,
    pub tree_state: ListState,
    pub message: Option<Message>,
    pub settings_sel: usize,
    pub quit: bool,
    completion: Option<Completion>,
    pub radio: Radio,
    pub radio_sel: usize,
    pub stats_scroll: u16,
    pub battery: Option<crate::battery::Battery>,
    battery_read: Instant,
    pub stats_tab: StatsTab,
    pub stats_year: i32,
    /// Scroll the weeks list to the current week on the next draw.
    pub stats_jump: bool,
    /// A Today task picked up with `m`; arrows move it until it's dropped.
    pub grabbing: bool,
    /// Station index waiting for a y/n delete confirmation in the radio picker.
    pub radio_confirm: Option<usize>,
}

impl App {
    pub fn new(data: Data, path: PathBuf) -> Self {
        let yt_dir = path.parent().map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let length = data.settings.work_min as f64 * 60.0;
        let now = Instant::now();
        let mut app = Self {
            data,
            path,
            timer: Timer {
                phase: Phase::Work,
                state: TimerState::Idle,
                remaining: length,
                length,
                cycle_done: 0,
                task: None,
                pending: 0.0,
                pending_date: Local::now().date_naive(),
                last_tick: now,
                last_flush: now,
            },
            mode: Mode::Normal,
            form: None,
            focus: Focus::Tree,
            today_state: ListState::default(),
            tree_state: ListState::default(),
            message: None,
            settings_sel: 0,
            quit: false,
            completion: None,
            radio: Radio::new("mpv", &yt_dir),
            radio_sel: 0,
            stats_scroll: 0,
            battery: crate::battery::read(),
            battery_read: now,
            stats_tab: StatsTab::Days,
            stats_year: Local::now().date_naive().year(),
            stats_jump: false,
            grabbing: false,
            radio_confirm: None,
        };
        if !app.data.stations_seeded {
            if app.data.stations.is_empty() {
                app.data.stations = model::default_stations();
            }
            app.data.stations_seeded = true;
        }
        let tasks = &app.data.tasks;
        app.data.today.retain(|id| tasks.iter().any(|t| t.id == *id));
        app.restore_timer();
        app.roll_day();
        if !app.data.today.is_empty() {
            app.focus = Focus::Today;
        }
        app.today_state.select(Some(0));
        app.tree_state.select(Some(0));
        app.clamp();
        app
    }

    // ---------- helpers ----------

    pub fn info(&mut self, s: impl Into<String>) {
        self.message = Some(Message { text: s.into(), error: false, at: Instant::now() });
    }

    pub fn error(&mut self, s: impl Into<String>) {
        self.message = Some(Message { text: s.into(), error: true, at: Instant::now() });
    }

    fn save(&mut self) {
        self.data.timer = Some(self.snapshot());
        if let Err(e) = self.data.save(&self.path) {
            self.error(format!("save failed: {e}"));
        }
    }

    fn snapshot(&self) -> model::TimerSnapshot {
        let t = &self.timer;
        model::TimerSnapshot {
            date: Local::now().date_naive(),
            phase: match t.phase {
                Phase::Work => "work",
                Phase::Short => "short",
                Phase::Long => "long",
            }
            .into(),
            state: match t.state {
                TimerState::Idle => "idle",
                TimerState::Running => "running",
                TimerState::Paused => "paused",
            }
            .into(),
            remaining: t.remaining,
            length: t.length,
            cycle_done: t.cycle_done,
            task: t.task,
        }
    }

    /// Brings back the pomodoro from the last run if that was today. A timer that was
    /// running comes back paused, since nobody was studying while the app was closed.
    fn restore_timer(&mut self) {
        let Some(snap) = self.data.timer.clone() else { return };
        if snap.date != Local::now().date_naive() {
            return;
        }
        let phase = match snap.phase.as_str() {
            "short" => Phase::Short,
            "long" => Phase::Long,
            _ => Phase::Work,
        };
        let state = match snap.state.as_str() {
            "running" | "paused" => TimerState::Paused,
            _ => TimerState::Idle,
        };
        let t = &mut self.timer;
        t.phase = phase;
        t.state = state;
        t.length = snap.length.max(1.0);
        t.remaining = snap.remaining.clamp(1.0, t.length);
        t.cycle_done = snap.cycle_done;
        let tasks = &self.data.tasks;
        t.task = snap.task.filter(|id| tasks.iter().any(|x| x.id == *id && !x.done));
    }

    pub fn phase_len(&self, p: Phase) -> f64 {
        let s = &self.data.settings;
        60.0 * match p {
            Phase::Work => s.work_min,
            Phase::Short => s.short_min,
            Phase::Long => s.long_min,
        } as f64
    }

    pub fn task(&self, id: u64) -> Option<&Task> {
        self.data.tasks.iter().find(|t| t.id == id)
    }

    fn task_mut(&mut self, id: u64) -> Option<&mut Task> {
        self.data.tasks.iter_mut().find(|t| t.id == id)
    }

    pub fn active_task(&self) -> Option<&Task> {
        self.timer.task.and_then(|id| self.task(id))
    }

    pub fn is_today(&self, id: u64) -> bool {
        self.data.today.contains(&id)
    }

    /// Seconds spent on a task including the not-yet-flushed live time.
    pub fn task_spent(&self, t: &Task) -> u64 {
        let live = if self.timer.task == Some(t.id) { self.timer.pending as u64 } else { 0 };
        t.spent_secs + live
    }

    pub fn live_session(&self) -> Option<Session> {
        let t = self.active_task()?;
        if self.timer.pending < 1.0 {
            return None;
        }
        Some(Session {
            task_id: t.id,
            title: t.title.clone(),
            tags: t.tags.clone(),
            date: self.timer.pending_date,
            secs: self.timer.pending as u64,
        })
    }

    /// On a new day, finished tasks leave the plan and unfinished ones carry over.
    fn roll_day(&mut self) {
        let today = Local::now().date_naive();
        if self.data.today_date == Some(today) {
            return;
        }
        let tasks = &self.data.tasks;
        self.data.today.retain(|id| tasks.iter().any(|t| t.id == *id && !t.done));
        self.data.today_date = Some(today);
        self.clamp();
        self.save();
    }

    // ---------- tree ----------

    /// Rows of the bottom-left pane: folders with their tasks, or every task flat.
    pub fn tree_rows(&self) -> Vec<Row> {
        let show_done = self.data.settings.show_done;
        let mut tasks: Vec<&Task> =
            self.data.tasks.iter().filter(|t| show_done || !t.done).collect();
        tasks.sort_by_key(|t| (t.done, t.created, t.id));
        if self.data.all_tasks_view {
            return tasks
                .iter()
                .map(|t| Row::Task { id: t.id, depth: 0, parent: String::new() })
                .collect();
        }
        let set: HashSet<String> = tasks
            .iter()
            .flat_map(|t| t.tags.iter())
            .flat_map(|t| model::tag_prefixes(t))
            .collect();
        let mut folders: Vec<String> = set.into_iter().collect();
        folders.sort_by_key(|s| s.to_lowercase());
        let mut rows = Vec::new();
        self.walk("", 0, &folders, &tasks, &mut rows);
        rows
    }

    fn walk(&self, parent: &str, depth: usize, folders: &[String], tasks: &[&Task], out: &mut Vec<Row>) {
        for f in folders.iter().filter(|f| model::parent_of(f) == parent) {
            let open = !self.data.collapsed.contains(f);
            let count = tasks
                .iter()
                .filter(|t| !t.done && t.tags.iter().any(|x| model::in_folder(x, f)))
                .count();
            out.push(Row::Folder { path: f.clone(), depth, open, count });
            if open {
                self.walk(f, depth + 1, folders, tasks, out);
            }
        }
        let here = |t: &&&Task| {
            if parent.is_empty() { t.tags.is_empty() } else { t.tags.iter().any(|x| x == parent) }
        };
        for t in tasks.iter().filter(here) {
            out.push(Row::Task { id: t.id, depth, parent: parent.to_string() });
        }
    }

    pub fn selected_row(&self) -> Option<Row> {
        let i = self.tree_state.selected()?;
        self.tree_rows().into_iter().nth(i)
    }

    /// The task under the cursor in the focused pane.
    pub fn selected_task(&self) -> Option<u64> {
        match self.focus {
            Focus::Today => self.today_state.selected().and_then(|i| self.data.today.get(i).copied()),
            Focus::Tree => match self.selected_row() {
                Some(Row::Task { id, .. }) => Some(id),
                _ => None,
            },
        }
    }

    fn clamp(&mut self) {
        fn fit(state: &mut ListState, n: usize) {
            if n == 0 {
                state.select(None);
            } else {
                state.select(Some(state.selected().unwrap_or(0).min(n - 1)));
            }
        }
        let n = self.tree_rows().len();
        fit(&mut self.tree_state, n);
        fit(&mut self.today_state, self.data.today.len());
    }

    fn select_folder(&mut self, path: &str) {
        let pos = self
            .tree_rows()
            .iter()
            .position(|r| matches!(r, Row::Folder { path: p, .. } if p == path));
        match pos {
            Some(i) => self.tree_state.select(Some(i)),
            None => self.clamp(),
        }
    }

    /// Puts the tree cursor back on `prev` after the rows changed.
    fn reselect(&mut self, prev: Option<Row>) {
        let rows = self.tree_rows();
        let pos = match &prev {
            Some(Row::Folder { path, .. }) => {
                rows.iter().position(|r| matches!(r, Row::Folder { path: p, .. } if p == path))
            }
            Some(Row::Task { id, parent, .. }) => rows
                .iter()
                .position(|r| matches!(r, Row::Task { id: i, parent: p, .. } if i == id && p == parent))
                .or_else(|| rows.iter().position(|r| matches!(r, Row::Task { id: i, .. } if i == id))),
            None => None,
        };
        match pos {
            Some(i) => self.tree_state.select(Some(i)),
            None => self.clamp(),
        }
    }

    pub(crate) fn select_task_in_tree(&mut self, id: u64) {
        self.reselect(Some(Row::Task { id, depth: 0, parent: String::new() }));
    }

    fn move_cursor(state: &mut ListState, n: usize, delta: isize) {
        if n == 0 {
            return;
        }
        let cur = state.selected().unwrap_or(0) as isize;
        state.select(Some((cur + delta).clamp(0, n as isize - 1) as usize));
    }

    fn toggle_folder(&mut self, path: &str) {
        if !self.data.collapsed.remove(path) {
            self.data.collapsed.insert(path.to_string());
        }
        self.save();
        self.select_folder(path);
    }

    fn toggle_today(&mut self, id: u64) {
        let Some(t) = self.task(id) else { return };
        let title = t.title.clone();
        if let Some(pos) = self.data.today.iter().position(|&x| x == id) {
            self.data.today.remove(pos);
            self.info(format!("Removed '{title}' from today"));
        } else if t.done {
            self.error("That task is already done");
            return;
        } else {
            self.data.today.push(id);
            self.info(format!("Added '{title}' to today"));
        }
        self.save();
        self.clamp();
    }

    fn move_today_item(&mut self, delta: isize) {
        let Some(i) = self.today_state.selected() else { return };
        let n = self.data.today.len();
        if n == 0 {
            return;
        }
        let j = (i as isize + delta).clamp(0, n as isize - 1) as usize;
        if i == j {
            return;
        }
        let id = self.data.today.remove(i);
        self.data.today.insert(j, id);
        self.today_state.select(Some(j));
        self.save();
    }

    // ---------- timer ----------

    fn flush(&mut self) {
        let secs = self.timer.pending.floor() as u64;
        if secs == 0 {
            return;
        }
        self.timer.pending -= secs as f64;
        let date = self.timer.pending_date;
        if let Some(id) = self.timer.task {
            let (title, tags) = match self.task_mut(id) {
                Some(t) => {
                    t.spent_secs += secs;
                    (t.title.clone(), t.tags.clone())
                }
                None => return,
            };
            match self.data.sessions.last_mut() {
                Some(s) if s.task_id == id && s.date == date && s.tags == tags => {
                    s.secs += secs;
                    s.title = title;
                }
                _ => self.data.sessions.push(Session { task_id: id, title, tags, date, secs }),
            }
        }
        self.timer.last_flush = Instant::now();
        self.save();
    }

    pub fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.timer.last_tick).as_secs_f64();
        self.timer.last_tick = now;

        if let Some(m) = &self.message
            && m.at.elapsed() > Duration::from_secs(if m.error { 8 } else { 4 })
        {
            self.message = None;
        }
        self.roll_day();
        self.radio.tick();
        if self.battery_read.elapsed() > Duration::from_secs(20) {
            self.battery = crate::battery::read();
            self.battery_read = now;
        }

        if self.timer.state != TimerState::Running {
            return;
        }
        let today = Local::now().date_naive();
        if today != self.timer.pending_date {
            self.flush();
            self.timer.pending = 0.0;
            self.timer.pending_date = today;
        }
        self.timer.remaining -= dt;
        if self.timer.phase == Phase::Work && self.timer.task.is_some() {
            self.timer.pending += dt + self.timer.remaining.min(0.0);
        }
        if self.timer.last_flush.elapsed() > Duration::from_secs(60) {
            self.flush();
        }
        if self.timer.remaining <= 0.0 {
            self.finish_phase(true);
        }
    }

    fn set_phase(&mut self, phase: Phase, running: bool) {
        self.timer.phase = phase;
        self.timer.length = self.phase_len(phase);
        self.timer.remaining = self.timer.length;
        self.timer.state = if running { TimerState::Running } else { TimerState::Paused };
        self.timer.last_tick = Instant::now();
    }

    fn finish_phase(&mut self, natural: bool) {
        self.flush();
        let s = self.data.settings.clone();
        let (next, auto) = match self.timer.phase {
            Phase::Work => {
                self.timer.cycle_done += 1;
                if natural {
                    self.data.pomodoros.push(Local::now().date_naive());
                    self.save();
                }
                if self.timer.cycle_done >= s.long_every.max(1) {
                    (Phase::Long, s.auto_start_breaks)
                } else {
                    (Phase::Short, s.auto_start_breaks)
                }
            }
            Phase::Long => {
                self.timer.cycle_done = 0;
                (Phase::Work, s.auto_start_work)
            }
            Phase::Short => (Phase::Work, s.auto_start_work),
        };
        let prev = self.timer.phase;
        self.set_phase(next, auto);
        if natural {
            let (chime, msg) = match prev {
                Phase::Work => (
                    Chime::FocusDone,
                    format!("Focus session done! Time for a {}.", next.label().to_lowercase()),
                ),
                _ => (Chime::BreakOver, "Break is over — back to work!".to_string()),
            };
            self.alert(chime, &msg);
            self.info(msg);
        } else {
            self.info(format!("Skipped to {}", next.label().to_lowercase()));
        }
    }

    fn alert(&self, chime: Chime, msg: &str) {
        if self.data.settings.bell {
            sound::play(chime);
        }
        if self.data.settings.notify {
            let title = match chime {
                Chime::FocusDone => "Focus session done",
                Chime::BreakOver => "Break is over",
            };
            sound::notify(title, msg);
        }
    }

    /// `+`/`-`: change the time left in the current phase by a minute.
    fn adjust_time(&mut self, secs: f64) {
        let t = &mut self.timer;
        t.remaining = (t.remaining + secs).max(if t.state == TimerState::Idle { 60.0 } else { 1.0 });
        if t.state == TimerState::Idle {
            t.length = t.remaining;
        } else {
            t.length = t.length.max(t.remaining);
        }
        let left = t.remaining.ceil() as u64;
        let sign = if secs > 0.0 { "+1" } else { "−1" };
        self.info(format!("{sign} min · {:02}:{:02} left", left / 60, left % 60));
    }

    fn start_task(&mut self, id: u64) {
        let Some(task) = self.task(id) else { return };
        if task.done {
            self.error("That task is already done — press x to reopen it");
            return;
        }
        let title = task.title.clone();
        if self.timer.task == Some(id) {
            self.toggle_pause();
            return;
        }
        self.flush();
        self.timer.pending = 0.0;
        self.timer.pending_date = Local::now().date_naive();
        self.timer.task = Some(id);
        self.timer.last_flush = Instant::now();
        // A focus session in progress (running, paused, or adjusted with +/- before
        // starting) carries over to the new task.
        if self.timer.phase == Phase::Work {
            self.timer.state = TimerState::Running;
            self.timer.last_tick = Instant::now();
        } else {
            self.set_phase(Phase::Work, true);
        }
        self.info(format!("Working on '{title}'"));
    }

    fn toggle_pause(&mut self) {
        match self.timer.state {
            TimerState::Idle => {}
            TimerState::Running => {
                self.flush();
                self.timer.state = TimerState::Paused;
                self.info("Paused");
            }
            TimerState::Paused => {
                self.timer.state = TimerState::Running;
                self.timer.last_tick = Instant::now();
                self.info("Resumed");
            }
        }
    }

    /// Pauses/resumes, or when no task is attached starts on the selected (or first planned) task.
    fn play_pause(&mut self) {
        if self.timer.state != TimerState::Idle && (self.timer.task.is_some() || self.timer.phase != Phase::Work) {
            self.toggle_pause();
            return;
        }
        let open = |app: &App, id: u64| app.task(id).is_some_and(|t| !t.done);
        let pick = self
            .selected_task()
            .filter(|&id| open(self, id))
            .or_else(|| self.data.today.iter().copied().find(|&id| open(self, id)));
        match pick {
            Some(id) => self.start_task(id),
            None => self.error("Select a task first"),
        }
    }

    fn skip(&mut self) {
        if self.timer.state == TimerState::Idle {
            self.error("Timer isn't running");
        } else {
            self.finish_phase(false);
        }
    }

    /// Detaches the active task but keeps the pomodoro where it is, paused.
    fn release_task(&mut self) {
        self.flush();
        self.timer.pending = 0.0;
        self.timer.task = None;
        if self.timer.state == TimerState::Running {
            self.timer.state = TimerState::Paused;
        }
    }

    /// Apply changed durations to the current phase if it hasn't started yet.
    fn apply_settings(&mut self) {
        let fresh = (self.timer.remaining - self.timer.length).abs() < 0.5;
        if self.timer.state == TimerState::Idle || (self.timer.state == TimerState::Paused && fresh) {
            self.timer.length = self.phase_len(self.timer.phase);
            self.timer.remaining = self.timer.length;
        }
        self.save();
    }

    // ---------- task actions ----------

    fn toggle_done(&mut self) {
        let Some(id) = self.selected_task() else { return };
        let prev = self.selected_row();
        let was_active = self.timer.task == Some(id);
        if was_active {
            self.release_task();
        }
        let t = self.task_mut(id).unwrap();
        t.done = !t.done;
        t.completed = t.done.then(Local::now);
        let (done, title, spent) = (t.done, t.title.clone(), t.spent_secs);
        if done {
            let extra = if was_active { " Timer paused — pick the next task to continue." } else { "" };
            self.info(format!("✓ Completed '{title}' — {} total.{extra}", model::fmt_duration(spent)));
        } else {
            self.info(format!("Reopened '{title}'"));
        }
        self.save();
        self.reselect(prev);
    }

    fn ask_delete(&mut self) {
        match self.selected_task() {
            Some(id) => self.mode = Mode::ConfirmDelete(id),
            None if self.focus == Focus::Tree && self.selected_row().is_some() => {
                self.error("Folders disappear by themselves once they have no tasks")
            }
            None => {}
        }
    }

    fn delete_task(&mut self, id: u64) {
        if self.timer.task == Some(id) {
            self.release_task();
        }
        let Some(idx) = self.data.tasks.iter().position(|t| t.id == id) else { return };
        let t = self.data.tasks.remove(idx);
        self.data.today.retain(|&x| x != id);
        self.info(format!("Deleted '{}'", t.title));
        self.save();
        self.clamp();
    }

    // ---------- form ----------

    fn open_form(&mut self, kind: FormKind, title: String, title_cursor_start: bool, deadline: String) {
        let mut first = Input::new(title);
        if title_cursor_start {
            first.cursor = 0;
        }
        let mut fields = vec![first];
        if !matches!(kind, FormKind::RenameFolder(_)) {
            fields.push(Input::new(deadline.clone()));
        }
        self.form = Some(Form { kind, fields, active: 0, error: None, orig_deadline: deadline });
        self.completion = None;
        self.mode = Mode::Form;
    }

    fn open_add(&mut self) {
        match self.focus {
            Focus::Today => self.open_form(FormKind::AddTask { today: true }, String::new(), false, String::new()),
            Focus::Tree => {
                let folder = match self.selected_row() {
                    Some(Row::Folder { path, .. }) => path,
                    Some(Row::Task { parent, .. }) => parent,
                    None => String::new(),
                };
                let prefill = if folder.is_empty() { String::new() } else { format!(" #{folder}") };
                self.open_form(FormKind::AddTask { today: false }, prefill, true, String::new());
            }
        }
    }

    fn open_edit(&mut self) {
        if let Some(id) = self.selected_task() {
            let t = self.task(id).unwrap();
            let text = model::task_input_string(t);
            let now = Local::now().naive_local();
            let dl = t.deadline.map(|d| model::fmt_deadline(d, now)).unwrap_or_default();
            self.open_form(FormKind::EditTask(id), text, false, dl);
        } else if let Some(Row::Folder { path, .. }) = self.selected_row()
            && self.focus == Focus::Tree
        {
            self.open_form(FormKind::RenameFolder(path.clone()), path, false, String::new());
        }
    }

    fn form_error(&mut self, e: impl Into<String>) {
        if let Some(f) = self.form.as_mut() {
            f.error = Some(e.into());
        }
    }

    fn close_form(&mut self) {
        let station = self.form.as_ref().is_some_and(|f| f.kind.is_station());
        self.form = None;
        self.completion = None;
        self.mode = if station { Mode::Radio } else { Mode::Normal };
    }

    fn submit_form(&mut self) {
        let Some(form) = self.form.as_ref() else { return };
        let kind = form.kind.clone();
        let text = form.fields[0].text.clone();
        let dl_text = form.fields.get(1).map(|f| f.text.trim().to_string()).unwrap_or_default();
        let dl_unchanged = dl_text == form.orig_deadline.trim();
        let now = Local::now().naive_local();

        match kind {
            FormKind::AddTask { today } => {
                let (title, tags) = model::parse_task_input(&text);
                if title.is_empty() {
                    return self.form_error("Task needs a title");
                }
                let deadline = match model::parse_deadline(&dl_text, now) {
                    Ok(d) => d,
                    Err(e) => return self.form_error(e),
                };
                let id = self.data.alloc_id();
                for t in &tags {
                    for p in model::tag_prefixes(t) {
                        self.data.collapsed.remove(&p);
                    }
                }
                self.data.tasks.push(Task {
                    id,
                    title: title.clone(),
                    tags,
                    done: false,
                    created: Local::now(),
                    completed: None,
                    spent_secs: 0,
                    deadline,
                });
                if today {
                    self.data.today.push(id);
                    self.today_state.select(Some(self.data.today.len() - 1));
                }
                self.close_form();
                self.save();
                self.select_task_in_tree(id);
                self.info(if today { format!("Added '{title}' to today") } else { format!("Added '{title}'") });
            }
            FormKind::EditTask(id) => {
                let (title, tags) = model::parse_task_input(&text);
                if title.is_empty() {
                    return self.form_error("Task needs a title");
                }
                let deadline = if dl_unchanged {
                    self.task(id).and_then(|t| t.deadline)
                } else {
                    match model::parse_deadline(&dl_text, now) {
                        Ok(d) => d,
                        Err(e) => return self.form_error(e),
                    }
                };
                let prev = self.selected_row();
                if let Some(t) = self.task_mut(id) {
                    t.title = title;
                    t.tags = tags;
                    t.deadline = deadline;
                }
                self.close_form();
                self.save();
                self.reselect(prev);
            }
            FormKind::AddStation | FormKind::EditStation(_) => {
                let url = dl_text;
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    if let Some(f) = self.form.as_mut() {
                        f.active = 1;
                    }
                    return self.form_error("Paste a link starting with http:// or https://");
                }
                let name = text.trim();
                let name = if name.is_empty() { model::station_name_from_url(&url) } else { name.to_string() };
                let st = model::Station { name: name.clone(), url };
                match kind {
                    FormKind::EditStation(i) if i < self.data.stations.len() => {
                        self.data.stations[i] = st;
                        self.radio_sel = i;
                        self.info(format!("Saved '{name}'"));
                    }
                    _ => {
                        self.data.stations.push(st);
                        self.radio_sel = self.data.stations.len() - 1;
                        self.info(format!("Added '{name}' — press ⏎ to play it"));
                    }
                }
                self.close_form();
                self.save();
            }
            FormKind::RenameFolder(old) => {
                let Some(new) = model::normalize_tag(&text) else {
                    return self.form_error("Folder needs a name");
                };
                let rename = |tag: &str| match tag.strip_prefix(old.as_str()) {
                    Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{new}{rest}"),
                    _ => tag.to_string(),
                };
                for t in &mut self.data.tasks {
                    let mut tags = Vec::new();
                    for tag in &t.tags {
                        model::push_unique(&mut tags, rename(tag));
                    }
                    t.tags = tags;
                }
                // Past study time moves with the folder so its stats stay together.
                for s in &mut self.data.sessions {
                    let mut tags = Vec::new();
                    for tag in &s.tags {
                        model::push_unique(&mut tags, rename(tag));
                    }
                    s.tags = tags;
                }
                self.data.collapsed = self.data.collapsed.iter().map(|c| rename(c)).collect();
                self.close_form();
                self.save();
                self.select_folder(&new);
                self.info(format!("Renamed folder to {new}"));
            }
        }
    }

    pub fn tag_candidates(&self) -> Vec<String> {
        let Some(form) = &self.form else { return Vec::new() };
        if form.active != 0 || !form.kind.is_task() {
            return Vec::new();
        }
        let partial = match &self.completion {
            Some(c) => c.partial.clone(),
            None => {
                let (_, tok) = form.fields[0].current_token();
                match tok.strip_prefix('#') {
                    Some(p) => p.to_string(),
                    None => return Vec::new(),
                }
            }
        };
        let p = partial.to_lowercase();
        self.data
            .known_tags()
            .into_iter()
            .filter(|t| t.to_lowercase().starts_with(&p))
            .collect()
    }

    /// Returns false if there was nothing to complete.
    fn complete_tag(&mut self) -> bool {
        let Some(form) = &self.form else { return false };
        if self.completion.is_none() {
            let (start, tok) = form.fields[0].current_token();
            let Some(p) = tok.strip_prefix('#') else { return false };
            self.completion = Some(Completion { start, partial: p.to_string(), idx: usize::MAX });
        }
        let cands = self.tag_candidates();
        if cands.is_empty() {
            self.completion = None;
            return false;
        }
        let c = self.completion.as_mut().unwrap();
        c.idx = c.idx.wrapping_add(1) % cands.len();
        let start = c.start;
        let replacement = format!("#{}", cands[c.idx]);
        let input = &mut self.form.as_mut().unwrap().fields[0];
        let end = input.cursor;
        input.replace_range_chars(start, end, &replacement);
        true
    }

    fn switch_field(&mut self) {
        self.completion = None;
        if let Some(f) = self.form.as_mut() {
            f.active = (f.active + 1) % f.fields.len();
        }
    }

    // ---------- key handling ----------

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            if self.mode == Mode::Normal {
                self.quit = true;
            } else {
                self.close_form();
            }
            return;
        }
        match self.mode {
            Mode::Normal => self.on_normal(key),
            Mode::Form => self.on_form(key),
            Mode::ConfirmDelete(id) => {
                self.mode = Mode::Normal;
                if matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter) {
                    self.delete_task(id);
                }
            }
            Mode::Settings => self.on_settings(key),
            Mode::Radio => self.on_radio(key),
            Mode::FolderStats => self.on_stats(key),
        }
    }

    fn set_stats_tab(&mut self, tab: StatsTab) {
        self.stats_tab = tab;
        self.stats_scroll = 0;
        self.stats_jump = true;
    }

    fn on_stats(&mut self, key: KeyEvent) {
        let this_year = Local::now().date_naive().year();
        let first = model::first_year(&self.data, this_year);
        let tabs = StatsTab::ALL;
        let at = tabs.iter().position(|t| *t == self.stats_tab).unwrap_or(0);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('t') | KeyCode::Enter => self.mode = Mode::Normal,
            KeyCode::Up | KeyCode::Char('k') => self.stats_scroll = self.stats_scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.stats_scroll = self.stats_scroll.saturating_add(1),
            KeyCode::PageUp => self.stats_scroll = self.stats_scroll.saturating_sub(10),
            KeyCode::PageDown => self.stats_scroll = self.stats_scroll.saturating_add(10),
            KeyCode::Left | KeyCode::Char('h') => {
                self.stats_year = (self.stats_year - 1).max(first);
                self.stats_scroll = 0;
                self.stats_jump = true;
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.stats_year = (self.stats_year + 1).min(this_year);
                self.stats_scroll = 0;
                self.stats_jump = true;
            }
            KeyCode::Tab => self.set_stats_tab(tabs[(at + 1) % tabs.len()]),
            KeyCode::BackTab => self.set_stats_tab(tabs[(at + tabs.len() - 1) % tabs.len()]),
            KeyCode::Char('1') => self.set_stats_tab(StatsTab::Days),
            KeyCode::Char('2') => self.set_stats_tab(StatsTab::Weeks),
            KeyCode::Char('3') => self.set_stats_tab(StatsTab::Months),
            KeyCode::Char('4') => self.set_stats_tab(StatsTab::Folders),
            _ => {}
        }
    }

    fn grab(&mut self) {
        let Some(id) = self.selected_task() else { return };
        let Some(pos) = self.data.today.iter().position(|&x| x == id) else {
            self.error("Only tasks in Today can be reordered — press space to add it first");
            return;
        };
        self.focus = Focus::Today;
        self.today_state.select(Some(pos));
        self.grabbing = true;
    }

    fn on_grabbing(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => self.move_today_item(-1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') => self.move_today_item(1),
            KeyCode::Home => self.move_today_item(-(self.data.today.len() as isize)),
            KeyCode::End => self.move_today_item(self.data.today.len() as isize),
            _ => self.grabbing = false,
        }
    }

    fn on_normal(&mut self, key: KeyEvent) {
        if self.grabbing {
            return self.on_grabbing(key);
        }
        match key.code {
            KeyCode::Char('m') => self.grab(),
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = match self.focus {
                    Focus::Today => Focus::Tree,
                    Focus::Tree => Focus::Today,
                };
            }
            KeyCode::Char('p') => self.play_pause(),
            KeyCode::Char('s') => self.skip(),
            KeyCode::Char('+') | KeyCode::Char('=') => self.adjust_time(60.0),
            KeyCode::Char('-') => self.adjust_time(-60.0),
            KeyCode::Char('c') => self.mode = Mode::Settings,
            KeyCode::Char('t') => {
                self.stats_scroll = 0;
                self.stats_year = Local::now().date_naive().year();
                self.stats_jump = true;
                self.mode = Mode::FolderStats;
            }
            KeyCode::Char('r') => {
                let n = self.data.stations.len().max(1);
                self.radio_sel = self.data.settings.radio_last.min(n - 1);
                self.mode = Mode::Radio;
            }
            KeyCode::Char('v') => {
                let prev = self.selected_row();
                self.data.all_tasks_view = !self.data.all_tasks_view;
                self.focus = Focus::Tree;
                self.save();
                self.reselect(prev);
            }
            KeyCode::Char('a') => self.open_add(),
            KeyCode::Char('e') => self.open_edit(),
            KeyCode::Char('d') | KeyCode::Delete => self.ask_delete(),
            KeyCode::Char('x') => self.toggle_done(),
            _ => match self.focus {
                Focus::Today => self.on_today(key),
                Focus::Tree => self.on_tree(key),
            },
        }
    }

    fn on_today(&mut self, key: KeyEvent) {
        // Shift/Alt/Ctrl+arrows also move — whichever the terminal passes through.
        let moved = key.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL);
        let n = self.data.today.len();
        match key.code {
            KeyCode::Up if moved => self.move_today_item(-1),
            KeyCode::Down if moved => self.move_today_item(1),
            KeyCode::Char('K') => self.move_today_item(-1),
            KeyCode::Char('J') => self.move_today_item(1),
            KeyCode::Up | KeyCode::Char('k') => Self::move_cursor(&mut self.today_state, n, -1),
            KeyCode::Down | KeyCode::Char('j') => Self::move_cursor(&mut self.today_state, n, 1),
            KeyCode::Home => Self::move_cursor(&mut self.today_state, n, -(n as isize)),
            KeyCode::End => Self::move_cursor(&mut self.today_state, n, n as isize),
            KeyCode::Enter => {
                if let Some(id) = self.selected_task() {
                    self.start_task(id);
                }
            }
            KeyCode::Char(' ') => {
                if let Some(id) = self.selected_task() {
                    self.toggle_today(id);
                }
            }
            _ => {}
        }
    }

    fn on_tree(&mut self, key: KeyEvent) {
        let rows = self.tree_rows();
        let n = rows.len();
        let row = self.tree_state.selected().and_then(|i| rows.get(i).cloned());
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => Self::move_cursor(&mut self.tree_state, n, -1),
            KeyCode::Down | KeyCode::Char('j') => Self::move_cursor(&mut self.tree_state, n, 1),
            KeyCode::PageUp => Self::move_cursor(&mut self.tree_state, n, -10),
            KeyCode::PageDown => Self::move_cursor(&mut self.tree_state, n, 10),
            KeyCode::Home => Self::move_cursor(&mut self.tree_state, n, -(n as isize)),
            KeyCode::End => Self::move_cursor(&mut self.tree_state, n, n as isize),
            KeyCode::Right | KeyCode::Char('l') => {
                if let Some(Row::Folder { path, open, .. }) = row {
                    if open {
                        Self::move_cursor(&mut self.tree_state, n, 1);
                    } else {
                        self.toggle_folder(&path);
                    }
                }
            }
            KeyCode::Left | KeyCode::Char('h') => match row {
                Some(Row::Folder { path, open: true, .. }) => self.toggle_folder(&path),
                Some(Row::Folder { path, .. }) => {
                    let parent = model::parent_of(&path).to_string();
                    if !parent.is_empty() {
                        self.select_folder(&parent);
                    }
                }
                Some(Row::Task { parent, .. }) if !parent.is_empty() => self.select_folder(&parent),
                _ => {}
            },
            KeyCode::Enter => match row {
                Some(Row::Folder { path, .. }) => self.toggle_folder(&path),
                Some(Row::Task { id, .. }) => self.start_task(id),
                None => {}
            },
            KeyCode::Char(' ') => match row {
                Some(Row::Folder { path, .. }) => self.toggle_folder(&path),
                Some(Row::Task { id, .. }) => self.toggle_today(id),
                None => {}
            },
            _ => {}
        }
    }

    fn on_form(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.close_form(),
            KeyCode::Enter => self.submit_form(),
            KeyCode::Up | KeyCode::Down | KeyCode::BackTab => self.switch_field(),
            KeyCode::Tab => {
                let on_title = self.form.as_ref().is_some_and(|f| f.active == 0);
                if !(on_title && self.complete_tag()) {
                    self.switch_field();
                }
            }
            _ => {
                self.completion = None;
                if let Some(f) = self.form.as_mut() {
                    f.error = None;
                    f.fields[f.active].handle(key);
                }
            }
        }
    }

    fn on_settings(&mut self, key: KeyEvent) {
        let delta: i32 = match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('c') | KeyCode::Enter => {
                self.mode = Mode::Normal;
                self.apply_settings();
                return;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.settings_sel = (self.settings_sel + 1) % SETTINGS_ROWS;
                return;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.settings_sel = (self.settings_sel + SETTINGS_ROWS - 1) % SETTINGS_ROWS;
                return;
            }
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Char('+') | KeyCode::Char('=') => 1,
            KeyCode::Char('h') | KeyCode::Left | KeyCode::Char('-') => -1,
            KeyCode::Char('L') => 5,
            KeyCode::Char('H') => -5,
            KeyCode::Char(' ') => 0,
            _ => return,
        };
        let s = &mut self.data.settings;
        let bump = |v: &mut u32, step: i32, min: u32, max: u32| {
            *v = (*v as i32 + delta * step).clamp(min as i32, max as i32) as u32;
        };
        match self.settings_sel {
            0 => bump(&mut s.work_min, 1, 1, 180),
            1 => bump(&mut s.short_min, 1, 1, 60),
            2 => bump(&mut s.long_min, 1, 1, 120),
            3 => bump(&mut s.long_every, 1, 1, 12),
            4 => bump(&mut s.streak_min, 5, 0, 720),
            5 => s.auto_start_breaks = !s.auto_start_breaks,
            6 => s.auto_start_work = !s.auto_start_work,
            7 => {
                s.bell = !s.bell;
                if s.bell {
                    sound::play(Chime::FocusDone); // preview
                }
            }
            8 => s.notify = !s.notify,
            9 => s.show_done = !s.show_done,
            _ => {}
        }
        if self.settings_sel == 9 {
            self.clamp();
        }
        self.apply_settings();
    }

    fn on_radio(&mut self, key: KeyEvent) {
        let n = self.data.stations.len();
        let volume = |app: &mut App, delta: i32| {
            let v = (app.data.settings.radio_volume as i32 + delta).clamp(0, 100) as u32;
            app.data.settings.radio_volume = v;
            app.radio.set_volume(v);
            app.save();
        };
        if let Some(i) = self.radio_confirm.take() {
            if matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter) && i < n {
                let st = self.data.stations.remove(i);
                if self.radio.station.as_ref() == Some(&st) {
                    self.radio.stop();
                }
                self.radio_sel = self.radio_sel.min(self.data.stations.len().saturating_sub(1));
                self.data.settings.radio_last = self.data.settings.radio_last.min(self.radio_sel);
                self.info(format!("Deleted '{}'", st.name));
                self.save();
            }
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('r') => self.mode = Mode::Normal,
            KeyCode::Char('a') => self.open_form(FormKind::AddStation, String::new(), false, String::new()),
            KeyCode::Char('e') if n > 0 => {
                let st = self.data.stations[self.radio_sel].clone();
                self.open_form(FormKind::EditStation(self.radio_sel), st.name, false, st.url);
            }
            KeyCode::Char('d') | KeyCode::Delete if n > 0 => self.radio_confirm = Some(self.radio_sel),
            KeyCode::Char('n') => {
                if self.radio.is_on() {
                    self.radio.next_track();
                }
            }
            KeyCode::Up | KeyCode::Char('k') if n > 0 => self.radio_sel = (self.radio_sel + n - 1) % n,
            KeyCode::Down | KeyCode::Char('j') if n > 0 => self.radio_sel = (self.radio_sel + 1) % n,
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('-') => volume(self, -5),
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char('+') | KeyCode::Char('=') => volume(self, 5),
            KeyCode::Enter | KeyCode::Char(' ') => {
                let Some(st) = self.data.stations.get(self.radio_sel).cloned() else { return };
                if self.radio.is_on() && self.radio.station.as_ref() == Some(&st) {
                    self.radio.stop();
                } else {
                    self.radio.play(&st, self.data.settings.radio_volume);
                    self.data.settings.radio_last = self.radio_sel;
                    self.save();
                }
            }
            KeyCode::Char('x') | KeyCode::Char('s') => self.radio.stop(),
            _ => {}
        }
    }

    #[cfg(test)]
    pub fn save_for_test(&mut self) {
        self.save();
    }

    #[cfg(test)]
    pub fn start_task_for_test(&mut self, id: u64) {
        self.start_task(id);
    }

    #[cfg(test)]
    pub fn timer_remaining_for_test(&mut self, secs: f64) {
        self.timer.remaining = secs;
    }

    #[cfg(test)]
    pub fn cross_midnight_for_test(&mut self) {
        self.timer.pending_date -= chrono::Duration::days(1);
        self.data.today_date = self.data.today_date.map(|d| d - chrono::Duration::days(1));
        self.timer.last_tick = Instant::now() - Duration::from_secs(5);
    }

    #[cfg(test)]
    pub fn path_for_test(&self) -> PathBuf {
        self.path.clone()
    }

    pub fn shutdown(&mut self) {
        self.radio.stop();
        self.flush();
        self.save();
    }
}
