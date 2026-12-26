//! The boards about now; the yearly review is in `year.rs`.

use crate::charts::{Bar, Cell, Columns, Heat, Legend, Metric, Pace, Strip, Trend};
use crate::sky::{Moon, Sky};
use crate::speech::{compared, folder_name, nothing_yet, speech};
use crate::{fmt, shell, App};
use dioxus::prelude::*;
use nuri_api::*;

const PERIOD_NAMES: [&str; PERIODS] = ["오늘", "7일", "30일", "전체"];
pub const WEEKDAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];

fn app() -> App {
    use_context::<App>()
}

#[component]
fn Periods() -> Element {
    let mut period = app().period;
    rsx! {
        div { class: "seg", role: "group", "aria-label": "기간",
            for (i, name) in PERIOD_NAMES.iter().enumerate() {
                button {
                    key: "{i}",
                    "aria-pressed": if period() == i { "true" } else { "false" },
                    onclick: move |_| period.set(i),
                    "{name}"
                }
            }
        }
    }
}

#[component]
fn Metrics() -> Element {
    let mut metric = app().metric;
    rsx! {
        div { class: "seg small", role: "group", "aria-label": "차트에 볼 값",
            for (value, name) in [(Metric::Cost, "비용"), (Metric::Tokens, "토큰")] {
                button {
                    key: "{name}",
                    "aria-pressed": if metric() == value { "true" } else { "false" },
                    onclick: move |_| metric.set(value),
                    "{name}"
                }
            }
        }
    }
}

/// A stretch of a board: its name and controls in the margin, its content beside.
#[component]
pub fn Part(
    title: String,
    #[props(default)] note: String,
    #[props(default)] class: String,
    #[props(default = VNode::empty())] tools: Element,
    children: Element,
) -> Element {
    rsx! {
        section { class: "part {class}",
            header {
                h2 { "{title}" }
                if !note.is_empty() {
                    p { class: "faint", "{note}" }
                }
                {tools}
            }
            div { class: "body", {children} }
        }
    }
}

/// A large cost, with what follows the number kept small.
#[component]
pub fn Big(sum: Sum) -> Element {
    let text = fmt::cost(&sum);
    let (number, rest) = match text.split_once(' ') {
        Some((number, rest)) if number.starts_with('$') => (number.to_string(), rest.to_string()),
        _ => (text, String::new()),
    };
    rsx! {
        "{number}"
        if !rest.is_empty() { small { "{rest}" } }
    }
}

/// Only these small pieces redraw every second.
#[component]
pub fn Ago(at: i64, after: String) -> Element {
    let now = app().now;
    rsx! {
        {fmt::ago(now() - at)}
        "{after}"
    }
}

fn name_of(s: &Session) -> String {
    s.title.clone().unwrap_or_else(|| "이름 없는 세션".into())
}

#[component]
fn SessionRows(sessions: Vec<Session>, wide: bool) -> Element {
    let at = app().board.read().at;
    rsx! {
        ul { class: if wide { "sessions wide" } else { "sessions" },
            for (i, s) in sessions.iter().enumerate() {
                li { key: "{i}",
                    i { class: if s.activity == Activity::Waiting { "dot gold" } else { "dot a{s.agent}" } }
                    div { class: "row-main",
                        p { class: "row-title", title: name_of(s), {name_of(s)} }
                        p { class: "faint",
                            "{s.project}, {s.model}"
                            if s.helpers > 0 { ", 서브에이전트 {s.helpers}개" }
                        }
                    }
                    if wide {
                        Strip { values: s.strip.clone(), agent: s.agent }
                    }
                    div { class: "row-end",
                        p { class: "num", {fmt::money(s.usd)} }
                        p { class: "faint", "요청 {fmt::count(s.requests)}건" }
                    }
                    div { class: "row-end when",
                        p {
                            Ago {
                                at: s.last,
                                after: if s.activity == Activity::Waiting { " 끝남" } else { "" },
                            }
                        }
                        p { class: "faint", "{fmt::when(s.first, at)} 시작" }
                    }
                }
            }
        }
    }
}

