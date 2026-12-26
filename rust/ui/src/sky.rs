//! The hero: a star chart in the manner of Cheonsang Yeolcha Bunyajido, the stone
//! star map of 1395. Nuri stands in the middle, the inner ring is today's 24 hours,
//! sessions circle Nuri as moons, and every star outside is one day of the last year.

use crate::charts::sector;
use crate::nuri::{Mood, Nuri};
use crate::{fmt, shell};
use dioxus::prelude::*;
use nuri_api::{tokens, usd, Day, Parts, AGENTS};
use std::f64::consts::TAU;

/// Half the side of the drawing.
const HALF: f64 = 386.0;
const RIM: f64 = 146.0;
const REACH: f64 = 40.0;
/// The seven weekday circles.
const INNER: f64 = 236.0;
const GAP: f64 = 19.0;
const YEAR: usize = 364;

fn at(r: f64, turn: f64) -> (f64, f64) {
    let (s, c) = (TAU * turn).sin_cos();
    (r * s, -r * c)
}

#[derive(Clone, PartialEq, Debug)]
pub struct Star {
    pub x: f64,
    pub y: f64,
    /// 0 for a day without use.
    pub size: f64,
    /// The agent that cost most that day.
    pub agent: usize,
    pub title: String,
    pub cost: f64,
}

/// A fixed scatter from the date alone, so a star never moves relative to its week.
fn scatter(day: &str, salt: u32) -> f64 {
    let hash = day.bytes().fold(2_166_136_261 ^ salt, |h: u32, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    });
    f64::from((hash >> 8) & 0xffff) / 65_535.0 * 2.0 - 1.0
}

/// Today is at the top and the year runs backwards from it, counterclockwise.
/// Returns the stars, the lines joining days worked in a row, and the month lines.
pub fn chart(days: &[Day]) -> (Vec<Star>, String, Vec<(f64, String)>) {
    let days = &days[days.len().saturating_sub(YEAR)..];
    let most = days.iter().map(|d| usd(&d.by)).fold(0.0, f64::max);
    let mut stars: Vec<Star> = Vec::with_capacity(days.len());
    let mut lines = String::new();
    let mut months = Vec::new();
    for (i, d) in days.iter().enumerate() {
        let age = (days.len() - 1 - i) as f64;
        let turn = -(age + 0.5) / (YEAR as f64 + 4.0);
        let r = INNER + GAP * d.weekday as f64 + 5.0 * scatter(&d.day, 1);
        let (x, y) = at(r, turn + 0.004 * scatter(&d.day, 2));
        let cost = usd(&d.by);
        let size = if cost > 0.0 {
            1.3 + 4.4 * (cost / most).sqrt()
        } else {
            0.0
        };
        let agent = (0..3)
            .max_by(|a, b| d.by[*a].usd.total_cmp(&d.by[*b].usd))
            .unwrap_or(0);
        // A chain ends with its week, so no line crosses the whole band.
        if let Some(last) = stars
            .last()
            .filter(|s| size > 0.0 && s.size > 0.0 && d.weekday > 0)
        {
            lines.push_str(&format!("M{:.1} {:.1}L{x:.1} {y:.1}", last.x, last.y));
        }
        if d.day.ends_with("-01") {
            let name = fmt::date(&d.day);
            months.push((turn, name.split(' ').next().unwrap_or_default().to_string()));
        }
        stars.push(Star {
            x,
            y,
            size,
            agent,
            title: fmt::date(&d.day),
            cost,
        });
    }
    (stars, lines, months)
}

