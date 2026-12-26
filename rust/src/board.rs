//! Builds the `/api/board` document.

use crate::index::{Bucket, Counters, Metrics, Past, Result, Slice, UsageIndex};
use crate::normalize::{local, PROVIDERS};
use crate::pricing::Rates;
use crate::sessions::{
    activity, codex_titles, main_log, session_key, session_of, tail_of, Folders, Places, Tail, Turn,
};
use crate::year::years;
use chrono::{DateTime, Datelike, Duration, NaiveDate, Timelike, Utc};
use nuri_api::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

const SLOW_EVERY: std::time::Duration = std::time::Duration::from_secs(30);
const USUAL_DAYS: usize = 14;

pub struct Input<'a> {
    pub rows: &'a [Bucket],
    pub recent: &'a [Bucket],
    pub past: Past<'a>,
    pub counters: &'a Counters,
    pub metrics: &'a Metrics,
    /// The folders searched for logs.
    pub looked: &'a [String],
}

/// Every row to count: frozen days replace the live index's older rows.
fn merged<'a>(input: &Input<'a>) -> Vec<&'a Bucket> {
    let cutoff = input.past.cutoff.as_ref();
    let mut rows: Vec<&Bucket> = input
        .rows
        .iter()
        .filter(|r| cutoff.is_none_or(|c| r.day >= *c))
        .collect();
    if cutoff.is_some() {
        rows.extend(input.past.rows);
    }
    rows
}

pub fn agent(provider: &str) -> usize {
    PROVIDERS.iter().position(|p| *p == provider).unwrap_or(0)
}

fn at(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// Hour of the day of a bucket. Its last request, not the start of its UTC hour,
/// surely lies in the bucket's own day.
pub fn hour(bucket: &Bucket) -> Option<usize> {
    Some(local(at(&bucket.last_at)?).hour() as usize)
}

pub fn put(parts: &mut Parts, provider: &str, tokens: i64, usd: Option<f64>) {
    let part = &mut parts[agent(provider)];
    part.tokens += tokens;
    part.usd += usd.unwrap_or(0.0);
}

pub fn sum<'a>(rows: impl IntoIterator<Item = &'a Bucket>) -> Sum {
    let mut sum = Sum::default();
    for r in rows {
        put(&mut sum.by, &r.provider, r.total, r.usd);
        for (a, b) in sum.kinds.iter_mut().zip(r.tokens) {
            *a += b;
        }
        sum.tokens += r.total;
        sum.priced += r.matched;
        sum.usd += r.usd.unwrap_or(0.0);
        sum.requests += r.requests;
    }
    sum
}

fn live(recent: &[Bucket], now: DateTime<Utc>) -> Live {
    let local = local(now);
    let end = now.timestamp().div_euclid(60);
    let mut minutes = vec![Parts::default(); 60];
    let (mut five, mut hour) = (Vec::new(), Vec::new());
    let mut latest = Vec::new();
    for r in recent {
        let Some(time) = at(&r.last_at) else { continue };
        let age = now - time;
        if age >= Duration::zero() && age <= Duration::minutes(60) {
            hour.push(r);
            if age <= Duration::minutes(5) {
                five.push(r);
            }
        }
        let slot = 59 + time.timestamp().div_euclid(60) - end;
        if let Some(column) = usize::try_from(slot).ok().and_then(|s| minutes.get_mut(s)) {
            put(column, &r.provider, r.total, r.usd);
        }
        if latest.len() < 12 {
            latest.push(Request {
                agent: agent(&r.provider),
                model: r.model.clone(),
                at: time.timestamp_millis(),
                tokens: r.total,
                cached: r.tokens[1],
                output: r.tokens[5],
                usd: r.usd,
            });
        }
    }
    Live {
        five: sum(five),
        hour: sum(hour),
        minutes,
        end: i64::from(local.hour() * 60 + local.minute()),
        latest,
    }
}

struct Usual {
    by_now: Option<f64>,
    days: usize,
    pace: Vec<f64>,
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    (values[(n - 1) / 2] + values[n / 2]) / 2.0
}

