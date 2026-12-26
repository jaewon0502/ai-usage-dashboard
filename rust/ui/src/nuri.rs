//! Nuri, orch's armillary sphere. The rings are flat metal bands turning in space:
//! each one passes behind the face, then in front of it. Moods and ring colours come
//! from `orch-tui`.

use crate::shell::{hidden, reduced_motion};
use dioxus::prelude::*;
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Working,
    /// Something needs the person.
    Turn,
    Rest,
    /// Looking back on a year.
    Happy,
}

type V3 = [f64; 3];

fn turn_x([x, y, z]: V3, a: f64) -> V3 {
    let (s, c) = a.sin_cos();
    [x, y * c - z * s, y * s + z * c]
}

fn turn_z([x, y, z]: V3, a: f64) -> V3 {
    let (s, c) = a.sin_cos();
    [x * c - y * s, x * s + y * c, z]
}

#[derive(Clone, PartialEq, Debug)]
pub struct Band {
    pub back: String,
    pub front: String,
    /// The lit upper edge of the front half.
    pub edge: String,
    /// Engraved degree marks on the front half.
    pub marks: String,
}

/// A band of the given radius and width, tipped away from the viewer by `tip` and
/// leaned by `lean`. Seen without perspective, its two rims are one ellipse shifted
/// both ways along the ring's axis.
pub fn band(r: f64, width: f64, tip: f64, lean: f64) -> Band {
    const STEPS: usize = 48;
    let place = |angle: f64, side: f64| {
        let (s, c) = angle.sin_cos();
        let [x, y, _] = turn_z(turn_x([r * c, r * s, side * width / 2.0], tip), lean);
        (x, y)
    };
    let line = |from: f64, to: f64, side: f64, first: char| {
        let mut d = String::with_capacity(STEPS * 12);
        for i in 0..=STEPS {
            let (x, y) = place(from + (to - from) * i as f64 / STEPS as f64, side);
            d.push_str(&format!(
                "{}{x:.1} {y:.1}",
                if i == 0 { first } else { 'L' }
            ));
        }
        d
    };
    let half = |from: f64| {
        format!(
            "{}{}Z",
            line(from, from + PI, 1.0, 'M'),
            line(from + PI, from, -1.0, 'L')
        )
    };
    let marks = (1..12)
        .map(|i| {
            let angle = PI * f64::from(i) / 12.0;
            let (a, b) = (place(angle, 1.0), place(angle, 0.25));
            format!("M{:.1} {:.1}L{:.1} {:.1}", a.0, a.1, b.0, b.1)
        })
        .collect();
    // With 0 < tip < 180 degrees the half from 0 to 180 is the nearer one.
    Band {
        back: half(PI),
        front: half(0.0),
        edge: line(0.0, PI, 1.0, 'M'),
        marks,
    }
}

const HOOP: f64 = 93.0;
const WIDTH: f64 = 13.0;

/// Tip and lean of the three moving rings. They swing within bounds, so no two ever
/// lie on each other and none covers the eyes.
pub fn pose(phase: f64) -> [(f64, f64); 3] {
    let (s, c) = phase.sin_cos();
    [
        (1.10 + 0.10 * c, 0.82 + 0.30 * s),
        (1.10 - 0.10 * s, -0.96 + 0.30 * c),
        (1.14 + 0.10 * c, 0.16 * s),
    ]
}

/// One full swing in seconds.
fn pace(mood: Mood, pull: f64) -> f64 {
    match mood {
        Mood::Turn | Mood::Happy => 14.0,
        _ => 11.0 - 6.0 * pull.clamp(0.0, 1.0),
    }
}

const FRAME_MS: u32 = 40;
/// How far the eyes can move, in drawing units.
pub const LOOK: (f64, f64) = (4.0, 3.5);