/// Above the outer circle; names in the lower half are turned to stay upright.
fn month_place(turn: f64) -> String {
    let y = INNER + GAP * 6.0 + 15.0;
    if turn.rem_euclid(1.0) > 0.25 && turn.rem_euclid(1.0) < 0.75 {
        format!("translate(0 -{:.1}) rotate(180)", y + 1.0)
    } else {
        format!("translate(0 -{y:.1})")
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Moon {
    pub title: String,
    pub agent: usize,
    pub waiting: bool,
    pub cost: f64,
}

#[derive(Clone, PartialEq, Debug)]
struct Over {
    x: f64,
    y: f64,
    title: String,
    text: String,
}

fn hour_text(h: usize, today: Option<&Parts>, yesterday: f64) -> (String, String) {
    let title = format!("{h}시부터 {}시까지", h + 1);
    let spent = today.filter(|p| tokens(p) > 0);
    let text = match (spent, yesterday > 0.0) {
        (Some(p), _) => {
            let who: Vec<String> = [1, 0, 2]
                .into_iter()
                .filter(|a| p[*a].tokens > 0)
                .map(|a| format!("{} {}", AGENTS[a], fmt::money(p[a].usd)))
                .collect();
            if yesterday > 0.0 {
                format!("{}. 어제는 {}", who.join(", "), fmt::money(yesterday))
            } else {
                who.join(", ")
            }
        }
        (None, true) => format!("어제 {}", fmt::money(yesterday)),
        (None, false) => "쓰지 않았어요".into(),
    };
    (title, text)
}

#[component]
pub fn Sky(
    hours: Vec<Parts>,
    yesterday: Vec<f64>,
    days: Vec<Day>,
    moons: Vec<Moon>,
    minute: i64,
    mood: Mood,
    pull: f64,
    look: Signal<(f64, f64)>,
) -> Element {
    let mut over = use_signal(|| None::<Over>);
    let most = hours
        .iter()
        .map(usd)
        .chain(yesterday.iter().copied())
        .fold(0.0, f64::max);
    let slot = |h: usize| (h as f64 / 24.0 + 0.0035, (h as f64 + 1.0) / 24.0 - 0.0035);
    let ghosts: Vec<String> = yesterday
        .iter()
        .enumerate()
        .filter(|(_, x)| **x > 0.0)
        .map(|(h, x)| {
            let (from, to) = slot(h);
            sector(RIM + 3.0, RIM + 3.0 + (REACH * x / most).max(1.5), from, to)
        })
        .collect();
    let mut slices = Vec::new();
    for (h, parts) in hours.iter().enumerate() {
        let mut r = RIM + 3.0;
        for a in [1, 0, 2] {
            if parts[a].usd > 0.0 {
                let top = r + (REACH * parts[a].usd / most).max(1.5);
                let (from, to) = slot(h);
                slices.push((format!("{h}-{a}"), a, sector(r, top, from, to)));
                r = top + 1.5;
            }
        }
    }
    let hits: Vec<(String, Over)> = (0..24)
        .map(|h| {
            let (title, text) = hour_text(
                h,
                hours.get(h),
                yesterday.get(h).copied().unwrap_or_default(),
            );
            let (x, y) = at(RIM + REACH, (h as f64 + 0.5) / 24.0);
            let d = sector(RIM, 200.0, h as f64 / 24.0, (h as f64 + 1.0) / 24.0);
            (d, Over { x, y, title, text })
        })
        .collect();
    let heaviest = moons.iter().map(|m| m.cost).fold(0.0, f64::max).max(1e-9);
    let (parked, moving): (Vec<Moon>, Vec<Moon>) = moons.into_iter().partition(|m| m.waiting);
    let place = |i: usize, n: usize, m: Moon| {
        let turn = if m.waiting {
            (i as f64 - (n as f64 - 1.0) / 2.0) * 0.045
        } else {
            (i as f64 + 0.5) / n as f64
        };
        let (x, y) = at(130.0, turn);
        let r = 4.5 + 4.0 * (m.cost / heaviest).sqrt();
        let text = if m.waiting {
            "답을 기다려요".to_string()
        } else {
            format!("일하는 중, {}", fmt::money(m.cost))
        };
        (x, y, r, m, text)
    };
    let hand = minute as f64 / 4.0;
    rsx! {
        figure { class: "sky", onmouseleave: move |_| over.set(None),
            Chart { days, over }
            svg {
                class: "live",
                view_box: "{-HALF} {-HALF} {2.0 * HALF} {2.0 * HALF}",
                role: "img",
                "aria-label": "가운데는 누리, 안쪽 고리는 오늘 시간대별 비용",
                Paints {}
                circle { class: "rim", r: "{RIM}" }
                for h in 0..24 {
                    path {
                        key: "t{h}",
                        class: if h % 6 == 0 { "hour-tick big" } else { "hour-tick" },
                        d: if h % 6 == 0 { "M0 -146v-9" } else { "M0 -146v-4" },
                        transform: "rotate({h * 15})",
                    }
                }
                for (i, d) in ghosts.into_iter().enumerate() {
                    path { key: "g{i}", class: "ghost", d }
                }
                for (key, a, d) in slices {
                    path { key: "{key}", class: "hour a{a}", d }
                }
                for (text, x, y) in [("0시", 0, -200), ("6시", 208, 5), ("12시", 0, 211), ("18시", -209, 5)] {
                    text { key: "{text}", class: "hour-name", x, y, "{text}" }
                }
                g { class: "hand", transform: "rotate({hand:.2})",
                    path { d: "M0 -141l4.5 -8h-9z" }
                    path { class: "hand-line", d: "M0 -148v-44" }
                }
                for (d, o) in hits {
                    path { key: "{o.title}", class: "hit", d, onmouseenter: move |_| over.set(Some(o.clone())) }
                }
                circle { class: "moon-path", r: "130" }
                Nuri { mood, pull, look }
                g { class: "moving",
                    for (i, m) in moving.iter().enumerate() {
                        {
                            let (x, y, r, m, text) = place(i, moving.len(), m.clone());
                            rsx! {
                                circle {
                                    key: "{i}",
                                    class: "moon a{m.agent}",
                                    cx: "{x:.1}",
                                    cy: "{y:.1}",
                                    r: "{r:.1}",
                                    onclick: move |_| shell::go("sessions"),
                                    onmouseenter: move |_| over.set(Some(Over { x: 0.0, y: -130.0, title: m.title.clone(), text: text.clone() })),
                                }
                            }
                        }
                    }
                }
                for (i, m) in parked.iter().enumerate() {
                    {
                        let (x, y, r, m, text) = place(i, parked.len(), m.clone());
                        rsx! {
                            circle {
                                key: "p{i}",
                                class: "moon waiting",
                                cx: "{x:.1}",
                                cy: "{y:.1}",
                                r: "{r.max(6.0):.1}",
                                onclick: move |_| shell::go("sessions"),
                                onmouseenter: move |_| over.set(Some(Over { x, y, title: m.title.clone(), text: text.clone() })),
                            }
                        }
                    }
                }
            }
            if let Some(o) = over() {
                div {
                    class: "tip over",
                    style: "left:{(o.x + HALF) / HALF * 50.0:.2}%;top:{(o.y + HALF) / HALF * 50.0:.2}%",
                    p { class: "tip-value", "{o.text}" }
                    p { class: "tip-title", "{o.title}" }
                }
            }
        }
    }
}

/// The stars. They stand still, so they are a picture of their own: Nuri's motion
/// above never repaints them.
#[component]
fn Chart(days: Vec<Day>, over: Signal<Option<Over>>) -> Element {
    let mut over = over;
    let (stars, lines, months) = chart(&days);
    let glow = |id: &'static str, color: &'static str| {
        rsx! {
            radialGradient { id,
                stop { offset: "0", stop_color: color, stop_opacity: "0.6" }
                stop { offset: "1", stop_color: color, stop_opacity: "0" }
            }
        }
    };
    rsx! {
        svg {
            class: "stars",
            view_box: "{-HALF} {-HALF} {2.0 * HALF} {2.0 * HALF}",
            role: "img",
            "aria-label": "바깥 별은 지난 1년의 날짜별 비용",
            defs {
                {glow("glow0", "var(--s0)")}
                {glow("glow1", "var(--s1)")}
                {glow("glow2", "var(--s2)")}
            }
            g { class: "chart",
                for i in 0..7 {
                    circle { key: "{i}", class: "orbit", r: "{INNER + GAP * i as f64}" }
                }
                for (turn, name) in months {
                    g { key: "{name}{turn:.3}", transform: "rotate({turn * 360.0:.2})",
                        path { class: "month-line", d: "M0 -{INNER - 12.0}V-{INNER + GAP * 6.0 + 10.0}" }
                        text { class: "month", transform: month_place(turn), "{name}" }
                    }
                }
                path { class: "links", d: "{lines}" }
                for s in stars {
                    if s.size > 0.0 {
                        g { key: "{s.title}{s.x:.0}",
                            if s.size > 4.2 {
                                circle { class: "glow g{s.agent}", cx: "{s.x:.1}", cy: "{s.y:.1}", r: "{s.size * 3.6:.1}" }
                            }
                            circle { class: "star s{s.agent}", cx: "{s.x:.1}", cy: "{s.y:.1}", r: "{s.size:.2}" }
                            circle {
                                class: "hit",
                                cx: "{s.x:.1}",
                                cy: "{s.y:.1}",
                                r: "8",
                                onmouseenter: move |_| over.set(Some(Over { x: s.x, y: s.y, title: s.title.clone(), text: fmt::money(s.cost) })),
                            }
                        }
                    } else {
                        circle { key: "{s.title}{s.x:.0}", class: "speck", cx: "{s.x:.1}", cy: "{s.y:.1}", r: "0.8" }
                    }
                }
            }
        }
    }
}

#[component]
pub fn Paints() -> Element {
    let metal = |id: &'static str, stops: [&'static str; 3]| {
        rsx! {
            linearGradient { id, gradient_units: "userSpaceOnUse", x1: "-90", y1: "-70", x2: "90", y2: "80",
                stop { offset: "0", stop_color: stops[0] }
                stop { offset: "0.5", stop_color: stops[1] }
                stop { offset: "1", stop_color: stops[2] }
            }
        }
    };
    let ball = |id: &'static str, stops: [&'static str; 4]| {
        rsx! {
            radialGradient { id, cx: "0.36", cy: "0.27", r: "0.86",
                stop { offset: "0", stop_color: stops[0] }
                stop { offset: "0.42", stop_color: stops[1] }
                stop { offset: "0.8", stop_color: stops[2] }
                stop { offset: "1", stop_color: stops[3] }
            }
        }
    };
    rsx! {
        defs {
            {ball("orb-white", ["#ffffff", "#f1f5fb", "#c3cfe4", "#8fa0c0"])}
            {ball("orb-gold", ["#fff4c4", "#ffdb68", "#eda93b", "#b56a23"])}
            {ball("orb-rest", ["#aab6ca", "#8794aa", "#5b677e", "#3f4a5f"])}
            {metal("b0", ["#ffc3a0", "#e08a62", "#8f4a2c"])}
            {metal("b1", ["#eadcff", "#b996f2", "#6646a3"])}
            {metal("b2", ["#a9caff", "#4c8df6", "#1f479c"])}
            {metal("b0-dark", ["#85664f", "#6c4430", "#3f2519"])}
            {metal("b1-dark", ["#6f6680", "#574873", "#30224c"])}
            {metal("b2-dark", ["#526279", "#274878", "#132749"])}
            {metal("steel-dark", ["#606670", "#3b4350", "#222832"])}
            {metal("steel", ["#e3ebf6", "#8495ad", "#4a5870"])}
            linearGradient { id: "brass", x1: "0", y1: "0", x2: "1", y2: "1",
                stop { offset: "0", stop_color: "#ffe9c4" }
                stop { offset: "0.5", stop_color: "#d59c66" }
                stop { offset: "1", stop_color: "#7f4d30" }
            }
            radialGradient { id: "bounce",  cx: "0.62", cy: "0.86", r: "0.5",
                stop { offset: "0", stop_color: "#7fa8ff", stop_opacity: "0.5" }
                stop { offset: "1", stop_color: "#7fa8ff", stop_opacity: "0" }
            }
            radialGradient { id: "aura-white",
                stop { offset: "0.5", stop_color: "#dfe9ff", stop_opacity: "0.2" }
                stop { offset: "1", stop_color: "#dfe9ff", stop_opacity: "0" }
            }
            radialGradient { id: "aura-gold",
                stop { offset: "0.5", stop_color: "#ffd75f", stop_opacity: "0.42" }
                stop { offset: "1", stop_color: "#ffd75f", stop_opacity: "0" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(day: &str, weekday: usize, claude: f64, codex: f64) -> Day {
        let mut by = Parts::default();
        by[0].usd = codex;
        by[1].usd = claude;
        Day {
            day: day.into(),
            weekday,
            by,
            requests: 1,
        }
    }

    #[test]
    fn stars_follow_the_days() {
        let days = [
            day("2026-11-29", 6, 1.0, 0.0),
            day("2026-11-30", 0, 1.0, 2.0),
            day("2026-12-01", 1, 9.0, 0.0),
            day("2026-12-02", 2, 0.0, 0.0),
        ];
        let (stars, lines, months) = chart(&days);
        assert_eq!(stars.len(), 4);
        // Only Monday and Tuesday are in one week and both worked.
        assert_eq!(lines.matches('M').count(), 1);
        assert_eq!((stars[1].agent, stars[2].agent), (0, 1));
        assert!(stars[2].size > stars[1].size && stars[3].size == 0.0);
        assert_eq!(months[0].1, "12월");
        // The last day stands at the top, on its weekday's circle.
        assert!(stars[3].x.abs() < 12.0 && stars[3].y < -INNER);
        let r = |s: &Star| s.x.hypot(s.y);
        assert!((r(&stars[0]) - INNER - 6.0 * GAP).abs() < 5.1);
    }

    #[test]
    fn hours_name_both_days() {
        let mut p = Parts::default();
        p[1].usd = 3.0;
        p[1].tokens = 1;
        assert_eq!(hour_text(9, Some(&p), 2.0).1, "Claude $3.00. 어제는 $2.00");
        assert_eq!(hour_text(9, None, 0.0).1, "쓰지 않았어요");
    }
}
