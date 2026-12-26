//! What Nuri says, and when the face turns gold.

use crate::{fmt, nuri::Mood};
use nuri_api::{Activity, Board, Cloud, Status};

/// Today counts as unusual from this many times the usual cost by now...
const MUCH: f64 = 1.5;
/// ...and this many dollars above it, so a quiet morning never rings.
const MUCH_USD: f64 = 50.0;
/// A copy that waits this long is stuck, not slow.
const STUCK_MS: i64 = 24 * 3_600_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Speech {
    pub mood: Mood,
    pub title: String,
    /// Further things worth knowing, most important first.
    pub more: Vec<String>,
}

pub fn count(board: &Board, activity: Activity) -> usize {
    board
        .sessions
        .iter()
        .filter(|s| s.activity == activity)
        .count()
}

pub fn speech(board: &Board, offline: bool) -> Speech {
    if board.status == Status::Loading {
        // After a restart the last board is still on screen while this goes on.
        let title = if offline {
            "서버에 연결하지 못했어요."
        } else {
            "새 기록을 읽고 있어요."
        };
        return Speech {
            mood: if offline { Mood::Turn } else { Mood::Rest },
            title: title.into(),
            more: vec![],
        };
    }
    let (waiting, working) = (
        count(board, Activity::Waiting),
        count(board, Activity::Working),
    );
    let mut asks = Vec::new();
    if offline {
        asks.push("서버와 연결이 끊겼어요. 마지막 숫자를 보여드려요.".to_string());
    } else if board.status == Status::Stale {
        asks.push("새 기록을 읽지 못했어요. 마지막 숫자를 보여드려요.".to_string());
    }
    if waiting > 0 {
        asks.push(format!("세션 {waiting}개가 답을 기다려요."));
    }
    let today = board.windows.first();
    let spent = today.map_or(0.0, |w| w.sum.usd);
    if let Some(usual) = board.today.usual {
        if spent > MUCH * usual && spent - usual > MUCH_USD {
            asks.push("오늘은 평소보다 많이 쓰고 있어요.".to_string());
        }
    }
    let unknown: Vec<&str> = today
        .into_iter()
        .flat_map(|w| &w.models)
        .filter(|m| m.sum.tokens > 0 && m.sum.priced == 0)
        .map(|m| m.name.as_str())
        .collect();
    if !unknown.is_empty() {
        asks.push(format!(
            "단가를 모르는 모델이 있어요: {}",
            unknown.join(", ")
        ));
    }
    let cloud = board.facts.cloud;
    if cloud.on && cloud.behind_since > 0 && board.at - cloud.behind_since > STUCK_MS {
        let place = folder_name(&cloud);
        asks.push(format!("{place}에 기록 사본을 올리지 못하고 있어요."));
    }
    let calm = if nothing_yet(board) {
        "아직 읽을 기록이 없어요.".to_string()
    } else if working > 0 {
        format!("세션 {working}개가 일하고 있어요.")
    } else {
        "지금은 조용해요.".to_string()
    };
    let mood = match (asks.is_empty(), working) {
        (false, _) => Mood::Turn,
        (true, 0) => Mood::Rest,
        _ => Mood::Working,
    };
    let mut lines = asks;
    if working > 0 || lines.is_empty() {
        lines.push(calm);
    }
    let title = lines.remove(0);
    Speech {
        mood,
        title,
        more: lines,
    }
}

pub fn folder_name(cloud: &Cloud) -> &'static str {
    if cloud.drive {
        "구글 드라이브"
    } else {
        "백업 폴더"
    }
}

/// Nothing was ever read: a new computer, or logs kept somewhere else.
pub fn nothing_yet(board: &Board) -> bool {
    let read = board.at != 0 && board.status != Status::Loading;
    read && board.windows.last().is_none_or(|w| w.sum.requests == 0)
}

