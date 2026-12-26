//! The yearly review.

use crate::boards::{Big, Part, WEEKDAYS};
use crate::charts::Legend;
use crate::nuri::{Mood, Nuri};
use crate::sky::Paints;
use crate::speech::nothing_yet;
use crate::{fmt, shell, App};
use dioxus::prelude::*;
use nuri_api::*;

/// The lit part of a moon of radius `r`: 0 is new, 1 is full, light from the right.
fn lit(r: f64, part: f64) -> String {
    let part = part.clamp(0.0, 1.0);
    let edge = r * (1.0 - 2.0 * part).abs();
    let side = i32::from(part > 0.5);
    format!(
        "M0 {0:.2}A{r:.2} {r:.2} 0 0 1 0 {r:.2}A{edge:.2} {r:.2} 0 0 {side} 0 {0:.2}Z",
        -r
    )
}

fn main_agent(by: &Parts) -> usize {
    (0..3)
        .max_by(|a, b| by[*a].usd.total_cmp(&by[*b].usd))
        .unwrap_or(1)
}

fn largest(values: &[f64]) -> usize {
    (0..values.len())
        .max_by(|a, b| values[*a].total_cmp(&values[*b]))
        .unwrap_or(0)
}

/// `7월 3일부터 9월 1일까지`, or one day alone.
fn stretch(from: &str, to: &str) -> String {
    if from == to {
        fmt::date(from)
    } else {
        format!("{}부터 {}까지", fmt::date(from), fmt::date(to))
    }
}

#[component]
pub fn Years() -> Element {
    let app = use_context::<App>();
    let mut years = app.years;
    use_future(move || async move {
        loop {
            if !shell::hidden() {
                if let Ok(fresh) = shell::load_years().await {
                    if *years.peek() != fresh {
                        years.set(fresh);
                    }
                }
            }
            let pause = if years.peek().is_empty() {
                1000
            } else {
                60_000
            };
            gloo_timers::future::TimeoutFuture::new(pause).await;
        }
    });
    let mut chosen = use_signal(|| 0usize);
    let years = years.read();
    let Some(y) = years.get(chosen()).or(years.first()) else {
        let lead = if nothing_yet(&app.board.read()) {
            "아직 돌아볼 기록이 없어요. AI로 일한 날부터 여기에 쌓여요."
        } else {
            "한 해 기록을 모으고 있어요."
        };
        return rsx! {
            section { class: "board-head", div { h1 { "결산" } p { class: "lead", "{lead}" } } }
        };
    };
    let name = |y: &Year| {
        if y.year.is_empty() {
            "전체".to_string()
        } else {
            format!("{}년", y.year)
        }
    };
    let title = if y.year.is_empty() {
        format!("지금까지 {}일을 함께 일했어요.", y.used)
    } else {
        format!("{}년에는 {}일을 함께 일했어요.", y.year, y.used)
    };
    let per_day = y.sum.usd / y.used.max(1) as f64;
    let span = if y.year.is_empty() {
        let full = |d: &str| format!("{}년 {}", d.get(..4).unwrap_or_default(), fmt::date(d));
        format!("{}부터 {}까지", full(&y.from), full(&y.to))
    } else {
        stretch(&y.from, &y.to)
    };
    rsx! {
        section { class: "recap",
            svg { class: "recap-nuri", view_box: "-126 -126 252 280", "aria-hidden": "true",
                Paints {}
                Nuri { mood: Mood::Happy, pull: 0.0, look: app.look }
            }
            div {
                div { class: "seg", role: "group", "aria-label": "결산할 기간",
                    for (i, year) in years.iter().enumerate() {
                        button {
                            key: "{year.year}",
                            "aria-pressed": if year.year == y.year { "true" } else { "false" },
                            onclick: move |_| chosen.set(i),
                            {name(year)}
                        }
                    }
                }
                h1 { class: "voice", "{title}" }
                p { class: "headline", Big { sum: y.sum.clone() } }
                p { class: "lead",
                    "{span} {y.span}일 가운데 {fmt::percent(y.used as f64, y.span as f64)}에 AI를 썼고, 쓴 날에는 하루 평균 {fmt::money(per_day)}였어요."
                }
            }
        }
        Part { title: "모두 더하면",
            dl { class: "facts three",
                div { dt { "처리한 토큰" } dd { {fmt::tokens(y.sum.tokens)} } dd { class: "faint", "그중 출력은 {fmt::tokens(y.sum.kinds[5])}" } }
                div { dt { "요청" } dd { "{fmt::count(y.sum.requests)}건" } dd { class: "faint", "쓴 날 하루 평균 {fmt::count(y.sum.requests / y.used.max(1))}건" } }
                div { dt { "가장 긴 연속" } dd { "{y.streak.days}일" } dd { class: "faint", {stretch(&y.streak.from, &y.streak.to)} } }
                div { dt { "프로젝트" } dd { "{fmt::count(y.project_count)}개" } dd { class: "faint", "작업 폴더 기준" } }
                div { dt { "세션" } dd { "{fmt::count(y.sessions)}개" } dd { class: "faint", "프로그램이 자동으로 연 세션도 포함" } }
                div { dt { "캐시가 아낀 비용" } dd { "약 {fmt::money(y.saved)}" } dd { class: "faint", "캐시 없이 모두 새로 보냈다면 더 냈을 금액" } }
            }
        }
        Moons { months: y.months.clone(), whole: y.year.is_empty() }
        Part { title: "가장 큰 작업", note: "비용이 큰 세션 순서예요. 제목이 남지 않은 옛 세션은 프로젝트 이름으로 적었어요.",
            ol { class: "works",
                for (i, w) in y.works.iter().enumerate() {
                    li { key: "{i}",
                        span { class: "place", "{i + 1}" }
                        i { class: "dot a{w.agent}" }
                        div { class: "row-main",
                            p { class: "row-title", {w.title.clone().unwrap_or_else(|| format!("{}에서 한 작업", w.project))} }
                            p { class: "faint", "{w.project}, {stretch(&w.from, &w.to)}" if w.days > 1 { " {w.days}일 동안" } }
                        }
                        div { class: "row-end",
                            p { class: "num", {fmt::money(w.usd)} }
                            p { class: "faint", "요청 {fmt::count(w.requests)}건" }
                        }
                    }
                }
            }
        }
        Part { title: "프로젝트", note: "비용이 큰 {y.projects.len()}개", tools: rsx! { Legend {} },
            Shares { projects: y.projects.clone() }
            if y.unplaced >= 1.0 {
                p { class: "faint foot", "{fmt::money(y.unplaced)}는 로그가 먼저 지워져 어느 프로젝트였는지 알 수 없어요. 이 순위에서는 뺐습니다." }
            }
        }
        Part { title: "모델이 바뀌어 온 길", note: "원이 클수록 그달에 많이 썼어요. 처음 쓴 순서로 놓았습니다.",
            Eras { models: y.models.clone(), months: y.months.iter().map(|m| m.month.clone()).collect::<Vec<_>>() }
        }
        Records { year: y.clone() }
    }
}

