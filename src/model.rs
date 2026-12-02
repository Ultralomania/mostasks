use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Task {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub done: bool,
    pub created: DateTime<Local>,
    #[serde(default)]
    pub completed: Option<DateTime<Local>>,
    #[serde(default)]
    pub spent_secs: u64,
    #[serde(default)]
    pub deadline: Option<NaiveDateTime>,
}

/// A block of focused time spent on a task on a given day.
/// Title and tags are snapshotted so history survives task deletion.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Session {
    pub task_id: u64,
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub date: NaiveDate,
    pub secs: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub work_min: u32,
    pub short_min: u32,
    pub long_min: u32,
    pub long_every: u32,
    pub auto_start_breaks: bool,
    pub auto_start_work: bool,
    pub bell: bool,
    pub notify: bool,
    pub show_done: bool,
    /// Minutes of study needed for a day to count towards the streak (0 = any).
    pub streak_min: u32,
    pub radio_volume: u32,
    /// Index of the last station played.
    pub radio_last: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Station {
    pub name: String,
    pub url: String,
}

/// A name for a station the user didn't name: "YouTube playlist", or the site's host.
pub fn station_name_from_url(url: &str) -> String {
    let u = url.to_lowercase();
    if u.contains("youtube.com/") || u.contains("youtu.be/") {
        return if u.contains("list=") { "YouTube playlist".into() } else { "YouTube".into() };
    }
    let host = url.split("://").nth(1).unwrap_or(url).split(['/', '?', ':']).next().unwrap_or(url);
    host.trim_start_matches("www.").to_string()
}

pub fn default_stations() -> Vec<Station> {
    [
        ("Lofi 24/7", "http://usa9.fastcast4u.com/proxy/jamz?mp=/1"),
        ("Lofi Hip Hop · laut.fm", "https://lofi.stream.laut.fm/lofi"),
        ("Lofi Jazz Beats · LITT Live", "https://das-sa39.cdnstream1.com/5582_128"),
        ("I Love Chillhop", "https://ilm.stream12.radiohost.de/ilm_ilovechillhop_mp3-192"),
        ("Groove Salad · SomaFM (ambient)", "https://ice1.somafm.com/groovesalad-128-mp3"),
        ("Fluid · SomaFM (instrumental hip hop)", "https://ice2.somafm.com/fluid-128-mp3"),
        ("Drone Zone · SomaFM (deep focus)", "https://ice4.somafm.com/dronezone-128-mp3"),
        ("Lofi Girl · YouTube", "https://www.youtube.com/@LofiGirl/live"),
    ]
    .into_iter()
    .map(|(name, url)| Station { name: name.into(), url: url.into() })
    .collect()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            work_min: 25,
            short_min: 5,
            long_min: 15,
            long_every: 4,
            auto_start_breaks: true,
            auto_start_work: false,
            bell: true,
            notify: true,
            show_done: true,
            streak_min: 30,
            radio_volume: 60,
            radio_last: 0,
        }
    }
}

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct Data {
    pub next_id: u64,
    pub tasks: Vec<Task>,
    pub sessions: Vec<Session>,
    /// One entry per completed focus session.
    pub pomodoros: Vec<NaiveDate>,
    pub settings: Settings,
    /// Task ids planned for `today_date`, in the user's order.
    pub today: Vec<u64>,
    pub today_date: Option<NaiveDate>,
    /// Folder paths collapsed in the tree view.
    pub collapsed: HashSet<String>,
    pub all_tasks_view: bool,
    /// Radio stations, starting with the built-in ones; the user can add and delete.
    pub stations: Vec<Station>,
    /// Set once the built-in stations were added, so deleting them all sticks.
    pub stations_seeded: bool,
    pub timer: Option<TimerSnapshot>,
}