/// Median cost up to each hour and up to now, over the days before today that had
/// any use. Three days are the least that make a "usual".
fn usual(rows: &[&Bucket], now: DateTime<Utc>) -> Usual {
    let local = local(now);
    let today = local.date_naive();
    let first = (today - Duration::days(USUAL_DAYS as i64)).to_string();
    let today = today.to_string();
    let mut days: BTreeMap<&str, [f64; 24]> = BTreeMap::new();
    for r in rows.iter().filter(|r| r.day >= first && r.day < today) {
        let day = days.entry(&r.day).or_default();
        if let Some(h) = hour(r) {
            day[h] += r.usd.unwrap_or(0.0);
        }
    }
    let n = days.len();
    if n < 3 {
        return Usual {
            by_now: None,
            days: n,
            pace: Vec::new(),
        };
    }
    // `at` is a time of day in hours; a part of an hour counts in proportion.
    let until = |at: f64| {
        let cost = |hours: &[f64; 24]| -> f64 {
            let share = |h: usize| (at - h as f64).clamp(0.0, 1.0);
            hours.iter().enumerate().map(|(h, x)| x * share(h)).sum()
        };
        median(days.values().map(cost).collect())
    };
    Usual {
        by_now: Some(until(
            f64::from(local.hour()) + f64::from(local.minute()) / 60.0,
        )),
        days: n,
        pace: (0..=24).map(|h| until(f64::from(h))).collect(),
    }
}

fn window(rows: &[&Bucket], rates: &Rates, today: NaiveDate, days: Option<i64>) -> Window {
    let start = |days: i64| (today - Duration::days(days - 1)).to_string();
    let last = today.to_string();
    let from = days.map_or(String::new(), start);
    let picked: Vec<&Bucket> = rows
        .iter()
        .copied()
        .filter(|r| from <= r.day && r.day <= last)
        .collect();
    let before = days.filter(|d| *d > 1).map(|d| {
        let first = start(2 * d);
        sum(rows
            .iter()
            .copied()
            .filter(|r| first <= r.day && r.day < from))
        .usd
    });
    let mut models: BTreeMap<&str, Vec<&Bucket>> = BTreeMap::new();
    let mut week = vec![vec![0.0; 24]; 7];
    for r in &picked {
        models.entry(&r.model).or_default().push(r);
        let day = NaiveDate::parse_from_str(&r.day, "%Y-%m-%d").ok();
        if let (Some(day), Some(hour)) = (day, hour(r)) {
            week[day.weekday().num_days_from_monday() as usize][hour] += r.usd.unwrap_or(0.0);
        }
    }
    let mut models: Vec<Model> = models
        .into_iter()
        .map(|(name, group)| Model {
            name: name.into(),
            agent: agent(&group[0].provider),
            rates: rates.for_model(name).map(|(provider, r)| match provider {
                "anthropic" => [r[0], r[1], r[2], r[4]],
                _ => [r[0], r[1], r[2], r[3]],
            }),
            sum: sum(group),
        })
        .collect();
    models.sort_by(|a, b| {
        (b.sum.usd, b.sum.tokens)
            .partial_cmp(&(a.sum.usd, a.sum.tokens))
            .unwrap()
    });
    Window {
        sum: sum(picked),
        before,
        models,
        week,
    }
}

fn days(rows: &[&Bucket], today: NaiveDate) -> Vec<Day> {
    let mut found: BTreeMap<NaiveDate, Day> = BTreeMap::new();
    for r in rows {
        let Ok(day) = NaiveDate::parse_from_str(&r.day, "%Y-%m-%d") else {
            continue;
        };
        let entry = found.entry(day).or_default();
        put(&mut entry.by, &r.provider, r.total, r.usd);
        entry.requests += r.requests;
    }
    let first = found.keys().next().copied().unwrap_or(today);
    first
        .iter_days()
        .take_while(|d| *d <= today)
        .map(|d| Day {
            day: d.to_string(),
            weekday: d.weekday().num_days_from_monday() as usize,
            ..found.remove(&d).unwrap_or_default()
        })
        .collect()
}

#[derive(Default)]
struct Group {
    place: String,
    periods: [Usage; PERIODS],
    seen: [HashSet<String>; PERIODS],
    trend: Vec<f64>,
    last: i64,
    models: HashMap<String, f64>,
}

/// One session's use of one model on one day, with its project worked out.
#[derive(Debug, Clone, Default)]
pub struct Use {
    /// Empty when no log says which session it was.
    pub session: String,
    pub project: String,
    pub place: String,
    pub title: Option<String>,
    pub day: NaiveDate,
    pub at: i64,
    pub agent: usize,
    pub model: String,
    pub requests: i64,
    pub tokens: i64,
    pub usd: f64,
}