fn those(board: &Board, activity: Activity) -> Vec<Session> {
    let found = board.sessions.iter().filter(|s| s.activity == activity);
    found.cloned().collect()
}

// ---------------------------------------------------------------- now

#[component]
pub fn Now() -> Element {
    let app = app();
    let board = app.board.read();
    let say = speech(&board, (app.offline)());
    let today = board
        .windows
        .first()
        .map(|w| w.sum.clone())
        .unwrap_or_default();
    // Full speed from about ten requests a minute.
    let pull = board.live.five.requests as f64 / 50.0;
    let end = board.live.end;
    let new = nothing_yet(&board);
    let empty = board.at == 0 || new;
    let minutes: Vec<Bar> = board
        .live
        .minutes
        .iter()
        .enumerate()
        .map(|(i, parts)| {
            let at = (end - 59 + i as i64).rem_euclid(1440);
            let name = format!("{:02}:{:02}", at / 60, at % 60);
            Bar {
                tick: (at % 10 == 0).then(|| name.clone()),
                title: name,
                parts: *parts,
            }
        })
        .collect();
    let (waiting, working) = (
        those(&board, Activity::Waiting),
        those(&board, Activity::Working),
    );
    let moons: Vec<Moon> = waiting
        .iter()
        .chain(&working)
        .map(|s| Moon {
            title: name_of(s),
            agent: s.agent,
            waiting: s.activity == Activity::Waiting,
            cost: s.usd,
        })
        .collect();
    let (hour, five) = (&board.live.hour, &board.live.five);
    rsx! {
        section { class: "hero",
            Sky {
                hours: board.today.hours.clone(),
                yesterday: board.today.yesterday.clone(),
                days: board.days.clone(),
                moons,
                minute: end,
                mood: say.mood,
                pull,
                look: app.look,
            }
            div { class: "hero-text",
                h1 { class: "voice", "{say.title}" }
                for line in say.more.iter() {
                    p { key: "{line}", class: "more", "{line}" }
                }
                if !empty {
                    div { class: "spent",
                        p { class: "spent-value", Big { sum: today.clone() } }
                        p { class: "spent-note",
                            "오늘 쓴 비용이에요. "
                            {compared(today.usd, board.today.usual, board.today.usual_days)}
                        }
                    }
                    dl { class: "facts",
                        div { dt { "최근 1시간" } dd { {fmt::cost(hour)} } dd { class: "faint", "요청 {fmt::count(hour.requests)}건" } }
                        div { dt { "최근 5분" } dd { {fmt::cost(five)} } dd { class: "faint", "요청 {fmt::count(five.requests)}건" } }
                        div { dt { "오늘 토큰" } dd { {fmt::tokens(today.tokens)} } dd { class: "faint", "요청 {fmt::count(today.requests)}건" } }
                    }
                }
                if new {
                    div { class: "first",
                        p { "Claude Code, Codex, Grok이 이 컴퓨터에 남기는 기록을 읽어요. 아래 폴더를 찾아봤는데 비어 있거나 없었어요." }
                        ul { for path in board.facts.looked.iter() { li { key: "{path}", code { "{path}" } } } }
                        p { "이 가운데 하나로 일을 시작하면 몇 초 뒤 여기에 나타나요. 새로고침하지 않아도 돼요." }
                    }
                }
                details { class: "how",
                    summary { "이 그림 읽는 법" }
                    p { "바깥 별 하나가 지난 1년의 하루예요. 많이 쓴 날일수록 크고, 그날 가장 많이 쓴 AI의 색을 띱니다. 한 주 안에서 이어 일한 날은 별자리로 이었어요." }
                    p { "안쪽 고리는 24시간이에요. 색이 있는 칸이 오늘, 옅은 칸이 어제입니다." }
                    p { "누리 곁을 도는 달은 일하는 세션이고, 위쪽에 멈춘 금색 달은 답을 기다리는 세션이에요." }
                }
            }
        }
        if !waiting.is_empty() {
            Part { title: "내 차례", note: "끝내고 답을 기다려요", class: "asks",
                SessionRows { sessions: waiting, wide: false }
            }
        }
        if !new {
            Part { title: "일하는 중", note: "비용은 최근 24시간",
                tools: rsx! { a { class: "link", href: "#sessions", "세션 모두 보기" } },
                if working.is_empty() {
                    p { class: "empty", "지금 일하는 세션이 없어요." }
                } else {
                    SessionRows { sessions: working, wide: true }
                }
            }
        }
        if !empty {
            Part { title: "오늘의 속도", note: "0시부터 쌓인 비용",
                Pace { hours: board.today.hours.clone(), usual: board.today.pace.clone(), minute: end }
            }
        }
        Part { title: "최근 60분", tools: rsx! { Metrics {} Legend {} },
            Columns { bars: minutes, metric: (app.metric)(), label: "최근 60분 분 단위 사용량" }
        }
        Part { title: "최근 요청",
            ul { class: "requests",
                for (i, r) in board.live.latest.iter().take(8).enumerate() {
                    li { key: "{i}",
                        i { class: "dot a{r.agent}" }
                        div { class: "row-main",
                            p { "{r.model}" }
                            p { class: "faint", "토큰 {fmt::tokens(r.tokens)}, 출력 {fmt::tokens(r.output)}" }
                        }
                        div { class: "row-end",
                            p { class: "num", {r.usd.map_or("단가 없음".into(), fmt::money)} }
                            p { class: "faint", Ago { at: r.at, after: "" } }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- sessions

#[component]
pub fn Sessions() -> Element {
    let board = app().board.read().clone();
    let spent: f64 = board.sessions.iter().map(|s| s.usd).sum();
    rsx! {
        section { class: "board-head",
            div {
                h1 { "세션" }
                p { class: "lead",
                    if board.sessions.is_empty() {
                        "지난 24시간 동안 일한 세션이 없어요."
                    } else {
                        "지난 24시간 동안 세션 {board.sessions.len()}개가 {fmt::money(spent)}만큼 일했어요."
                    }
                }
            }
        }
        SessionGroup { activity: Activity::Waiting, title: "내 차례", note: "작업을 끝낸 지 3시간이 안 된 세션이에요. 앱에서 이미 닫은 세션도 섞일 수 있어요." }
        SessionGroup { activity: Activity::Working, title: "일하는 중", note: "지금 요청을 보내고 있어요." }
        SessionGroup { activity: Activity::Quiet, title: "쉬는 중", note: "24시간 안에 일했고 지금은 멈췄어요." }
    }
}

#[component]
fn SessionGroup(activity: Activity, title: String, note: String) -> Element {
    let mut all = use_signal(|| false);
    let mut found = those(&app().board.read(), activity);
    let total = found.len();
    if !all() {
        found.truncate(10);
    }
    let class = if activity == Activity::Waiting && total > 0 {
        "asks"
    } else {
        ""
    };
    rsx! {
        Part { title: "{title} {total}", note, class,
            if total == 0 {
                p { class: "empty", "해당하는 세션이 없어요." }
            } else {
                div { class: "session-axis faint", "aria-hidden": "true",
                    p {
                        span { "24시간 전" }
                        span { "지금" }
                    }
                }
                SessionRows { sessions: found, wide: true }
                if total > 10 {
                    button { class: "link more-button", onclick: move |_| all.toggle(),
                        if all() { "접기" } else { "{total - 10}개 더 보기" }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- flow

fn change(now: f64, before: Option<f64>, days: &str) -> String {
    match before {
        Some(before) if before > 0.0 => {
            let ratio = now / before;
            if (0.95..1.05).contains(&ratio) {
                format!("그 전 {days}과 비슷해요")
            } else if ratio >= 2.0 {
                format!("그 전 {days}의 {ratio:.1}배예요")
            } else if ratio > 1.0 {
                format!("그 전 {days}보다 {:.0}% 늘었어요", (ratio - 1.0) * 100.0)
            } else {
                format!("그 전 {days}보다 {:.0}% 줄었어요", (1.0 - ratio) * 100.0)
            }
        }
        _ => String::new(),
    }
}

/// Bars for the period: hours, days, or whole weeks for everything.
fn flow_bars(board: &Board, period: usize) -> Vec<Bar> {
    if period == 0 {
        return board
            .today
            .hours
            .iter()
            .enumerate()
            .map(|(h, parts)| Bar {
                title: format!("{h}시부터 {}시까지", h + 1),
                tick: (h % 3 == 0).then(|| format!("{h}시")),
                parts: *parts,
            })
            .collect();
    }
    if period < 3 {
        let n = if period == 1 { 7 } else { 30 };
        let days = &board.days[board.days.len().saturating_sub(n)..];
        return days
            .iter()
            .enumerate()
            .map(|(i, d)| Bar {
                title: format!("{} {}요일", fmt::date(&d.day), WEEKDAYS[d.weekday]),
                tick: (n == 7 || (days.len() - 1 - i).is_multiple_of(5)).then(|| fmt::date(&d.day)),
                parts: d.by,
            })
            .collect();
    }
    let mut bars: Vec<Bar> = Vec::new();
    let mut month = String::new();
    for d in &board.days {
        if d.weekday == 0 || bars.is_empty() {
            let name = fmt::date(&d.day);
            let this = name.split(' ').next().unwrap_or_default().to_string();
            let tick = (this != month).then(|| this.clone());
            month = this;
            // Labels closer than three weeks would overlap; the later one stays.
            if tick.is_some() {
                let near = bars.len().saturating_sub(2);
                bars[near..].iter_mut().for_each(|b| b.tick = None);
            }
            bars.push(Bar {
                title: format!("{name}부터 한 주"),
                tick,
                parts: Parts::default(),
            });
        }
        let last = bars.last_mut().unwrap();
        for a in 0..3 {
            last.parts[a].tokens += d.by[a].tokens;
            last.parts[a].usd += d.by[a].usd;
        }
    }
    bars
}

fn calendar(days: &[Day]) -> (Vec<Cell>, Vec<(usize, String)>) {
    let lead = days.first().map_or(0, |d| d.weekday);
    let empty = Cell {
        title: String::new(),
        value: None,
    };
    let mut cells = vec![empty; lead];
    let mut tops: Vec<(usize, String)> = Vec::new();
    let mut month = String::new();
    for d in days {
        let name = fmt::date(&d.day);
        let this = name.split(' ').next().unwrap_or_default().to_string();
        let column = cells.len() / 7;
        if this != month {
            // Labels closer than three weeks would overlap; the later one stays.
            if tops.last().is_some_and(|(c, _)| column < c + 3) {
                tops.pop();
            }
            tops.push((column, this.clone()));
            month = this;
        }
        cells.push(Cell {
            title: format!("{name} {}요일", WEEKDAYS[d.weekday]),
            value: Some(usd(&d.by)),
        });
    }
    (cells, tops)
}

#[component]
pub fn Flow() -> Element {
    let app = app();
    let board = app.board.read();
    let period = (app.period)();
    let window = board.windows.get(period).cloned().unwrap_or_default();
    let mut table = use_signal(|| false);
    let bars = flow_bars(&board, period);
    let (cells, tops) = calendar(&board.days);
    let note = match period {
        0 => compared(window.sum.usd, board.today.usual, board.today.usual_days),
        1 | 2 => change(window.sum.usd, window.before, PERIOD_NAMES[period]),
        _ => format!(
            "{}년 {}부터 모은 기록이에요",
            board.facts.first_day.get(..4).unwrap_or_default(),
            fmt::date(&board.facts.first_day)
        ),
    };
    // Rows are hours and columns are weekdays turned on their side: 7 rows, 24 columns.
    let week: Vec<Cell> = (0..24)
        .flat_map(|h| (0..7).map(move |d| (d, h)))
        .map(|(d, h)| Cell {
            title: format!("{}요일 {h}시", WEEKDAYS[d]),
            value: window.week.get(d).and_then(|r| r.get(h)).copied(),
        })
        .collect();
    let peak = week
        .iter()
        .max_by(|a, b| a.value.partial_cmp(&b.value).unwrap())
        .filter(|c| c.value.unwrap_or(0.0) > 0.0)
        .map(|c| format!("{}에 가장 많이 썼어요", c.title))
        .unwrap_or_default();
    let kinds = window.sum.kinds;
    let written = kinds[2] + kinds[3] + kinds[4];
    let hours = (0..24)
        .step_by(3)
        .map(|h| (h, format!("{h}시")))
        .collect::<Vec<_>>();
    let sides = |all: bool| -> Vec<String> {
        WEEKDAYS
            .iter()
            .enumerate()
            .map(|(i, d)| {
                if all || i % 2 == 0 {
                    d.to_string()
                } else {
                    String::new()
                }
            })
            .collect()
    };
    rsx! {
        section { class: "board-head",
            div {
                h1 { "흐름" }
                p { class: "headline", Big { sum: window.sum.clone() } }
                p { class: "lead", "{note}" }
            }
            Periods {}
        }
        Part {
            title: ["시간별", "날짜별", "날짜별", "주별"][period],
            tools: rsx! {
                Metrics {}
                Legend {}
                button { class: "link", "aria-pressed": if table() { "true" } else { "false" }, onclick: move |_| table.toggle(),
                    if table() { "차트로 보기" } else { "표로 보기" }
                }
            },
            if table() {
                div { class: "scroll",
                    table {
                        thead { tr {
                            th { "기간" }
                            for a in [1, 0, 2] { th { key: "{a}", {AGENTS[a]} } }
                            th { "비용" }
                            th { "토큰" }
                        } }
                        tbody {
                            for (i, b) in bars.iter().enumerate().rev().filter(|(_, b)| tokens(&b.parts) > 0) {
                                tr { key: "{i}",
                                    td { "{b.title}" }
                                    for a in [1, 0, 2] { td { key: "{a}", {fmt::money(b.parts[a].usd)} } }
                                    td { {fmt::money(usd(&b.parts))} }
                                    td { {fmt::tokens(tokens(&b.parts))} }
                                }
                            }
                        }
                    }
                }
            } else {
                Columns { bars, metric: (app.metric)(), label: "기간별 사용량" }
            }
        }
        Part { title: "토큰 구성", note: "캐시를 다시 읽는 토큰은 단가가 낮아요",
            dl { class: "facts four",
                div { dt { "처리한 토큰" } dd { {fmt::tokens(window.sum.tokens)} } dd { class: "faint", "요청 {fmt::count(window.sum.requests)}건" } }
                div { dt { "다시 읽은 캐시" } dd { {fmt::percent(kinds[1] as f64, window.sum.tokens as f64)} } dd { class: "faint", {fmt::tokens(kinds[1])} } }
                div { dt { "새로 읽고 저장" } dd { {fmt::percent((kinds[0] + written) as f64, window.sum.tokens as f64)} } dd { class: "faint", {fmt::tokens(kinds[0] + written)} } }
                div { dt { "출력" } dd { {fmt::percent(kinds[5] as f64, window.sum.tokens as f64)} } dd { class: "faint", {fmt::tokens(kinds[5])} } }
            }
        }
        Part { title: "하루하루", note: "전체 기간의 날짜별 비용",
            Heat { cells, tops, sides: sides(false), rows: 7, class: "calendar",
                hint: format!("기록이 있는 날은 {}일이에요", board.days.iter().filter(|d| d.requests > 0).count()) }
        }
        Part { title: "언제 많이 쓰나", note: "{PERIOD_NAMES[period]} 기간의 요일과 시간별 비용",
            Heat { cells: week, tops: hours, sides: sides(true), rows: 7, class: "week", hint: peak }
        }
    }
}

// ---------------------------------------------------------------- projects

#[component]
pub fn Projects() -> Element {
    let app = app();
    let board = app.board.read();
    let period = (app.period)();
    let mut chosen = use_signal(|| None::<String>);
    let mut all = use_signal(|| false);
    let mut list: Vec<&Project> = board
        .projects
        .iter()
        .filter(|p| p.periods[period].requests > 0 && p.name != UNKNOWN)
        .collect();
    let cost = |p: &Project| usd(&p.periods[period].by);
    list.sort_by(|a, b| cost(b).total_cmp(&cost(a)));
    let most = list.first().map_or(1.0, |p| cost(p)).max(1e-9);
    let spent: f64 = list.iter().map(|p| cost(p)).sum();
    let total = board.windows.get(period).map_or(0.0, |w| w.sum.usd);
    let id = |p: &Project| p.name.clone();
    let picked = chosen()
        .and_then(|c| list.iter().find(|p| id(p) == c).copied())
        .or(list.first().copied());
    let recent: Vec<&Session> = board
        .sessions
        .iter()
        .filter(|s| picked.is_some_and(|p| p.name == s.project))
        .take(5)
        .collect();
    let today = board.days.len();
    let titles: Vec<String> = (0..TREND)
        .map(|i| {
            let at = (today + i).checked_sub(TREND);
            at.and_then(|at| board.days.get(at))
                .map_or(String::new(), |d| fmt::date(&d.day))
        })
        .collect();
    let limit = if all() { usize::MAX } else { 12 };
    rsx! {
        section { class: "board-head",
            div {
                h1 { "프로젝트" }
                p { class: "lead",
                    if let Some(first) = list.first() {
                        "{first.name}에 가장 많이 썼어요. 전체의 {fmt::percent(cost(first), total)}예요."
                    } else {
                        "이 기간에는 기록이 없어요."
                    }
                }
            }
            Periods {}
        }
        div { class: "split",
            section {
                header { class: "list-head", h2 { "비용이 큰 순서" } Legend {} }
                ol { class: "ranks",
                    for p in list.iter().take(limit) {
                        li { key: "{p.name}",
                            button {
                                class: "rank",
                                "aria-pressed": if picked.is_some_and(|c| id(c) == id(p)) { "true" } else { "false" },
                                onclick: {
                                    let id = id(p);
                                    move |_| chosen.set(Some(id.clone()))
                                },
                                span { class: "rank-name", "{p.name}" }
                                span { class: "num", {fmt::money(cost(p))} }
                                span { class: "track",
                                    for a in [1, 0, 2] {
                                        if p.periods[period].by[a].usd > 0.0 {
                                            b { key: "{a}", class: "a{a}", style: "width:{100.0 * p.periods[period].by[a].usd / most:.2}%" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if list.len() > 12 {
                    button { class: "link more-button", onclick: move |_| all.toggle(),
                        if all() { "접기" } else { "{list.len() - 12}개 더 보기" }
                    }
                }
                if spent < total * 0.99 {
                    p { class: "faint foot",
                        "이 기간의 {fmt::money(total - spent)}는 로그가 먼저 지워져 어느 프로젝트였는지 알 수 없어요."
                    }
                }
            }
            if let Some(p) = picked {
                section { class: "detail",
                    h2 { "{p.name}" }
                    p { class: "faint", if p.place.is_empty() { "폴더 하나로 정해지지 않은 작업" } else { "{p.place}" } }
                    p { class: "headline", {fmt::money(cost(p))} }
                    p { class: "faint",
                        "세션 {fmt::count(p.periods[period].sessions)}개, 요청 {fmt::count(p.periods[period].requests)}건, 마지막 사용 "
                        Ago { at: p.last, after: "" }
                    }
                    h3 { "최근 30일" }
                    Trend { values: p.trend.clone(), titles, label: format!("30일 합계 {}", fmt::money(p.trend.iter().sum())) }
                    if !p.models.is_empty() {
                        h3 { "많이 쓴 모델" }
                        ul { class: "plain",
                            for (name, x) in p.models.iter() {
                                li { key: "{name}", span { "{name}" } span { class: "num", {fmt::money(*x)} } }
                            }
                        }
                    }
                    if !recent.is_empty() {
                        h3 { "지난 24시간 세션" }
                        ul { class: "plain",
                            for (i, s) in recent.iter().enumerate() {
                                li { key: "{i}", span { class: "clip", {name_of(s)} } span { class: "num", {fmt::money(s.usd)} } }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- models

fn rate(x: Option<f64>) -> String {
    x.map_or("없음".into(), |x| format!("${x}"))
}

#[component]
pub fn Models() -> Element {
    let app = app();
    let board = app.board.read();
    let period = (app.period)();
    let window = board.windows.get(period).cloned().unwrap_or_default();
    let most = window.models.first().map_or(1.0, |m| m.sum.usd).max(1e-9);
    let facts = &board.facts;
    rsx! {
        section { class: "board-head",
            div {
                h1 { "모델" }
                p { class: "lead",
                    if let Some(first) = window.models.first() {
                        "{first.name} 비중이 가장 커요. 비용의 {fmt::percent(first.sum.usd, window.sum.usd)}예요."
                    } else {
                        "이 기간에는 기록이 없어요."
                    }
                }
            }
            Periods {}
        }
        Part { title: "모델별 비용", note: "100만 토큰당 비용은 캐시까지 섞은 실제 평균이에요. 캐시를 많이 쓸수록 낮아집니다.",
            div { class: "scroll",
                table { class: "models",
                    thead { tr {
                        th { "모델" }
                        th { class: "wide", "비용" }
                        th { "토큰" }
                        th { "캐시 비중" }
                        th { "100만 토큰당" }
                        th { "요청" }
                    } }
                    tbody {
                        for m in window.models.iter() {
                            tr { key: "{m.name}",
                                td { i { class: "dot a{m.agent}" } "{m.name}" }
                                td { class: "wide",
                                    div {
                                        span { class: "track", b { class: "a{m.agent}", style: "width:{100.0 * m.sum.usd / most:.2}%" } }
                                        span { {fmt::cost(&m.sum)} }
                                    }
                                }
                                td { {fmt::tokens(m.sum.tokens)} }
                                td { {fmt::percent(m.sum.kinds[1] as f64, m.sum.tokens as f64)} }
                                td { {if m.sum.priced > 0 { fmt::money(m.sum.usd * 1e6 / m.sum.priced as f64) } else { "없음".into() }} }
                                td { {fmt::count(m.sum.requests)} }
                            }
                        }
                    }
                }
            }
        }
        Part { title: "적용한 단가", note: "100만 토큰, 짧은 입력 기준",
            div { class: "scroll",
                table {
                    thead { tr { th { "모델" } th { "입력" } th { "캐시 읽기" } th { "캐시 쓰기" } th { "출력" } } }
                    tbody {
                        for m in window.models.iter() {
                            tr { key: "{m.name}",
                                td { "{m.name}" }
                                if let Some(r) = m.rates {
                                    for (i, x) in r.into_iter().enumerate() { td { key: "{i}", {rate(x)} } }
                                } else {
                                    td { colspan: "4", "공개된 단가가 없어요" }
                                }
                            }
                        }
                    }
                }
            }
        }
        Part { title: "숫자를 만드는 법", class: "prose",
            p { "금액은 청구액이 아니라, 로그에 남은 토큰에 공개 API 단가를 곱한 값이에요. 구독료와 세금, 도구 사용료는 들어 있지 않아요." }
            p { "이 컴퓨터의 Codex, Claude, Grok 로그만 읽습니다. 대화 내용은 저장하지 않아요. 세션 제목과 작업 폴더는 로그가 지워져도 결산할 수 있게 기록 파일에 남깁니다." }
            p {
                "로그 파일 {fmt::count(facts.files as i64)}개에서 겹친 기록 {fmt::count(facts.duplicates)}건을 뺐고, "
                "읽을 수 없는 기록 {fmt::count(facts.excluded)}건은 제외했어요."
            }
            p { "{fmt::date(&facts.frozen_before)} 이전 기록은 고정해 두어서 로그가 지워져도 합계가 줄지 않아요." }
            if facts.cloud.on {
                p {
                    if facts.cloud.at == 0 {
                        "이 기록의 사본을 {folder_name(&facts.cloud)}에 올릴 준비를 하고 있어요."
                    } else {
                        "이 기록의 사본은 {folder_name(&facts.cloud)}에도 있어요. 마지막 사본은 "
                        Ago { at: facts.cloud.at, after: " 것이에요." }
                    }
                }
            }
            p { "단가는 {fmt::date(&facts.prices_checked)}에 확인했어요. "
                for (name, url) in facts.sources.iter() {
                    a { key: "{name}", class: "link", href: "{url}", target: "_blank", rel: "noreferrer", "{name}" }
                    " "
                }
            }
        }
    }
}

pub fn open(board: &str) {
    shell::go(board);
    shell::scroll_top();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(day: &str, weekday: usize, usd: f64) -> Day {
        let mut by = Parts::default();
        by[1].usd = usd;
        Day {
            day: day.into(),
            weekday,
            by,
            requests: 1,
        }
    }

    #[test]
    fn everything_is_grouped_by_week() {
        let board = Board {
            days: vec![
                day("2026-11-28", 5, 1.0),
                day("2026-11-29", 6, 2.0),
                day("2026-11-30", 0, 4.0),
                day("2026-12-01", 1, 8.0),
                day("2026-12-07", 0, 16.0),
            ],
            ..Board::default()
        };
        let bars = flow_bars(&board, 3);
        let costs: Vec<f64> = bars.iter().map(|b| usd(&b.parts)).collect();
        assert_eq!(costs, [3.0, 12.0, 16.0]);
        let ticks: Vec<Option<&str>> = bars.iter().map(|b| b.tick.as_deref()).collect();
        assert_eq!(ticks, [None, None, Some("12월")]);
        assert_eq!(flow_bars(&board, 1).len(), 5);
    }

    #[test]
    fn the_calendar_starts_on_its_weekday() {
        let (cells, tops) = calendar(&[day("2026-11-28", 5, 1.0), day("2026-11-29", 6, 2.0)]);
        assert_eq!(cells.len(), 7);
        assert!(cells[4].value.is_none() && cells[5].value == Some(1.0));
        assert_eq!(tops, [(0, "11월".to_string())]);
    }

    #[test]
    fn changes_read_naturally() {
        assert_eq!(
            change(150.0, Some(100.0), "7일"),
            "그 전 7일보다 50% 늘었어요"
        );
        assert_eq!(change(300.0, Some(100.0), "7일"), "그 전 7일의 3.0배예요");
        assert_eq!(
            change(80.0, Some(100.0), "30일"),
            "그 전 30일보다 20% 줄었어요"
        );
        assert_eq!(change(80.0, None, "30일"), "");
    }
}
