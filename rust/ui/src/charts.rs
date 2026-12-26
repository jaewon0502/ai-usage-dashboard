//! Charts drawn with plain elements: columns, the pace line, heat maps.

use crate::fmt;
use dioxus::prelude::*;
use nuri_api::{tokens, usd, Part, Parts, AGENTS};
use std::f64::consts::TAU;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Cost,
    Tokens,
}

impl Metric {
    fn of(self, part: &Part) -> f64 {
        match self {
            Self::Cost => part.usd,
            Self::Tokens => part.tokens as f64,
        }
    }

    fn total(self, parts: &Parts) -> f64 {
        parts.iter().map(|p| self.of(p)).sum()
    }

    fn say(self, x: f64) -> String {
        match self {
            Self::Cost => fmt::money(x),
            Self::Tokens => fmt::tokens(x.round() as i64),
        }
    }

    fn tick(self, x: f64) -> String {
        match self {
            Self::Tokens => fmt::tokens(x.round() as i64),
            Self::Cost if x == 0.0 => "$0".into(),
            Self::Cost if x.fract() == 0.0 => format!("${}", fmt::count(x as i64)),
            Self::Cost => format!("${}", (x * 1000.0).round() / 1000.0),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Bar {
    /// Full name for the tooltip.
    pub title: String,
    /// Label under the axis; most bars have none.
    pub tick: Option<String>,
    pub parts: Parts,
}

/// Stacked columns, one colour per agent, with a tooltip for every column.
#[component]
pub fn Columns(bars: Vec<Bar>, metric: Metric, label: String) -> Element {
    let mut over = use_signal(|| None::<usize>);
    let top = fmt::axis(
        bars.iter()
            .map(|b| metric.total(&b.parts))
            .fold(0.0, f64::max),
    );
    let n = bars.len().max(1) as f64;
    let shown = over().and_then(|i| Some((i, bars.get(i)?.clone())));
    // Every other label goes away on a narrow screen when there are many.
    let ticks: Vec<usize> = (0..bars.len())
        .filter(|i| bars[*i].tick.is_some())
        .collect();
    let spare = |i: usize| ticks.len() > 7 && ticks.binary_search(&i).is_ok_and(|at| at % 2 == 0);
    rsx! {
        div { class: "columns", role: "img", "aria-label": "{label}",
            div { class: "grid",
                for step in [4, 3, 2, 1, 0] {
                    span { key: "{step}", style: "bottom:{step * 25}%",
                        i { {metric.tick(top * f64::from(step) / 4.0)} }
                    }
                }
            }
            div { class: "bars", onmouseleave: move |_| over.set(None),
                for (i, bar) in bars.iter().enumerate() {
                    div {
                        key: "{i}",
                        class: if over() == Some(i) { "bar on" } else { "bar" },
                        onmouseenter: move |_| over.set(Some(i)),
                        div { class: "stack",
                            for a in [2, 0, 1] {
                                if metric.of(&bar.parts[a]) > 0.0 {
                                    b {
                                        key: "{a}",
                                        class: "a{a}",
                                        style: "height:{100.0 * metric.of(&bar.parts[a]) / top:.3}%",
                                    }
                                }
                            }
                        }
                        if let Some(tick) = &bar.tick {
                            em { class: if spare(i) { "spare" } else { "" }, "{tick}" }
                        }
                    }
                }
            }
            if let Some((i, bar)) = shown {
                Tip { x: (i as f64 + 0.5) / n, title: bar.title, parts: bar.parts, metric }
            }
        }
    }
}

#[component]
fn Tip(x: f64, title: String, parts: Parts, metric: Metric) -> Element {
    let other = match metric {
        Metric::Cost => format!("토큰 {}", fmt::tokens(tokens(&parts))),
        Metric::Tokens => fmt::money(usd(&parts)),
    };
    // Slides from left-aligned to right-aligned, so it never leaves the chart.
    rsx! {
        div { class: "tip", style: "left:{x * 100.0:.2}%;transform:translateX(-{x * 100.0:.2}%)",
            p { class: "tip-title", "{title}" }
            p { class: "tip-value", {metric.say(metric.total(&parts))} }
            for a in [1, 0, 2] {
                if metric.of(&parts[a]) > 0.0 {
                    p { key: "{a}", class: "tip-row",
                        span { i { class: "dot a{a}" } {AGENTS[a]} }
                        span { {metric.say(metric.of(&parts[a]))} }
                    }
                }
            }
            p { class: "tip-row faint", "{other}" }
        }
    }
}

#[component]
pub fn Legend() -> Element {
    rsx! {
        div { class: "legend",
            for a in [1, 0, 2] {
                span { key: "{a}", i { class: "dot a{a}" } {AGENTS[a]} }
            }
        }
    }
}

/// A slice of a ring between two radii; angles in turns, clockwise from the top.
pub fn sector(inner: f64, outer: f64, from: f64, to: f64) -> String {
    let point = |r: f64, turn: f64| {
        let (s, c) = (TAU * turn).sin_cos();
        format!("{:.2} {:.2}", r * s, -r * c)
    };
    format!(
        "M{}A{outer:.2} {outer:.2} 0 0 1 {}L{}A{inner:.2} {inner:.2} 0 0 0 {}Z",
        point(outer, from),
        point(outer, to),
        point(inner, to),
        point(inner, from)
    )
}

/// Today's running cost against the usual one: is today ahead or behind?
#[component]
pub fn Pace(hours: Vec<Parts>, usual: Vec<f64>, minute: i64) -> Element {
    let mut over = use_signal(|| None::<usize>);
    let now = minute as f64 / 60.0;
    let mut sum = 0.0;
    // Running cost at each whole hour so far, then now.
    let mut today = vec![(0.0, 0.0)];
    for (h, parts) in hours.iter().enumerate() {
        if h as f64 > now {
            break;
        }
        sum += usd(parts);
        today.push(((h as f64 + 1.0).min(now), sum));
    }
    let top = fmt::axis(sum.max(usual.last().copied().unwrap_or(0.0)));
    let line = |points: &mut dyn Iterator<Item = (f64, f64)>| {
        let mut d = String::new();
        for (x, y) in points {
            let first = if d.is_empty() { 'M' } else { 'L' };
            d.push_str(&format!("{first}{x:.3} {:.2}", 100.0 - 100.0 * y / top));
        }
        d
    };
    let mine = line(&mut today.iter().copied());
    let theirs = line(&mut usual.iter().enumerate().map(|(h, x)| (h as f64, *x)));
    let end = usual.last().copied();
    let height = |y: f64| 100.0 * y / top;
    let shown = over().map(|h| {
        let at = h as f64 + 1.0;
        let mine = (h as f64 <= now).then(|| {
            today
                .iter()
                .rfind(|(x, _)| *x <= at)
                .map_or(0.0, |(_, y)| *y)
        });
        (h, mine, usual.get(h + 1).copied())
    });
    rsx! {
        div { class: "columns pace", role: "img", "aria-label": "오늘 누적 비용과 평소 누적 비용",
            div { class: "grid",
                for step in [4, 2, 0] {
                    span { key: "{step}", style: "bottom:{step * 25}%",
                        i { {Metric::Cost.tick(top * f64::from(step) / 4.0)} }
                    }
                }
            }
            div { class: "plot",
                svg { view_box: "0 0 24 100", preserve_aspect_ratio: "none", "aria-hidden": "true",
                    path { class: "wash", d: "{mine}V100H0Z" }
                    path { class: "usual", d: "{theirs}" }
                    path { class: "mine", d: "{mine}" }
                }
                i { class: "end", style: "left:{now / 24.0 * 100.0:.2}%;bottom:{height(sum):.2}%" }
                b { class: "end-name", style: "left:{(now / 24.0 * 100.0).min(80.0):.2}%;bottom:{height(sum):.2}%", "오늘" }
                if let Some(end) = end {
                    b { class: "end-name usual-name", style: "bottom:{height(end):.2}%", "평소 {fmt::money(end)}" }
                }
                div { class: "bars", onmouseleave: move |_| over.set(None),
                    for h in 0..24usize {
                        div {
                            key: "{h}",
                            class: if over() == Some(h) { "bar on" } else { "bar" },
                            onmouseenter: move |_| over.set(Some(h)),
                            if h % 6 == 0 { em { class: "left", "{h}시" } }
                        }
                    }
                }
                if let Some((h, mine, usual)) = shown {
                    div { class: "tip", style: "left:{(h as f64 + 0.5) / 0.24:.2}%;transform:translateX(-{(h as f64 + 0.5) / 0.24:.2}%)",
                        p { class: "tip-title", "{h + 1}시까지" }
                        if let Some(x) = mine {
                            p { class: "tip-value", {fmt::money(x)} }
                        }
                        if let Some(x) = usual {
                            p { class: "tip-row", span { "평소" } span { {fmt::money(x)} } }
                        }
                    }
                }
            }
        }
    }
}

/// Step of the one-hue ramp: 0 is nothing, 5 is the most.
fn level(x: f64, most: f64) -> u8 {
    if x <= 0.0 || most <= 0.0 {
        return 0;
    }
    // Square root: one huge day must not flatten all the others.
    ((x / most).sqrt() * 5.0).ceil().clamp(1.0, 5.0) as u8
}

#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub title: String,
    /// `None` leaves the place empty.
    pub value: Option<f64>,
}

/// Cells in columns of seven: a calendar when each column is a week.
#[component]
pub fn Heat(
    cells: Vec<Cell>,
    /// Labels above the columns, by column number.
    tops: Vec<(usize, String)>,
    sides: Vec<String>,
    rows: usize,
    class: String,
    hint: String,
) -> Element {
    let mut over = use_signal(|| None::<usize>);
    let most = cells.iter().filter_map(|c| c.value).fold(0.0, f64::max);
    let columns = cells.len().div_ceil(rows.max(1));
    let caption = over()
        .and_then(|i| cells.get(i))
        .map(|c| format!("{}, {}", c.title, fmt::money(c.value.unwrap_or(0.0))))
        .unwrap_or(hint);
    rsx! {
        div { class: "heat {class}", style: "--cols:{columns};--rows:{rows}",
            div { class: "tops",
                for (column, text) in tops {
                    span { key: "{column}", style: "grid-column:{column + 1}", "{text}" }
                }
            }
            div { class: "sides",
                for (i, text) in sides.iter().enumerate() {
                    span { key: "{i}", "{text}" }
                }
            }
            div { class: "cells", role: "img", "aria-label": "{caption}", onmouseleave: move |_| over.set(None),
                for (i, cell) in cells.iter().enumerate() {
                    match cell.value {
                        Some(x) => rsx! {
                            i { key: "{i}", class: "l{level(x, most)}", onmouseenter: move |_| over.set(Some(i)) }
                        },
                        None => rsx! {
                            i { key: "{i}", class: "none" }
                        },
                    }
                }
            }
        }
        div { class: "heat-foot",
            p { "{caption}" }
            div { class: "ramp", "적음"
                for l in 0..=5 {
                    i { key: "{l}", class: "l{l}" }
                }
                "많음"
            }
        }
    }
}

/// A single-colour trend without an axis; the title carries the numbers.
#[component]
pub fn Trend(values: Vec<f64>, titles: Vec<String>, label: String) -> Element {
    let mut over = use_signal(|| None::<usize>);
    let most = values.iter().copied().fold(0.0, f64::max).max(1e-9);
    let caption = over()
        .and_then(|i| {
            Some(format!(
                "{} {}",
                titles.get(i)?,
                fmt::money(*values.get(i)?)
            ))
        })
        .unwrap_or(label);
    rsx! {
        div { class: "trend", onmouseleave: move |_| over.set(None),
            for (i, x) in values.iter().enumerate() {
                span {
                    key: "{i}",
                    class: if over() == Some(i) { "on" } else { "" },
                    onmouseenter: move |_| over.set(Some(i)),
                    b { style: "height:{(100.0 * x / most):.2}%" }
                }
            }
        }
        p { class: "caption", "{caption}" }
    }
}

/// The last 24 hours of one session, a mark per quarter hour.
#[component]
pub fn Strip(values: Vec<f64>, agent: usize) -> Element {
    let most = values.iter().copied().fold(0.0, f64::max).max(1e-9);
    let mut d = String::new();
    for (i, x) in values.iter().enumerate().filter(|(_, x)| **x > 0.0) {
        let h = 4.0 + 20.0 * (x / most).sqrt();
        d.push_str(&format!("M{} 28v-{h:.1}", i * 4 + 2));
    }
    rsx! {
        svg { class: "strip", view_box: "0 0 384 30", preserve_aspect_ratio: "none", "aria-hidden": "true",
            path { class: "floor", d: "M0 28.5h384" }
            path { class: "marks s{agent}", d }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_cover_the_ramp() {
        assert_eq!(level(0.0, 10.0), 0);
        assert_eq!(level(0.01, 10.0), 1);
        assert_eq!(level(10.0, 10.0), 5);
        assert_eq!(level(1.0, 0.0), 0);
    }

    #[test]
    fn sectors_start_at_midnight_and_run_clockwise() {
        let d = sector(1.0, 2.0, 0.0, 0.25);
        assert!(d.starts_with("M0.00 -2.00A2.00 2.00 0 0 1 2.00 -0.00"));
    }
}