/// The parts that look at every session ever, so they are made less often.
struct Slow {
    made: Instant,
    day: String,
    projects: Vec<Project>,
    years: Vec<Year>,
}

pub struct Boards {
    places: Places,
    folders: Folders,
    slow: Option<Slow>,
}

impl Boards {
    pub fn new(places: Places) -> Self {
        Self {
            places,
            folders: Folders::default(),
            slow: None,
        }
    }

    /// Sessions of history and of the retained logs in one shape.
    fn uses(&mut self, past: &[Slice], retained: Vec<Slice>) -> Vec<Use> {
        let mut titles: HashMap<String, Option<String>> = HashMap::new();
        let codex = codex_titles(&Path::new(&self.places.home).join(".codex/session_index.jsonl"));
        let mut uses = Vec::with_capacity(past.len() + retained.len());
        let history = past.iter().map(|s| (s, false));
        for (s, live) in history.chain(retained.iter().map(|s| (s, true))) {
            let Ok(day) = NaiveDate::parse_from_str(&s.day, "%Y-%m-%d") else {
                continue;
            };
            let session = if live {
                session_key(&s.source)
            } else {
                s.source.clone()
            };
            let (project, place) = if s.provider == "grok" {
                ("Grok (폴더 정보 없음)".into(), String::new())
            } else if live {
                self.places.project_of(self.folders.of(&s.source))
            } else {
                self.places.project_of(s.folder.as_deref())
            };
            let title = if live {
                let read = || tail_of(Path::new(&main_log(&s.source))).and_then(|t| t.title);
                titles.entry(session.clone()).or_insert_with(read).clone()
            } else {
                s.title.clone()
            };
            uses.push(Use {
                title: title.or_else(|| codex.get(&session).cloned()),
                session,
                project,
                place,
                day,
                at: at(&s.last_at).map_or(0, |t| t.timestamp_millis()),
                agent: agent(&s.provider),
                model: s.model.clone(),
                requests: s.requests,
                tokens: s.total,
                usd: s.usd.unwrap_or(0.0),
            });
        }
        uses
    }

    fn projects(uses: &[Use], today: NaiveDate) -> Vec<Project> {
        // By name alone: a project folder that moved is still one project.
        let mut groups: BTreeMap<&str, Group> = BTreeMap::new();
        for u in uses {
            let age = (today - u.day).num_days();
            let group = groups.entry(&u.project).or_default();
            group.trend.resize(TREND, 0.0);
            for (i, limit) in [1, 7, 30, i64::MAX].into_iter().enumerate() {
                if (0..limit).contains(&age) {
                    let usage = &mut group.periods[i];
                    usage.by[u.agent].tokens += u.tokens;
                    usage.by[u.agent].usd += u.usd;
                    usage.requests += u.requests;
                    if !u.session.is_empty() && !group.seen[i].contains(&u.session) {
                        group.seen[i].insert(u.session.clone());
                    }
                }
            }
            if (0..TREND as i64).contains(&age) {
                group.trend[TREND - 1 - age as usize] += u.usd;
                *group.models.entry(u.model.clone()).or_default() += u.usd;
            }
            if u.at >= group.last {
                (group.last, group.place) = (u.at, u.place.clone());
            }
        }
        groups
            .into_iter()
            .map(|(name, mut g)| {
                for (usage, seen) in g.periods.iter_mut().zip(&g.seen) {
                    usage.sessions = seen.len() as i64;
                }
                let mut models: Vec<_> = g.models.into_iter().collect();
                models.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                models.truncate(4);
                Project {
                    name: name.into(),
                    place: g.place,
                    periods: g.periods,
                    trend: g.trend,
                    last: g.last,
                    models,
                }
            })
            .collect()
    }

