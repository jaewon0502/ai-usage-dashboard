//! The `/api/board` document. The server fills it and the browser reads it, so a
//! field that changes on one side fails to compile on the other.

use serde::{Deserialize, Serialize};

/// Index into every `[_; 3]` here. The order never changes: colours follow it.
pub const AGENTS: [&str; 3] = ["Codex", "Claude", "Grok"];
/// Index into every `[_; 4]` here: today, 7 days, 30 days, everything.
pub const PERIODS: usize = 4;
/// Name of the group for use whose folder nobody recorded.
pub const UNKNOWN: &str = "폴더 정보 없음";
/// Quarter hours in a session's activity strip.
pub const STRIP: usize = 96;
/// Days in a project's trend.
pub const TREND: usize = 30;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Part {
    pub tokens: i64,
    pub usd: f64,
}

/// One column of a chart, split by agent.
pub type Parts = [Part; 3];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Sum {
    pub by: Parts,
    /// input, cached, 5-minute write, 1-hour write, unknown write, output
    pub kinds: [i64; 6],
    pub tokens: i64,
    /// Tokens that have a published price. `usd` covers only these.
    pub priced: i64,
    pub usd: f64,
    pub requests: i64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// The first refresh is running. `at` is 0 when there is nothing to show yet.
    #[default]
    Loading,
    Ready,
    /// The last refresh failed; the numbers are the last good ones.
    Stale,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub status: Status,
    /// Unix milliseconds of the calculation.
    pub at: i64,
    pub live: Live,
    pub today: Today,
    /// Every day from the first record to today, gaps included.
    pub days: Vec<Day>,
    pub windows: Vec<Window>,
    pub projects: Vec<Project>,
    pub sessions: Vec<Session>,
    pub facts: Facts,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub five: Sum,
    pub hour: Sum,
    /// 60 whole minutes; the last one is the current minute.
    pub minutes: Vec<Parts>,
    /// Minute of the day of the last column.
    pub end: i64,
    pub latest: Vec<Request>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub agent: usize,
    pub model: String,
    pub at: i64,
    pub tokens: i64,
    pub cached: i64,
    pub output: i64,
    pub usd: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Today {
    pub hours: Vec<Parts>,
    /// Yesterday's cost by hour, for comparison.
    pub yesterday: Vec<f64>,
    /// Median cost by this time of day over the recent days that had any use.
    pub usual: Option<f64>,
    pub usual_days: usize,
    /// Median cost up to each hour, 0 to 24; empty without a usual.
    pub pace: Vec<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Day {
    /// `2026-12-26`
    pub day: String,
    /// Monday is 0.
    pub weekday: usize,
    pub by: Parts,
    pub requests: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub sum: Sum,
    /// Cost of the same number of days just before; none for today and everything.
    pub before: Option<f64>,
    pub models: Vec<Model>,
    /// Cost by weekday and hour, 7 x 24.
    pub week: Vec<Vec<f64>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub name: String,
    pub agent: usize,
    pub sum: Sum,
    /// USD per million tokens: input, cache read, cache write, output.
    pub rates: Option<[Option<f64>; 4]>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Project {
    pub name: String,
    /// Where it was last worked on.
    pub place: String,
    pub periods: [Usage; PERIODS],
    pub trend: Vec<f64>,
    pub last: i64,
    /// Largest models of the last 30 days.
    pub models: Vec<(String, f64)>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub by: Parts,
    pub requests: i64,
    pub sessions: i64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Activity {
    /// The turn ended and the person has not answered yet.
    Waiting,
    Working,
    Quiet,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Session {
    /// As the agent's app names it; none for a session it never named.
    pub title: Option<String>,
    pub project: String,
    pub agent: usize,
    pub model: String,
    pub activity: Activity,
    /// First request ever and last request.
    pub first: i64,
    pub last: i64,
    /// Cost, tokens and requests of the last 24 hours.
    pub usd: f64,
    pub tokens: i64,
    pub requests: i64,
    /// Subagents that worked for it.
    pub helpers: usize,
    /// Cost per quarter hour; the last one ends now.
    pub strip: Vec<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub files: usize,
    pub refresh_ms: f64,
    pub duplicates: i64,
    pub excluded: i64,
    pub first_day: String,
    pub frozen_before: String,
    pub prices_checked: String,
    pub sources: Vec<(String, String)>,
    pub cloud: Cloud,
    /// The folders searched for logs.
    #[serde(default)]
    pub looked: Vec<String>,
}

/// The copy of the history file in another folder.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Cloud {
    pub on: bool,
    /// That folder is Google Drive's.
    #[serde(default)]
    pub drive: bool,
    /// When the copy there was made; 0 for never.
    pub at: i64,
    /// Since when a newer history waits to be copied; 0 when the copy is current.
    pub behind_since: i64,
}

impl Sum {
    pub fn add(&mut self, other: &Sum) {
        for i in 0..3 {
            self.by[i].tokens += other.by[i].tokens;
            self.by[i].usd += other.by[i].usd;
        }
        for (a, b) in self.kinds.iter_mut().zip(other.kinds) {
            *a += b;
        }
        self.tokens += other.tokens;
        self.priced += other.priced;
        self.usd += other.usd;
        self.requests += other.requests;
    }
}

pub fn usd(parts: &Parts) -> f64 {
    parts.iter().map(|p| p.usd).sum()
}

pub fn tokens(parts: &Parts) -> i64 {
    parts.iter().map(|p| p.tokens).sum()
}

/// The `/api/years` document: one review per calendar year, then one of everything.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Year {
    /// `2026`, or empty for everything.
    pub year: String,
    pub from: String,
    pub to: String,
    pub sum: Sum,
    /// Days with any use, out of the days from `from` to `to`.
    pub used: i64,
    pub span: i64,
    pub streak: Streak,
    /// Costliest days, most first.
    pub days: Vec<(String, f64)>,
    pub months: Vec<Month>,
    /// Cost by hour of the day and by weekday from Monday.
    pub hours: Vec<f64>,
    pub week: Vec<f64>,
    /// What the cached tokens would have cost more as plain input, less what
    /// writing them to the cache cost.
    pub saved: f64,
    pub sessions: i64,
    pub projects: Vec<Share>,
    /// Number of all projects; `projects` holds the largest.
    pub project_count: i64,
    /// Cost whose log was deleted before anything remembered its folder.
    pub unplaced: f64,
    pub models: Vec<ModelYear>,
    /// Costliest sessions, most first.
    pub works: Vec<Work>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Streak {
    pub days: i64,
    pub from: String,
    pub to: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Month {
    /// `2026-07`
    pub month: String,
    pub by: Parts,
    pub used: i64,
    /// Days of the month that have passed.
    pub days: i64,
    pub model: String,
    pub project: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Share {
    pub name: String,
    pub by: Parts,
    pub sessions: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ModelYear {
    pub name: String,
    pub agent: usize,
    pub usd: f64,
    /// Cost in each of the year's `months`.
    pub months: Vec<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Work {
    pub title: Option<String>,
    pub project: String,
    pub agent: usize,
    pub from: String,
    pub to: String,
    /// Days it was worked on.
    pub days: i64,
    pub usd: f64,
    pub requests: i64,
}