impl Data {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))?;
        let mut data: Data = serde_json::from_str(&raw)
            .with_context(|| format!("parsing {}", path.display()))?;
        let max = data.tasks.iter().map(|t| t.id).max().unwrap_or(0);
        data.next_id = data.next_id.max(max + 1);
        Ok(data)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    /// All folders used by tasks, including every parent path (`LP/Prolog` yields `LP` too).
    pub fn known_tags(&self) -> Vec<String> {
        let mut set: HashSet<String> = HashSet::new();
        for tag in self.tasks.iter().flat_map(|t| t.tags.iter()) {
            set.extend(tag_prefixes(tag));
        }
        let mut v: Vec<String> = set.into_iter().collect();
        v.sort_by_key(|s| s.to_lowercase());
        v
    }
}

pub fn data_path() -> PathBuf {
    if let Ok(p) = std::env::var("MOSTASKS_DATA") {
        return PathBuf::from(p);
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("mostasks")
        .join("data.json")
}

pub fn normalize_tag(s: &str) -> Option<String> {
    let t = s.trim().trim_start_matches('#');
    let parts: Vec<&str> = t
        .split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

pub fn push_unique(tags: &mut Vec<String>, tag: String) {
    if !tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
        tags.push(tag);
    }
}

/// Splits `Learn cuts #LP/Prolog #uni` into a title and a list of tags.
pub fn parse_task_input(s: &str) -> (String, Vec<String>) {
    let mut words = Vec::new();
    let mut tags = Vec::new();
    for tok in s.split_whitespace() {
        if tok.starts_with('#') && tok.len() > 1 {
            if let Some(t) = normalize_tag(tok) {
                push_unique(&mut tags, t);
            }
        } else {
            words.push(tok);
        }
    }
    (words.join(" "), tags)
}

pub fn tag_prefixes(tag: &str) -> Vec<String> {
    let parts: Vec<&str> = tag.split('/').collect();
    (1..=parts.len()).map(|n| parts[..n].join("/")).collect()
}

/// True if `tag` is the folder `folder` or lives somewhere beneath it.
pub fn in_folder(tag: &str, folder: &str) -> bool {
    tag == folder || tag.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

pub fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

pub fn folder_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn task_input_string(task: &Task) -> String {
    let mut s = task.title.clone();
    for t in &task.tags {
        s.push_str(" #");
        s.push_str(t);
    }
    s
}

/// Accepts `dd/mm`, `dd/mm HH:MM`, `dd/mm/HH:MM`, `dd/mm/yyyy HH:MM` or just `HH:MM` (today).
/// Without a year the next upcoming date is used; without a time, 23:59.
pub fn parse_deadline(s: &str, now: NaiveDateTime) -> Result<Option<NaiveDateTime>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let err = || format!("can't read deadline '{s}' — use dd/mm or dd/mm HH:MM");
    let norm: String = s.chars().map(|c| if c == '.' || c == '-' { '/' } else { c }).collect();
    let mut parts: Vec<&str> = norm
        .split(|c: char| c.is_whitespace() || c == '/')
        .filter(|p| !p.is_empty())
        .collect();
    let num = |p: &str| p.parse::<u32>().map_err(|_| err());

    let mut has_time = false;
    let mut time = NaiveTime::from_hms_opt(23, 59, 0).unwrap();
    if let Some(last) = parts.last()
        && let Some((h, m)) = last.split_once(':')
    {
        time = NaiveTime::from_hms_opt(num(h)?, num(m)?, 0).ok_or_else(err)?;
        has_time = true;
        parts.pop();
    }

    let (d, m, y) = match parts.as_slice() {
        [] if has_time => return Ok(Some(now.date().and_time(time))),
        [d, m] => (num(d)?, num(m)?, None),
        [d, m, y] => {
            let y = num(y)? as i32;
            (num(d)?, num(m)?, Some(if y < 100 { 2000 + y } else { y }))
        }
        _ => return Err(err()),
    };
    let year = y.unwrap_or(now.year());
    let mut date = NaiveDate::from_ymd_opt(year, m, d).ok_or_else(err)?;
    if y.is_none() && date < now.date() {
        date = NaiveDate::from_ymd_opt(year + 1, m, d).ok_or_else(err)?;
    }
    Ok(Some(date.and_time(time)))
}

pub fn fmt_deadline(dl: NaiveDateTime, now: NaiveDateTime) -> String {
    if dl.year() == now.year() {
        dl.format("%d/%m %H:%M").to_string()
    } else {
        dl.format("%d/%m/%Y %H:%M").to_string()
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Totals {
    pub today: u64,
    pub week: u64,
    /// Time in the year asked for (see `folder_totals`).
    pub year: u64,
    pub total: u64,
}

impl Totals {
    fn add(&mut self, date: NaiveDate, today: NaiveDate, week_start: NaiveDate, year: i32, secs: u64) {
        self.total += secs;
        if date.year() == year {
            self.year += secs;
        }
        if date >= week_start && date <= today {
            self.week += secs;
        }
        if date == today {
            self.today += secs;
        }
    }
}

pub const NO_FOLDER: &str = "(no folder)";

pub struct FolderStat {
    pub path: String,
    pub depth: usize,
    pub last_child: bool,
    pub totals: Totals,
}

/// Study time per folder. Parent folders include their subfolders; a session
/// counts once per folder even if its task has several tags inside it.
pub fn folder_totals(data: &Data, live: Option<&Session>, today: NaiveDate, year: i32) -> HashMap<String, Totals> {
    let week_start = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    let mut map: HashMap<String, Totals> = HashMap::new();
    for s in data.sessions.iter().chain(live) {
        if s.secs == 0 {
            continue;
        }
        let mut paths: HashSet<String> = s.tags.iter().flat_map(|t| tag_prefixes(t)).collect();
        if paths.is_empty() {
            paths.insert(NO_FOLDER.to_string());
        }
        for p in paths {
            map.entry(p).or_default().add(s.date, today, week_start, year, s.secs);
        }
    }
    map
}

/// Folder totals as a tree, biggest first, with "(no folder)" last.
pub fn folder_stats(data: &Data, live: Option<&Session>, today: NaiveDate, year: i32) -> Vec<FolderStat> {
    let map = folder_totals(data, live, today, year);
    let mut out = Vec::new();
    build_tree(&map, "", 0, &mut out);
    out
}

fn build_tree(map: &HashMap<String, Totals>, parent: &str, depth: usize, out: &mut Vec<FolderStat>) {
    let mut children: Vec<(&String, &Totals)> =
        map.iter().filter(|(k, _)| parent_of(k) == parent).collect();
    children.sort_by(|a, b| {
        (a.0 == NO_FOLDER)
            .cmp(&(b.0 == NO_FOLDER))
            .then(b.1.total.cmp(&a.1.total))
            .then(a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    let n = children.len();
    for (i, (path, totals)) in children.into_iter().enumerate() {
        out.push(FolderStat { path: path.clone(), depth, last_child: i + 1 == n, totals: *totals });
        if path != NO_FOLDER {
            build_tree(map, path, depth + 1, out);
        }
    }
}

pub fn daily_totals(data: &Data, live: Option<&Session>) -> HashMap<NaiveDate, u64> {
    let mut map = HashMap::new();
    for s in data.sessions.iter().chain(live).filter(|s| s.secs > 0) {
        *map.entry(s.date).or_default() += s.secs;
    }
    map
}

/// The earliest year with any study time (or `fallback` if there's none).
pub fn first_year(data: &Data, fallback: i32) -> i32 {
    data.sessions.iter().map(|s| s.date.year()).min().unwrap_or(fallback).min(fallback)
}

pub struct WeekStat {
    /// ISO week number.
    pub week: u32,
    pub start: NaiveDate,
    pub secs: u64,
    pub days: u32,
}

pub struct YearStats {
    /// Every day of the year with its study time, oldest first.
    pub days: Vec<(NaiveDate, u64)>,
    pub months: [u64; 12],
    /// Days with any study time, per month.
    pub month_days: [u32; 12],
    pub weeks: Vec<WeekStat>,
    pub total: u64,
    pub days_studied: u32,
    pub best_day: Option<(NaiveDate, u64)>,
    /// Longest run of days in the year that met the streak goal.
    pub longest_streak: u32,
}

pub fn year_stats(data: &Data, live: Option<&Session>, year: i32) -> YearStats {
    let days = daily_totals(data, live);
    let mut st = YearStats {
        days: Vec::new(),
        months: [0; 12],
        month_days: [0; 12],
        weeks: Vec::new(),
        total: 0,
        days_studied: 0,
        best_day: None,
        longest_streak: 0,
    };
    let goal = (data.settings.streak_min as u64 * 60).max(1);
    let (mut run, mut d) = (0, NaiveDate::from_ymd_opt(year, 1, 1).unwrap());
    while d.year() == year {
        let secs = days.get(&d).copied().unwrap_or(0);
        st.days.push((d, secs));
        if secs > 0 {
            let m = d.month0() as usize;
            st.months[m] += secs;
            st.month_days[m] += 1;
            st.total += secs;
            st.days_studied += 1;
            if st.best_day.is_none_or(|(_, b)| secs > b) {
                st.best_day = Some((d, secs));
            }
        }
        run = if secs >= goal { run + 1 } else { 0 };
        st.longest_streak = st.longest_streak.max(run);
        d += Duration::days(1);
    }

    // ISO weeks: week 1 is the week with the year's first Thursday.
    let n_weeks = if NaiveDate::from_isoywd_opt(year, 53, chrono::Weekday::Mon).is_some() { 53 } else { 52 };
    for week in 1..=n_weeks {
        let start = NaiveDate::from_isoywd_opt(year, week, chrono::Weekday::Mon).unwrap();
        let (mut secs, mut studied) = (0, 0);
        for i in 0..7 {
            let s = days.get(&(start + Duration::days(i))).copied().unwrap_or(0);
            secs += s;
            studied += u32::from(s > 0);
        }
        st.weeks.push(WeekStat { week, start, secs, days: studied });
    }
    st
}

/// What the pomodoro was doing, saved so it survives closing the app on the same day.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TimerSnapshot {
    pub date: NaiveDate,
    pub phase: String,
    /// "idle", "running" or "paused".
    pub state: String,
    pub remaining: f64,
    pub length: f64,
    pub cycle_done: u32,
    pub task: Option<u64>,
}

pub struct Stats {
    pub totals: Totals,
    pub week_days: [u64; 7],
    pub today_idx: usize,
    pub streak: u32,
    /// Seconds needed per day to keep the streak going.
    pub goal_secs: u64,
}

pub fn compute_stats(data: &Data, live: Option<&Session>, today: NaiveDate) -> Stats {
    let today_idx = today.weekday().num_days_from_monday() as usize;
    let week_start = today - Duration::days(today_idx as i64);
    let mut totals = Totals::default();
    let mut week_days = [0u64; 7];
    let mut per_day: HashMap<NaiveDate, u64> = HashMap::new();

    for s in data.sessions.iter().chain(live) {
        if s.secs == 0 {
            continue;
        }
        totals.total += s.secs;
        if s.date >= week_start && s.date <= today {
            totals.week += s.secs;
            week_days[(s.date - week_start).num_days() as usize] += s.secs;
        }
        if s.date == today {
            totals.today += s.secs;
        }
        *per_day.entry(s.date).or_default() += s.secs;
    }

    let goal_secs = data.settings.streak_min as u64 * 60;
    let counts = |d: &NaiveDate| per_day.get(d).is_some_and(|&s| s >= goal_secs.max(1));
    let mut streak = 0;
    let mut d = today;
    // Today only extends the streak once the goal is reached; it never breaks it.
    if !counts(&d) {
        d -= Duration::days(1);
    }
    while counts(&d) {
        streak += 1;
        d -= Duration::days(1);
    }

    Stats { totals, week_days, today_idx, streak, goal_secs }
}

pub fn fmt_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m")
    } else if secs > 0 {
        format!("{secs}s")
    } else {
        "0m".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tags() {
        let (title, tags) = parse_task_input("Learn cuts #LP/Prolog  #uni #/bad/ #lp/prolog");
        assert_eq!(title, "Learn cuts");
        assert_eq!(tags, vec!["LP/Prolog", "uni", "bad"]);
    }

    #[test]
    fn folder_membership() {
        assert!(in_folder("LP/Prolog", "LP"));
        assert!(in_folder("LP", "LP"));
        assert!(!in_folder("LPX", "LP"));
    }

    #[test]
    fn parses_deadlines() {
        let now = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let p = |s| parse_deadline(s, now).unwrap().unwrap();
        assert_eq!(p("25/12 14:30"), NaiveDate::from_ymd_opt(2026, 12, 25).unwrap().and_hms_opt(14, 30, 0).unwrap());
        assert_eq!(p("25/12/14:30"), p("25/12 14:30"));
        assert_eq!(p("3/1"), NaiveDate::from_ymd_opt(2027, 1, 3).unwrap().and_hms_opt(23, 59, 0).unwrap());
        assert_eq!(p("1/2/2025 08:00").year(), 2025);
        assert_eq!(p("18:00").date(), now.date());
        assert!(parse_deadline("", now).unwrap().is_none());
        assert!(parse_deadline("32/1", now).is_err());
        assert!(parse_deadline("tomorrow", now).is_err());
    }

    #[test]
    fn folder_stats_tree() {
        let today = Local::now().date_naive();
        let mut data = Data::default();
        let mut add = |tags: &[&str], days: i64, secs: u64| {
            data.sessions.push(Session {
                task_id: 1,
                title: "a".into(),
                tags: tags.iter().map(|t| t.to_string()).collect(),
                date: today - Duration::days(days),
                secs,
            })
        };
        add(&["LP/Prolog", "LP"], 0, 60);
        add(&["LP/Haskell"], 30, 600);
        add(&[], 0, 5);
        let st = folder_stats(&data, None, today, today.year());
        let paths: Vec<&str> = st.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["LP", "LP/Haskell", "LP/Prolog", NO_FOLDER]);
        assert_eq!(st[0].totals.total, 660);
        assert_eq!(st[0].totals.today, 60);
        assert_eq!(st[1].depth, 1);
        assert!(st[2].last_child);
        assert_eq!(st[3].totals.total, 5);
    }

    #[test]
    fn year_stats_by_month_and_week() {
        let mut data = Data::default();
        data.settings.streak_min = 30;
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        for (date, mins) in [(d(2026, 1, 5), 60), (d(2026, 1, 6), 30), (d(2026, 1, 7), 40), (d(2026, 3, 2), 10), (d(2025, 12, 31), 99)] {
            data.sessions.push(Session { task_id: 1, title: "a".into(), tags: vec![], date, secs: mins * 60 });
        }
        let st = year_stats(&data, None, 2026);
        assert_eq!(st.months[0], 130 * 60);
        assert_eq!(st.month_days[0], 3);
        assert_eq!(st.months[2], 600);
        assert_eq!(st.total, 140 * 60);
        assert_eq!(st.days_studied, 4);
        assert_eq!(st.best_day, Some((d(2026, 1, 5), 3600)));
        assert_eq!(st.longest_streak, 3);
        assert_eq!(st.weeks.len(), 53); // 2026 has 53 ISO weeks
        assert_eq!(st.weeks[1].start, d(2026, 1, 5)); // week 2
        assert_eq!(st.weeks[1].secs, 130 * 60);
        assert_eq!(st.weeks[1].days, 3);
        assert_eq!(year_stats(&data, None, 2025).total, 99 * 60);
        assert_eq!(first_year(&data, 2026), 2025);
    }

    #[test]
    fn streak_respects_goal() {
        let today = Local::now().date_naive();
        let mut data = Data::default();
        data.settings.streak_min = 30;
        let mut add = |days: i64, mins: u64| {
            data.sessions.push(Session {
                task_id: 1,
                title: "a".into(),
                tags: vec![],
                date: today - Duration::days(days),
                secs: mins * 60,
            })
        };
        add(0, 10); // today not reached yet — doesn't break the streak
        add(1, 30);
        add(2, 45);
        add(3, 5); // too little — streak stops here
        add(4, 60);
        let st = compute_stats(&data, None, today);
        assert_eq!(st.streak, 2);
        assert_eq!(st.totals.today, 600);
    }
}