#[component]
fn Moons(months: Vec<Month>, whole: bool) -> Element {
    let costs: Vec<f64> = months.iter().map(|m| usd(&m.by)).collect();
    let peak = largest(&costs);
    let most = costs.get(peak).copied().unwrap_or(0.0).max(1e-9);
    let mut chosen = use_signal(|| None::<String>);
    let shown = chosen()
        .and_then(|c| months.iter().find(|m| m.month == c))
        .or(months.get(peak))
        .cloned();
    rsx! {
        Part { title: if whole { "달마다" } else { "열두 달" }, note: "클수록 많이 쓴 달이고, 둥글게 찰수록 쉬지 않고 일한 달이에요.",
            div { class: "moons", style: "--months:{months.len()}",
                for (i, m) in months.iter().enumerate() {
                    {
                        let cost = costs[i];
                        let r = if cost > 0.0 { 6.0 + 40.0 * (cost / most).sqrt() } else { 3.0 };
                        let part = m.used as f64 / m.days.max(1) as f64;
                        let key = m.month.clone();
                        let on = shown.as_ref().is_some_and(|s| s.month == m.month);
                        rsx! {
                            button {
                                key: "{m.month}",
                                "aria-pressed": if on { "true" } else { "false" },
                                "aria-label": "{fmt::month(&m.month)} {fmt::money(cost)}",
                                onmouseenter: {
                                    let key = key.clone();
                                    move |_| chosen.set(Some(key.clone()))
                                },
                                onclick: move |_| chosen.set(Some(key.clone())),
                                svg { view_box: "-48 -48 96 96", "aria-hidden": "true",
                                    circle { class: "dark-side", r: "{r:.1}" }
                                    if part > 0.0 {
                                        path { class: "s{main_agent(&m.by)}", d: lit(r, part) }
                                    }
                                }
                                span { {fmt::month(&m.month)} }
                            }
                        }
                    }
                }
            }
            if let Some(m) = shown {
                p { class: "moon-line",
                    b { if whole { "{m.month.get(..4).unwrap_or_default()}년 " } "{fmt::month(&m.month)}" }
                    span { class: "num", {fmt::money(usd(&m.by))} }
                    span { "{m.days}일 가운데 {m.used}일" }
                    if !m.model.is_empty() { span { "주로 쓴 모델은 {m.model}" } }
                    if !m.project.is_empty() { span { "가장 큰 프로젝트는 {m.project}" } }
                }
            }
        }
    }
}

#[component]
fn Shares(projects: Vec<Share>) -> Element {
    let most = projects.first().map_or(1.0, |p| usd(&p.by)).max(1e-9);
    rsx! {
        ol { class: "shares",
            for p in projects.iter() {
                li { key: "{p.name}",
                    span { class: "rank-name", "{p.name}" }
                    span { class: "track",
                        for a in [1, 0, 2] {
                            if p.by[a].usd > 0.0 {
                                b { key: "{a}", class: "a{a}", style: "width:{100.0 * p.by[a].usd / most:.2}%" }
                            }
                        }
                    }
                    span { class: "num", {fmt::money(usd(&p.by))} }
                    span { class: "faint", "세션 {fmt::count(p.sessions)}개" }
                }
            }
        }
    }
}

