//! The yearly review: what a whole year of use looked like.

use crate::board::{agent, hour, put, sum, Use};
use crate::index::Bucket;
use crate::pricing::Rates;
use chrono::{Datelike, Duration, NaiveDate};
use nuri_api::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const DAYS: usize = 5;
const PROJECTS: usize = 10;
const MODELS: usize = 10;
pub const WORKS: usize = 12;

fn date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()
}

/// Net saving of prompt caching for one row, at the short-prompt list price.
fn saved(rates: &Rates, row: &Bucket) -> f64 {
    let Some((provider, r)) = rates.for_model(&row.model) else {
        return 0.0;
    };
    let Some(input) = r[0] else { return 0.0 };
    // [cached, 5-minute write, 1-hour write, other write]
    let paid = match provider {
        "anthropic" => [r[1], r[2], r[3], None],
        _ => [r[1], r[2], r[2], r[2]],
    };
    let tokens = [row.tokens[1], row.tokens[2], row.tokens[3], row.tokens[4]];
    let gain = |(tokens, rate): (i64, Option<f64>)| {
        rate.map_or(0.0, |rate| tokens as f64 * (input - rate) / 1e6)
    };
    tokens.into_iter().zip(paid).map(gain).sum()
}

fn longest(days: &BTreeSet<NaiveDate>) -> Streak {
    let mut best = Streak::default();
    let mut start: Option<NaiveDate> = None;
    let mut last: Option<NaiveDate> = None;
    for &day in days {
        if last.is_none_or(|l| l + Duration::days(1) != day) {
            start = Some(day);
        }
        last = Some(day);
        let from = start.unwrap_or(day);
        let length = (day - from).num_days() + 1;
        if length > best.days {
            best = Streak {
                days: length,
                from: from.to_string(),
                to: day.to_string(),
            };
        }
    }
    best
}

/// The key with the largest value; the earlier name wins a tie.
fn top<'a>(costs: &BTreeMap<&'a str, f64>) -> &'a str {
    costs
        .iter()
        .fold(
            ("", 0.0),
            |best, (name, x)| {
                if *x > best.1 {
                    (name, *x)
                } else {
                    best
                }
            },
        )
        .0
}

fn months_between(from: NaiveDate, to: NaiveDate) -> Vec<(i32, u32)> {
    let mut found = Vec::new();
    let (mut year, mut month) = (from.year(), from.month());
    while (year, month) <= (to.year(), to.month()) {
        found.push((year, month));
        (year, month) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
    }
    found
}

