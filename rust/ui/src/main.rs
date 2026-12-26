//! Nuri: the browser side of the usage dashboard, all of it in Rust.

mod boards;
mod charts;
mod fmt;
mod nuri;
mod shell;
mod sky;
mod speech;
mod year;

use boards::{Ago, Flow, Models, Now, Projects, Sessions};
use charts::Metric;
use dioxus::prelude::*;
use nuri_api::{Activity, Board, Status, Year};

const POLL_MS: u32 = 4000;
const THEME: &str = "nuri.theme";

const BOARDS: [(&str, &str); 6] = [
    ("now", "지금"),
    ("sessions", "세션"),
    ("flow", "흐름"),
    ("projects", "프로젝트"),
    ("models", "모델"),
    ("years", "결산"),
];

#[derive(Clone, Copy)]
pub struct App {
    pub board: Signal<Board>,
    /// Asked for only while the review is open.
    pub years: Signal<Vec<Year>>,
    /// The browser clock, once a second.
    pub now: Signal<i64>,
    pub offline: Signal<bool>,
    pub period: Signal<usize>,
    pub metric: Signal<Metric>,
    /// Where the pointer is from Nuri; the eyes follow it.
    pub look: Signal<(f64, f64)>,
}

fn main() {
    dioxus::launch(Root);
}

fn from_hash() -> usize {
    let hash = shell::hash();
    BOARDS.iter().position(|(id, _)| *id == hash).unwrap_or(0)
}

#[component]
fn Root() -> Element {
    let app = use_context_provider(|| App {
        board: Signal::new(Board::default()),
        years: Signal::new(Vec::new()),
        now: Signal::new(shell::now_ms()),
        offline: Signal::new(false),
        period: Signal::new(1),
        metric: Signal::new(Metric::Cost),
        look: Signal::new((0.0, 0.0)),
    });
    let mut tab = use_signal(from_hash);
    let mut light = use_signal(|| shell::stored(THEME).as_deref() == Some("light"));
    use_effect(move || {
        let theme = if light() { "light" } else { "dark" };
        shell::set_theme(theme);
        shell::store(THEME, theme);
    });
    let mut look = app.look;
    use_hook(move || {
        shell::on_pointer("orb", move |at| {
            if *look.peek() != at {
                look.set(at);
            }
        });
        shell::on_hash_change(move || {
            tab.set(from_hash());
            shell::scroll_top();
        });
        shell::on_key(move |key| {
            let number = key.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            if let Some((id, _)) = number.and_then(|i| BOARDS.get(i)) {
                boards::open(id);
            }
        });
    });
    let App {
        mut board,
        mut now,
        mut offline,
        ..
    } = app;
    use_future(move || async move {
        loop {
            if !shell::hidden() {
                match shell::load().await {
                    Ok(fresh) => {
                        if *board.peek() != fresh {
                            board.set(fresh);
                        }
                        offline.set(false);
                    }
                    Err(_) => offline.set(true),
                }
            }
            // The first full read takes a while; ask again soon.
            let loading = board.peek().status == Status::Loading;
            let pause = if loading { 1000 } else { POLL_MS };
            gloo_timers::future::TimeoutFuture::new(pause).await;
        }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(1000).await;
            now.set(shell::now_ms());
        }
    });
    let mood = use_memo(move || speech::speech(&board.read(), offline()).mood);
    let waiting = use_memo(move || speech::count(&board.read(), Activity::Waiting));
    rsx! {
        header { class: "top",
            div { class: "wrap",
                a { class: "brand", href: "#now", nuri::Mark { mood: mood() } "누리" }
                nav { "aria-label": "대시보드",
                    for (i, (id, name)) in BOARDS.iter().enumerate() {
                        a {
                            key: "{id}",
                            href: "#{id}",
                            title: "단축키 {i + 1}",
                            "aria-current": if tab() == i { "page" } else { "false" },
                            "{name}"
                            if *id == "sessions" && waiting() > 0 {
                                b { class: "badge", "{waiting}" }
                            }
                        }
                    }
                }
                Freshness {}
                button {
                    class: "theme",
                    "aria-label": if light() { "어두운 화면으로" } else { "밝은 화면으로" },
                    title: if light() { "어두운 화면으로" } else { "밝은 화면으로" },
                    onclick: move |_| light.toggle(),
                    svg { view_box: "0 0 20 20", "aria-hidden": "true",
                        circle { cx: "10", cy: "10", r: "7.2" }
                        path { d: "M10 2.8a7.2 7.2 0 0 1 0 14.4z" }
                    }
                }
            }
        }
        main { class: "wrap",
            match tab() {
                1 => rsx! { Sessions {} },
                2 => rsx! { Flow {} },
                3 => rsx! { Projects {} },
                4 => rsx! { Models {} },
                5 => rsx! { year::Years {} },
                _ => rsx! { Now {} },
            }
        }
    }
}

#[component]
fn Freshness() -> Element {
    let app = use_context::<App>();
    let at = app.board.read().at;
    let bad = (app.offline)() || app.board.read().status == Status::Stale;
    rsx! {
        p { class: if bad { "fresh bad" } else { "fresh" },
            if at == 0 || app.board.read().status == Status::Loading {
                "불러오는 중"
            } else {
                Ago { at, after: " 갱신" }
            }
        }
    }
}