/// How today compares with the usual cost by this time.
pub fn compared(spent: f64, usual: Option<f64>, days: usize) -> String {
    match usual {
        Some(usual) if usual > 0.0 => {
            let ratio = spent / usual;
            let word = if (0.9..1.1).contains(&ratio) {
                "평소와 비슷해요".to_string()
            } else {
                format!("평소의 {ratio:.1}배예요")
            };
            format!(
                "{word}. 최근 {days}일은 이 시각까지 {}쯤이었어요.",
                fmt::money(usual)
            )
        }
        _ => "평소와 비교할 기록이 아직 모자라요.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nuri_api::*;

    fn board(spent: f64, usual: f64) -> Board {
        let sum = Sum {
            usd: spent,
            tokens: 10,
            priced: 10,
            requests: 1,
            ..Sum::default()
        };
        Board {
            status: Status::Ready,
            at: 1,
            windows: vec![Window {
                sum,
                ..Window::default()
            }],
            today: Today {
                usual: Some(usual),
                usual_days: 14,
                ..Today::default()
            },
            ..Board::default()
        }
    }

    fn session(activity: Activity) -> Session {
        Session {
            title: None,
            project: "a".into(),
            agent: 1,
            model: "m".into(),
            activity,
            first: 0,
            last: 0,
            usd: 0.0,
            tokens: 0,
            requests: 0,
            helpers: 0,
            strip: vec![],
        }
    }

    #[test]
    fn gold_only_when_asked_for() {
        let mut b = board(10.0, 10.0);
        assert_eq!(speech(&b, false).mood, Mood::Rest);
        b.sessions = vec![session(Activity::Working)];
        assert_eq!(speech(&b, false).mood, Mood::Working);
        b.sessions.push(session(Activity::Waiting));
        let s = speech(&b, false);
        assert_eq!(
            (s.mood, s.title.as_str()),
            (Mood::Turn, "세션 1개가 답을 기다려요.")
        );
        assert_eq!(s.more, ["세션 1개가 일하고 있어요."]);
        // Losing the numbers comes before everything else.
        assert!(speech(&b, true).title.contains("연결이 끊겼어요"));
        b.sessions.clear();
        b.status = Status::Stale;
        assert_eq!(speech(&b, false).mood, Mood::Turn);
    }

    #[test]
    fn spending_needs_both_ratio_and_amount() {
        assert_eq!(speech(&board(9.0, 1.0), false).mood, Mood::Rest);
        assert_eq!(speech(&board(1000.0, 900.0), false).mood, Mood::Rest);
        assert_eq!(speech(&board(900.0, 300.0), false).mood, Mood::Turn);
    }

    #[test]
    fn a_stuck_copy_is_told_after_a_day() {
        let mut b = board(1.0, 1.0);
        b.at = 100 * STUCK_MS;
        b.facts.cloud = Cloud {
            on: true,
            drive: true,
            at: 1,
            behind_since: b.at - STUCK_MS / 2,
        };
        assert_eq!(speech(&b, false).mood, Mood::Rest);
        b.facts.cloud.behind_since = b.at - STUCK_MS - 1;
        assert!(speech(&b, false).title.contains("구글 드라이브"));
        b.facts.cloud.drive = false;
        assert!(speech(&b, false).title.contains("백업 폴더"));
        b.facts.cloud.on = false;
        assert_eq!(speech(&b, false).mood, Mood::Rest);
    }

    #[test]
    fn a_new_computer_is_told_that_nothing_was_found() {
        let mut b = board(0.0, 0.0);
        assert!(!nothing_yet(&b));
        b.windows[0].sum.requests = 0;
        let s = speech(&b, false);
        assert_eq!(
            (s.mood, s.title.as_str()),
            (Mood::Rest, "아직 읽을 기록이 없어요.")
        );
        b.status = Status::Loading;
        assert!(!nothing_yet(&b));
    }

    #[test]
    fn an_unpriced_model_is_named() {
        let mut b = board(1.0, 1.0);
        b.windows[0].models = vec![Model {
            name: "new-model".into(),
            sum: Sum {
                tokens: 5,
                ..Sum::default()
            },
            ..Model::default()
        }];
        assert!(speech(&b, false).title.contains("new-model"));
    }
}