#[component]
fn Eras(models: Vec<ModelYear>, months: Vec<String>) -> Element {
    let most = models
        .iter()
        .flat_map(|m| &m.months)
        .copied()
        .fold(1e-9, f64::max);
    let mut over = use_signal(|| None::<(usize, usize)>);
    let caption = over()
        .and_then(|(m, i)| {
            let model = models.get(m)?;
            Some(format!(
                "{} {}, {}",
                fmt::month(months.get(i)?),
                model.name,
                fmt::money(*model.months.get(i)?)
            ))
        })
        .unwrap_or_else(|| "원에 마우스를 올리면 금액이 보여요".into());
    rsx! {
            div { class: "scroll",
                div { class: "eras", style: "--months:{months.len()}", onmouseleave: move |_| over.set(None),
                    span {}
                    for (i, m) in months.iter().enumerate() {
                        span { key: "h{i}", class: "faint", {fmt::month(m)} }
                    }
                    span {}
                    for (row, m) in models.iter().enumerate() {
                        div { key: "{row}", class: "era-row",
    span { class: "era-name", "{m.name}" }
                        for (i, x) in m.months.iter().enumerate() {
                            span {
                                key: "{i}",
                                class: "era",
                                onmouseenter: move |_| over.set(Some((row, i))),
                                if *x > 0.0 {
                                    i { class: "a{m.agent}", style: "--size:{(x / most).sqrt():.3}" }
                                }
                            }
                        }
                        span { class: "num", {fmt::money(m.usd)} }
    }
                    }
                }
            }
            p { class: "caption", "{caption}" }
        }
}

#[component]
fn Records(year: Year) -> Element {
    let hour = largest(&year.hours);
    let day = largest(&year.week);
    let all: f64 = year.hours.iter().sum();
    let night: f64 = year.hours.iter().take(6).sum();
    let months: Vec<f64> = year.months.iter().map(|m| usd(&m.by)).collect();
    let busiest = year.months.get(largest(&months));
    let weekday =
        |text: &str| weekday(text).map_or(String::new(), |d| format!(" {}요일", WEEKDAYS[d]));
    rsx! {
        Part { title: "기억할 기록",
            dl { class: "records",
                if let Some((best, cost)) = year.days.first() {
                    div { dt { "가장 많이 쓴 날" } dd { "{fmt::date(best)}{weekday(best)}" } dd { {fmt::money(*cost)} } }
                }
                if let Some(m) = busiest {
                    div { dt { "가장 바빴던 달" } dd { {fmt::month(&m.month)} } dd { {fmt::money(usd(&m.by))} } }
                }
                div { dt { "가장 많이 쓴 시간" } dd { "{hour}시부터 {hour + 1}시까지" } dd { {fmt::money(year.hours.get(hour).copied().unwrap_or(0.0))} } }
                div { dt { "가장 많이 쓴 요일" } dd { "{WEEKDAYS[day % 7]}요일" } dd { {fmt::money(year.week.get(day).copied().unwrap_or(0.0))} } }
                div { dt { "새벽에 쓴 비율" } dd { "0시부터 6시까지" } dd { {fmt::percent(night, all)} } }
            }
            if year.days.len() > 1 {
                p { class: "faint foot",
                    "그다음으로 많이 쓴 날은 "
                    {year.days[1..].iter().map(|(d, x)| format!("{} {}", fmt::date(d), fmt::money(*x))).collect::<Vec<_>>().join(", ")}
                    "예요."
                }
            }
        }
    }
}

/// Monday is 0 (Sakamoto's method).
fn weekday(date: &str) -> Option<usize> {
    let mut parts = date.split('-').map(|p| p.parse::<usize>().ok());
    let (mut y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    const SHIFT: [usize; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    if m < 3 {
        y -= 1;
    }
    let sunday_first = (y + y / 4 - y / 100 + y / 400 + SHIFT.get(m.checked_sub(1)?)? + d) % 7;
    Some((sunday_first + 6) % 7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moons_fill_from_the_right() {
        // A crescent's inner edge bends right, a gibbous one's left, a half is straight.
        assert_eq!(
            lit(10.0, 0.25),
            "M0 -10.00A10.00 10.00 0 0 1 0 10.00A5.00 10.00 0 0 0 0 -10.00Z"
        );
        assert!(lit(10.0, 0.5).contains("A0.00 10.00"));
        assert!(lit(10.0, 1.0).ends_with("A10.00 10.00 0 0 1 0 -10.00Z"));
    }

    #[test]
    fn dates_and_stretches() {
        assert_eq!(weekday("2026-12-26"), Some(5));
        assert_eq!(weekday("2026-02-02"), Some(0));
        assert_eq!(weekday("x"), None);
        assert_eq!(stretch("2026-07-03", "2026-07-03"), "7월 3일");
        assert_eq!(
            stretch("2026-07-03", "2026-09-01"),
            "7월 3일부터 9월 1일까지"
        );
        assert_eq!(largest(&[1.0, 5.0, 2.0]), 1);
    }
}