fn review(
    year: Option<i32>,
    rows: &[&Bucket],
    uses: &[&Use],
    rates: &Rates,
    first: NaiveDate,
    today: NaiveDate,
) -> Year {
    // A calendar year is shown whole up to today, also before the first record.
    let (from, to) = match year {
        Some(y) => (
            NaiveDate::from_ymd_opt(y, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(y, 12, 31).unwrap().min(today),
        ),
        None => (first, today),
    };
    let mut worked = BTreeSet::new();
    let mut by_day: BTreeMap<&str, f64> = BTreeMap::new();
    let mut hours = vec![0.0; 24];
    let mut week = vec![0.0; 7];
    let mut months: BTreeMap<String, Month> = BTreeMap::new();
    let mut month_models: HashMap<&str, BTreeMap<&str, f64>> = HashMap::new();
    let mut models: BTreeMap<&str, (usize, BTreeMap<&str, f64>)> = BTreeMap::new();
    for (y, m) in months_between(from, to) {
        let start = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
        let days = start
            .iter_days()
            .take_while(|d| d.month() == m && *d <= today)
            .count();
        let month = format!("{y}-{m:02}");
        months.insert(
            month.clone(),
            Month {
                month,
                days: days as i64,
                ..Month::default()
            },
        );
    }
    for r in rows {
        let Some(day) = date(&r.day) else { continue };
        let usd = r.usd.unwrap_or(0.0);
        let key = &r.day[..7];
        *by_day.entry(&r.day).or_default() += usd;
        week[day.weekday().num_days_from_monday() as usize] += usd;
        if let Some(h) = hour(r) {
            hours[h] += usd;
        }
        if let Some(month) = months.get_mut(key) {
            put(&mut month.by, &r.provider, r.total, r.usd);
            month.used += i64::from(worked.insert(day));
        }
        *month_models
            .entry(key)
            .or_default()
            .entry(&r.model)
            .or_default() += usd;
        let model = models
            .entry(&r.model)
            .or_insert_with(|| (agent(&r.provider), BTreeMap::new()));
        *model.1.entry(key).or_default() += usd;
    }

    #[derive(Default)]
    struct Group<'a> {
        by: Parts,
        sessions: HashSet<&'a str>,
    }
    #[derive(Default)]
    struct Task<'a> {
        title: Option<&'a str>,
        last: NaiveDate,
        first: Option<NaiveDate>,
        project: &'a str,
        agent: usize,
        days: BTreeSet<NaiveDate>,
        usd: f64,
        requests: i64,
    }
    let mut projects: BTreeMap<&str, Group> = BTreeMap::new();
    let mut month_projects: HashMap<String, BTreeMap<&str, f64>> = HashMap::new();
    let mut tasks: BTreeMap<&str, Task> = BTreeMap::new();
    let mut unplaced = 0.0;
    for u in uses {
        if u.project == UNKNOWN {
            unplaced += u.usd;
            continue;
        }
        let group = projects.entry(&u.project).or_default();
        group.by[u.agent].tokens += u.tokens;
        group.by[u.agent].usd += u.usd;
        if u.session.is_empty() {
            continue;
        }
        group.sessions.insert(&u.session);
        *month_projects
            .entry(u.day.to_string()[..7].into())
            .or_default()
            .entry(&u.project)
            .or_default() += u.usd;
        let task = tasks.entry(&u.session).or_default();
        task.title = task.title.or(u.title.as_deref());
        task.first = Some(task.first.map_or(u.day, |d| d.min(u.day)));
        if u.day >= task.last || task.project.is_empty() {
            (task.last, task.project, task.agent) = (u.day.max(task.last), &u.project, u.agent);
        }
        task.days.insert(u.day);
        task.usd += u.usd;
        task.requests += u.requests;
    }
    for (key, month) in &mut months {
        month.model = month_models.get(key.as_str()).map_or("", top).into();
        month.project = month_projects.get(key).map_or("", top).into();
    }
    let sessions = tasks.len() as i64;
    let mut works: Vec<Work> = tasks
        .into_values()
        .map(|t| Work {
            title: t.title.map(str::to_string),
            project: t.project.into(),
            agent: t.agent,
            from: t.first.unwrap_or(t.last).to_string(),
            to: t.last.to_string(),
            days: t.days.len() as i64,
            usd: t.usd,
            requests: t.requests,
        })
        .collect();
    works.sort_by(|a, b| b.usd.total_cmp(&a.usd));
    works.truncate(WORKS);
    let project_count = projects.len() as i64;
    let mut projects: Vec<Share> = projects
        .into_iter()
        .map(|(name, g)| Share {
            name: name.into(),
            by: g.by,
            sessions: g.sessions.len() as i64,
        })
        .collect();
    projects.sort_by(|a, b| usd(&b.by).total_cmp(&usd(&a.by)));
    projects.truncate(PROJECTS);
    let mut models: Vec<ModelYear> = models
        .into_iter()
        .map(|(name, (agent, costs))| ModelYear {
            name: name.into(),
            agent,
            usd: costs.values().sum(),
            months: months
                .keys()
                .map(|m| costs.get(m.as_str()).copied().unwrap_or(0.0))
                .collect(),
        })
        .collect();
    models.sort_by(|a, b| b.usd.total_cmp(&a.usd));
    models.truncate(MODELS);
    // In the order they came into use, so the table reads as a history.
    let start = |m: &ModelYear| m.months.iter().position(|x| *x > 0.0);
    models.sort_by_key(start);
    let mut days: Vec<(String, f64)> = by_day.into_iter().map(|(d, x)| (d.into(), x)).collect();
    days.sort_by(|a, b| b.1.total_cmp(&a.1));
    days.truncate(DAYS);
    Year {
        year: year.map_or(String::new(), |y| y.to_string()),
        from: from.to_string(),
        to: to.to_string(),
        sum: sum(rows.iter().copied()),
        used: worked.len() as i64,
        span: (to - from).num_days() + 1,
        streak: longest(&worked),
        days,
        months: months.into_values().collect(),
        hours,
        week,
        saved: rows.iter().map(|r| saved(rates, r)).sum(),
        sessions,
        projects,
        project_count,
        unplaced,
        models,
        works,
    }
}

/// Fewer days than this do not make a year worth looking back on.
const LEAST_DAYS: i64 = 7;