    /// Sessions of the last day, each with its main log file.
    fn sessions(&mut self, slices: Vec<Slice>, now: DateTime<Utc>) -> Vec<(Session, String)> {
        struct Open {
            session: Session,
            path: Option<String>,
            helpers: HashSet<String>,
            helper_last: Option<i64>,
            folder: Option<String>,
        }
        let now_ms = now.timestamp_millis();
        let quarter = now_ms.div_euclid(900_000);
        let mut open: HashMap<String, Open> = HashMap::new();
        for s in slices.into_iter().filter(|s| s.provider != "grok") {
            let Some(time) = at(&s.last_at).map(|t| t.timestamp_millis()) else {
                continue;
            };
            let (key, helper) = session_of(&s.source);
            let entry = open.entry(key.into()).or_insert_with(|| Open {
                session: Session {
                    title: None,
                    project: String::new(),
                    agent: agent(&s.provider),
                    model: String::new(),
                    activity: Activity::Quiet,
                    first: time,
                    last: 0,
                    usd: 0.0,
                    tokens: 0,
                    requests: 0,
                    helpers: 0,
                    strip: vec![0.0; STRIP],
                },
                path: None,
                helpers: HashSet::new(),
                helper_last: None,
                folder: None,
            });
            if helper {
                entry.helper_last = entry.helper_last.max(Some(time));
                if !entry.helpers.contains(&s.source) {
                    entry.helpers.insert(s.source.clone());
                }
            }
            if entry.folder.is_none() || (!helper && entry.path.is_none()) {
                entry.folder = self.folders.of(&s.source).map(str::to_string);
            }
            if !helper {
                entry.path = Some(s.source);
            }
            let session = &mut entry.session;
            session.first = session.first.min(time);
            if time >= session.last {
                session.last = time;
                if !helper || session.model.is_empty() {
                    session.model = s.model;
                }
            }
            session.usd += s.usd.unwrap_or(0.0);
            session.tokens += s.total;
            session.requests += s.requests;
            let slot = STRIP as i64 - 1 - (quarter - time.div_euclid(900_000));
            if let Some(cell) = usize::try_from(slot)
                .ok()
                .and_then(|i| session.strip.get_mut(i))
            {
                *cell += s.usd.unwrap_or(0.0);
            }
        }
        let codex = if open.values().any(|o| o.session.agent == agent("codex")) {
            codex_titles(&Path::new(&self.places.home).join(".codex/session_index.jsonl"))
        } else {
            HashMap::new()
        };
        let mut sessions: Vec<(Session, String)> = open
            .into_iter()
            .map(|(key, entry)| {
                let path = entry.path.unwrap_or(format!("{key}.jsonl"));
                let tail = tail_of(Path::new(&path)).unwrap_or(Tail {
                    turn: Turn::Unknown,
                    written: 0,
                    title: None,
                });
                let mut session = entry.session;
                session.activity = activity(tail.turn, tail.written, entry.helper_last, now_ms);
                // A Codex log is named `rollout-<time>-<36-character id>`.
                let id = key.len().checked_sub(36).and_then(|at| key.get(at..));
                session.title = tail.title.or_else(|| codex.get(id?).cloned());
                session.helpers = entry.helpers.len();
                session.project = self.places.project_of(entry.folder.as_deref()).0;
                (session, path)
            })
            .collect();
        sessions.sort_by_key(|(s, _)| (s.activity, std::cmp::Reverse(s.last)));
        sessions
    }

    /// The reviews that belong to the last board built.
    pub fn years(&self) -> Vec<Year> {
        self.slow.as_ref().map_or(Vec::new(), |s| s.years.clone())
    }