/// `pull` from 0 to 1 is how busy the last minutes were; it sets the speed.
/// `look` is where the pointer is, each way from -1 to 1.
#[component]
pub fn Nuri(mood: Mood, pull: f64, look: Signal<(f64, f64)>) -> Element {
    let mut phase = use_signal(|| 0.6f64);
    let mut blink = use_signal(|| false);
    let mut now = use_signal(|| (mood, pull));
    if *now.peek() != (mood, pull) {
        now.set((mood, pull));
    }
    use_future(move || async move {
        let mut frame = 0u32;
        loop {
            gloo_timers::future::TimeoutFuture::new(FRAME_MS).await;
            let (mood, pull) = *now.peek();
            if hidden() || mood == Mood::Rest || reduced_motion() {
                continue;
            }
            frame = frame.wrapping_add(1);
            let step = TAU * f64::from(FRAME_MS) / 1000.0 / pace(mood, pull);
            phase.with_mut(|p| *p = (*p + step) % TAU);
            // Closed for three frames about every five seconds.
            let closed = frame % 127 < 3;
            if *blink.peek() != closed {
                blink.set(closed);
            }
        }
    });
    let bands = pose(phase()).map(|(tip, lean)| band(HOOP, WIDTH, tip, lean));
    let horizon = band(112.0, 9.0, 1.36, 0.0);
    let class = match mood {
        Mood::Working => "nuri working",
        Mood::Turn => "nuri turn",
        Mood::Rest => "nuri rest",
        Mood::Happy => "nuri happy",
    };
    let shut = blink() || mood == Mood::Rest;
    let (x, y) = look();
    let (x, y) = (x * LOOK.0, y * LOOK.1);
    rsx! {
        g { class,
            Stand {}
            // The meridian stands still and carries a mark every five degrees.
            circle { class: "steel wide", r: "113" }
            circle { class: "steel-light", r: "116.2" }
            circle { class: "steel-light low", r: "109.8" }
            circle { class: "degrees", r: "113", path_length: "360", stroke_dasharray: "0.7 4.3" }
            path { class: "steel-band back", d: "{horizon.back}" }
            for (i, b) in bands.iter().enumerate() {
                path { key: "{i}", class: "band back b{i}", d: "{b.back}" }
            }
            circle { class: "halo", r: "92" }
            g { id: "orb",
                circle { class: "orb", r: "50" }
                circle { class: "bounce", r: "50" }
                ellipse { class: "gleam", cx: "-18", cy: "-27", rx: "14", ry: "7.5", transform: "rotate(-34 -18 -27)" }
                g { transform: "translate({x:.1} {y:.1})",
                    if mood == Mood::Happy {
                        path { class: "lid", d: "M-23 1q6 -10 12 0M11 1q6 -10 12 0" }
                        path { class: "lid smile", d: "M-6 13q6 6 12 0" }
                    } else if shut {
                        path { class: "lid", d: "M-23 -1q6 5 12 0M11 -1q6 5 12 0" }
                    } else {
                        rect { class: "eye", x: "-21", y: "-13", width: "9", height: "21", rx: "4.5" }
                        rect { class: "eye", x: "12", y: "-13", width: "9", height: "21", rx: "4.5" }
                        circle { class: "glint", cx: "-15", cy: "-8.5", r: "1.7" }
                        circle { class: "glint", cx: "18", cy: "-8.5", r: "1.7" }
                    }
                    ellipse { class: "cheek", cx: "-28", cy: "15", rx: "6.5", ry: "4" }
                    ellipse { class: "cheek", cx: "28", cy: "15", rx: "6.5", ry: "4" }
                }
            }
            for (i, b) in bands.iter().enumerate() {
                g { key: "{i}",
                    path { class: "shade", d: "{b.front}", transform: "translate(1.5 4)" }
                    path { class: "band b{i}", d: "{b.front}" }
                    path { class: "marks", d: "{b.marks}" }
                    path { class: "edge", d: "{b.edge}" }
                }
            }
            path { class: "steel-band", d: "{horizon.front}" }
            path { class: "edge", d: "{horizon.edge}" }
            circle { class: "brass", cy: "-113", r: "6.5" }
            circle { class: "brass", cy: "113", r: "6.5" }
            circle { class: "brass", cx: "-113", r: "5.5" }
            circle { class: "brass", cx: "113", r: "5.5" }
        }
    }
}

#[component]
fn Stand() -> Element {
    rsx! {
        path { class: "brass", d: "M-4 116h8l2 7q-3 3 -1 7l3 6h-16l3 -6q2 -4 -1 -7z" }
        path { class: "brass", d: "M-9 135h18q3 4 18 6q9 1 9 5h-72q0 -4 9 -5q15 -2 18 -6z" }
        path { class: "edge", d: "M-34 143.5h68" }
    }
}

/// The small still mark in the header.
#[component]
pub fn Mark(mood: Mood) -> Element {
    let bands = pose(0.6).map(|(tip, lean)| band(98.0, 24.0, tip, lean));
    let class = if mood == Mood::Turn {
        "mark turn"
    } else {
        "mark"
    };
    rsx! {
        svg { class, view_box: "-120 -120 240 240", "aria-hidden": "true",
            for (i, b) in bands.iter().enumerate() {
                path { key: "{i}", class: "band back b{i}", d: "{b.back}" }
            }
            circle { class: "orb", r: "58" }
            rect { class: "eye", x: "-26", y: "-16", width: "13", height: "28", rx: "6" }
            rect { class: "eye", x: "13", y: "-16", width: "13", height: "28", rx: "6" }
            for (i, b) in bands.iter().enumerate() {
                path { key: "{i}", class: "band b{i}", d: "{b.front}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(d: &str) -> Vec<(f64, f64)> {
        d.trim_end_matches('Z')
            .split(['M', 'L'])
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (x, y) = p.split_once(' ').unwrap();
                (x.parse().unwrap(), y.parse().unwrap())
            })
            .collect()
    }

    /// In every pose the front bands stay clear of the open eyes, wherever they look.
    #[test]
    fn bands_never_cross_the_eyes() {
        for step in 0..120 {
            for (tip, lean) in pose(TAU * f64::from(step) / 120.0) {
                let b = band(HOOP, WIDTH, tip, lean);
                assert_eq!(points(&b.back).len(), 98);
                for (x, y) in points(&b.front) {
                    let wide = (12.0 - LOOK.0..=21.0 + LOOK.0).contains(&x.abs());
                    let high = (-13.0 - LOOK.1..=8.0 + LOOK.1).contains(&y);
                    assert!(!(wide && high), "step {step}: {x} {y}");
                }
            }
        }
    }
}