/// The newest year first, then everything when there is more than one year.
pub fn years(rows: &[&Bucket], uses: &[Use], rates: &Rates, today: NaiveDate) -> Vec<Year> {
    let days: Vec<NaiveDate> = rows.iter().filter_map(|r| date(&r.day)).collect();
    let Some(first) = days.iter().min().copied() else {
        return Vec::new();
    };
    let found: BTreeSet<i32> = days.iter().map(|d| d.year()).collect();
    let mut years: Vec<Year> = found
        .iter()
        .rev()
        .map(|y| {
            let prefix = format!("{y}-");
            let rows: Vec<&Bucket> = rows
                .iter()
                .copied()
                .filter(|r| r.day.starts_with(&prefix))
                .collect();
            let uses: Vec<&Use> = uses.iter().filter(|u| u.day.year() == *y).collect();
            review(Some(*y), &rows, &uses, rates, first, today)
        })
        .filter(|y| y.used >= LEAST_DAYS || y.year == today.year().to_string())
        .collect();
    if found.len() > 1 {
        let uses: Vec<&Use> = uses.iter().collect();
        years.push(review(None, rows, &uses, rates, first, today));
    }
    years
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(day: &str, hour: &str, model: &str, usd: f64) -> Bucket {
        Bucket {
            day: day.into(),
            last_at: format!("{hour}:59:59+00:00"),
            provider: "claude".into(),
            model: model.into(),
            requests: 1,
            tokens: [0, 1_000_000, 1_000_000, 0, 0, 0],
            total: 2_000_000,
            matched: 2_000_000,
            usd: Some(usd),
        }
    }

    fn work(session: &str, project: &str, day: &str, usd: f64) -> Use {
        Use {
            session: session.into(),
            project: project.into(),
            title: (session == "s1").then(|| "큰 작업".into()),
            day: date(day).unwrap(),
            agent: 1,
            requests: 1,
            tokens: 1,
            usd,
            ..Use::default()
        }
    }

    #[test]
    fn a_year_in_review() {
        let rows = [
            row("2025-12-31", "2025-12-30T20", "claude-opus-5", 1.0),
            row("2026-02-01", "2026-02-01T00", "claude-opus-5", 5.0),
            row("2026-02-02", "2026-02-02T00", "claude-opus-5", 2.0),
            row("2026-02-03", "2026-02-03T00", "claude-opus-5-6", 3.0),
            row("2026-03-10", "2026-03-10T00", "claude-opus-5-6", 9.0),
        ];
        let rows: Vec<&Bucket> = rows.iter().collect();
        let uses = [
            work("s1", "app", "2026-02-01", 5.0),
            work("s1", "app", "2026-02-02", 2.0),
            work("s2", "site", "2026-03-10", 6.0),
            work("s0", "old", "2025-12-31", 1.0),
            work("", UNKNOWN, "2026-02-03", 3.0),
        ];
        let today = date("2026-03-15").unwrap();
        let rates = crate::pricing::card();
        let all = years(&rows, &uses, &rates, today);
        let names: Vec<&str> = all.iter().map(|y| y.year.as_str()).collect();
        // One day of 2025 is no year; it still counts in the last review.
        assert_eq!(names, ["2026", ""]);

        let y = &all[0];
        assert_eq!((y.used, y.span, y.sum.requests), (4, 74, 4));
        assert_eq!((y.streak.days, y.streak.to.as_str()), (3, "2026-02-03"));
        assert_eq!(y.days[0], ("2026-03-10".to_string(), 9.0));
        let months: Vec<(&str, i64, i64)> = y
            .months
            .iter()
            .map(|m| (m.month.as_str(), m.used, m.days))
            .collect();
        assert_eq!(
            months,
            [("2026-01", 0, 31), ("2026-02", 3, 28), ("2026-03", 1, 15)]
        );
        assert_eq!(y.months[1].project, "app");
        assert_eq!(y.months[1].model, "claude-opus-5");
        assert_eq!((y.sessions, y.project_count, y.unplaced), (2, 2, 3.0));
        let first = &y.works[0];
        assert_eq!((first.title.as_deref(), first.days), (Some("큰 작업"), 2));
        assert_eq!((first.from.as_str(), first.usd), ("2026-02-01", 7.0));
        // Both began in February, so the costlier one leads; over all time Opus 5 began
        // earlier and leads although it cost less.
        assert_eq!(y.models[0].months, [0.0, 3.0, 9.0]);
        assert_eq!(all[1].models[0].name, "claude-opus-5");
        // Everything spans the turn of the year.
        assert_eq!(all[1].months.len(), 4);
        assert_eq!((all[1].span, all[1].used), (75, 5));
    }

    #[test]
    fn cache_savings_are_net_of_writes() {
        // Opus 5.6: input 4, cache read 0.2, five-minute write 5 per million.
        let r = row("2026-02-01", "2026-02-01T00", "claude-opus-5-6", 5.2);
        assert!((saved(&crate::pricing::card(), &r) - (3.8 - 1.0)).abs() < 1e-9);
        let unknown = row("2026-02-01", "2026-02-01T00", "mystery", 0.0);
        assert_eq!(saved(&crate::pricing::card(), &unknown), 0.0);
    }
}