    pub fn build(
        &mut self,
        input: &Input,
        index: &UsageIndex,
        rates: &Rates,
        now: DateTime<Utc>,
    ) -> Result<Board> {
        let rows = merged(input);
        let today = local(now).date_naive();
        let today_text = today.to_string();
        let fresh = self
            .slow
            .as_ref()
            .is_some_and(|s| s.made.elapsed() < SLOW_EVERY && s.day == today_text);
        if !fresh {
            let from = input.past.cutoff.as_deref().unwrap_or("");
            let uses = self.uses(input.past.slices, index.by_source(rates, from)?);
            self.slow = Some(Slow {
                made: Instant::now(),
                day: today_text.clone(),
                projects: Self::projects(&uses, today),
                years: years(&rows, &uses, rates, today),
            });
        }
        let projects = self.slow.as_ref().unwrap().projects.clone();

        let mut hours = vec![Parts::default(); 24];
        for r in rows.iter().filter(|r| r.day == today_text) {
            if let Some(h) = hour(r) {
                put(&mut hours[h], &r.provider, r.total, r.usd);
            }
        }
        let mut yesterday = vec![0.0; 24];
        let yesterday_text = (today - Duration::days(1)).to_string();
        for r in rows.iter().filter(|r| r.day == yesterday_text) {
            if let Some(h) = hour(r) {
                yesterday[h] += r.usd.unwrap_or(0.0);
            }
        }
        let usual = usual(&rows, now);
        let mut sessions = self.sessions(index.since(rates, now - Duration::hours(24))?, now);
        for (session, path) in &mut sessions {
            let first = index.first_in(rates, path)?;
            if let Some(first) = first.as_deref().and_then(at) {
                session.first = session.first.min(first.timestamp_millis());
            }
        }
        let days = days(&rows, today);
        let counter = |key: &str| input.counters.get(key).copied().unwrap_or(0);
        let indexed: i64 = input.rows.iter().map(|r| r.requests).sum();
        let sources = rates.sources.as_array().into_iter().flatten();
        Ok(Board {
            status: Status::Ready,
            at: now.timestamp_millis(),
            live: live(input.recent, now),
            today: Today {
                hours,
                yesterday,
                usual: usual.by_now,
                usual_days: usual.days,
                pace: usual.pace,
            },
            windows: [Some(1), Some(7), Some(30), None]
                .into_iter()
                .map(|d| window(&rows, rates, today, d))
                .collect(),
            projects,
            sessions: sessions.into_iter().map(|(s, _)| s).collect(),
            facts: Facts {
                files: input.metrics.files,
                refresh_ms: input.metrics.refresh_ms,
                duplicates: (counter("observations") - indexed).max(0) + counter("repeat"),
                excluded: [
                    "missing_usage",
                    "invalid_usage",
                    "invalid_timestamp",
                    "malformed",
                ]
                .map(counter)
                .iter()
                .sum(),
                first_day: days.first().map(|d| d.day.clone()).unwrap_or_default(),
                frozen_before: input.past.cutoff.clone().unwrap_or_default(),
                prices_checked: rates.verified_at.clone(),
                sources: sources
                    .filter_map(|s| Some((s["label"].as_str()?.into(), s["url"].as_str()?.into())))
                    .collect(),
                cloud: Cloud::default(),
                looked: input.looked.to_vec(),
            },
            days,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bucket(day: &str, hour: &str, usd: f64) -> Bucket {
        Bucket {
            day: day.into(),
            provider: "claude".into(),
            model: "claude-opus-5-6".into(),
            last_at: format!("{hour}:59:59+00:00"),
            requests: 1,
            total: 10,
            matched: 10,
            usd: Some(usd),
            ..Bucket::default()
        }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    // 10:30 on 26 December in Korea.
    fn now() -> DateTime<Utc> {
        "2026-12-26T01:30:00Z".parse().unwrap()
    }

    #[test]
    fn usual_is_the_median_by_this_time_of_day() {
        let rows = [
            bucket("2026-12-25", "2026-12-25T00", 10.0), // 09:00, whole
            bucket("2026-12-25", "2026-12-25T01", 10.0), // 10:00, half of it
            bucket("2026-12-25", "2026-12-25T03", 99.0), // 12:00, later than now
            bucket("2026-12-24", "2026-12-24T00", 30.0),
            bucket("2026-12-23", "2026-12-23T00", 20.0),
            bucket("2026-12-26", "2026-12-26T00", 500.0), // today
            bucket("2026-12-01", "2026-12-01T00", 500.0), // too long ago
        ];
        let rows: Vec<&Bucket> = rows.iter().collect();
        let found = usual(&rows, now());
        assert_eq!((found.days, found.pace.len()), (3, 25));
        assert!(near(found.by_now.unwrap(), 20.0));
        assert!(near(found.pace[9], 0.0) && near(found.pace[10], 20.0));
        assert!(near(found.pace[24], 30.0));
        let few = usual(&rows[..3], now());
        assert_eq!((few.by_now, few.days, few.pace.len()), (None, 1, 0));
    }

    #[test]
    fn minutes_and_the_frozen_cutoff() {
        let make = |day: &str, at: &str, total: i64| Bucket {
            last_at: at.into(),
            total,
            ..bucket(day, &at[..13], 1.0)
        };
        // 00:30:20 on 25 December in Korea.
        let now: DateTime<Utc> = "2026-12-24T15:30:20Z".parse().unwrap();
        let rows = [
            make("2026-12-10", "2026-12-10T01:00:00+00:00", 1000), // replaced by history
            make("2026-12-24", "2026-12-24T14:49:59.500000+00:00", 10),
            make("2026-12-25", "2026-12-24T15:29:59+00:00", 5),
        ];
        let frozen = [make("2026-12-10", "2026-12-10T01:00:00+00:00", 7)];
        let input = Input {
            rows: &rows,
            recent: &[],
            past: Past {
                cutoff: Some("2026-12-17".into()),
                rows: &frozen,
                slices: &[],
                version: String::new(),
            },
            counters: &Counters::new(),
            metrics: &Metrics::default(),
            looked: &[],
        };
        assert_eq!(merged(&input).iter().map(|r| r.total).sum::<i64>(), 22);

        let live = live(&[rows[2].clone(), rows[1].clone()], now);
        let column = |i: usize| tokens(&live.minutes[i]);
        assert_eq!((live.minutes.len(), live.end), (60, 30));
        assert_eq!((column(59), column(58)), (0, 5));
        // 14:49:59.5 belongs to 23:49, half a second before the next minute.
        assert_eq!((column(18), column(19)), (10, 0));
        assert_eq!((live.five.tokens, live.hour.tokens), (5, 15));
    }

    #[test]
    fn windows_compare_with_the_days_before() {
        let rows = [
            bucket("2026-12-26", "2026-12-25T15", 1.0), // 00:00 on Saturday
            bucket("2026-12-20", "2026-12-20T03", 2.0),
            bucket("2026-12-19", "2026-12-19T03", 4.0),
            bucket("2026-12-13", "2026-12-13T03", 8.0),
            bucket("2026-12-12", "2026-12-12T03", 16.0),
        ];
        let rows: Vec<&Bucket> = rows.iter().collect();
        let today = local(now()).date_naive();
        let rates = crate::pricing::card();
        let week = window(&rows, &rates, today, Some(7));
        assert!(near(week.sum.usd, 3.0));
        assert!(near(week.before.unwrap(), 12.0));
        assert!(near(week.week[5][0], 1.0));
        assert_eq!(
            week.models[0].rates,
            Some([Some(4.0), Some(0.2), Some(5.0), Some(20.0)])
        );
        assert_eq!(window(&rows, &rates, today, None).before, None);
        let days = days(&rows, today);
        assert_eq!((days.len(), days[14].weekday), (15, 5));
        assert_eq!(days[2].requests, 0);
    }

    #[test]
    fn projects_join_worktrees_and_count_sessions_once() {
        let mut boards = Boards::new(Places::new(Path::new("/Users/me"), &[]));
        let dir = std::env::temp_dir().join(format!("nuri-projects-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/subagents")).unwrap();
        let write = |name: &str, cwd: &str| {
            let path = dir.join(name);
            std::fs::write(&path, format!("{{\"cwd\":\"{cwd}\"}}\n")).unwrap();
            path.to_string_lossy().into_owned()
        };
        let main = write("a.jsonl", "/Users/me/Downloads/shop");
        let helper = write(
            "a/subagents/agent-1.jsonl",
            "/Users/me/Downloads/shop/.claude/worktrees/w",
        );
        let slice = |source: &str, day: &str, usd: f64| Slice {
            source: source.into(),
            day: day.into(),
            provider: "claude".into(),
            model: "claude-opus-5-6".into(),
            last_at: format!("{day}T01:00:00+00:00"),
            requests: 2,
            total: 10,
            usd: Some(usd),
            ..Slice::default()
        };
        let today = local(now()).date_naive();
        let retained = vec![
            slice(&main, "2026-12-26", 1.0),
            slice(&helper, "2026-12-26", 2.0),
        ];
        // The same session before the cutoff, when its log could be gone already.
        let past = Slice {
            folder: Some("/Users/me/Downloads/shop/crates".into()),
            ..slice("a", "2026-12-01", 4.0)
        };
        let uses = boards.uses(&[past], retained);
        assert!(uses.iter().all(|u| u.session == "a"));
        let projects = Boards::projects(&uses, today);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(projects.len(), 1);
        let p = &projects[0];
        assert_eq!((p.name.as_str(), p.periods[0].sessions), ("shop", 1));
        assert!(near(usd(&p.periods[0].by), 3.0) && near(usd(&p.periods[2].by), 7.0));
        assert!(near(p.trend[29], 3.0) && near(p.trend[4], 4.0));
    }
}
