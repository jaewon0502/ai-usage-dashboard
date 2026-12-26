//! Numbers and times as a Korean reader says them.

use nuri_api::Sum;

fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        out.insert(0, '-');
    }
    out
}

pub fn count(n: i64) -> String {
    grouped(n)
}

/// `$1,521`, `$41.20`, `$0.064`
pub fn money(x: f64) -> String {
    let x = x + 0.0; // the sum of nothing is -0
    if x >= 100.0 {
        format!("${}", grouped(x.round() as i64))
    } else if x >= 0.995 || x == 0.0 {
        format!("${x:.2}")
    } else {
        format!("${x:.3}")
    }
}

/// A cost that leaves unpriced tokens out says so.
pub fn cost(sum: &Sum) -> String {
    if sum.tokens > 0 && sum.priced == 0 {
        "단가 없음".into()
    } else if sum.tokens > 0 && (sum.priced as f64) < 0.9995 * sum.tokens as f64 {
        format!("{} 이상", money(sum.usd))
    } else {
        money(sum.usd)
    }
}

/// `3.5억`, `5,245만`, `840`
pub fn tokens(n: i64) -> String {
    let unit = |size: f64, name: &str| {
        let x = n as f64 / size;
        if x < 10.0 {
            format!("{x:.1}{name}")
        } else {
            format!("{}{name}", grouped(x.round() as i64))
        }
    };
    match n {
        99_995_000.. => unit(1e8, "억"),
        10_000.. => unit(1e4, "만"),
        _ => grouped(n),
    }
}

pub fn ago(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    match s {
        0..=4 => "방금".into(),
        5..=59 => format!("{s}초 전"),
        60..=3599 => format!("{}분 전", s / 60),
        3600..=86_399 => format!("{}시간 전", s / 3600),
        _ => format!("{}일 전", s / 86_400),
    }
}

/// `14:05` in Korea.
pub fn clock(ms: i64) -> String {
    let minute = (ms.div_euclid(60_000) + 540).rem_euclid(1440);
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

/// `14:05` today, `12월 24일` before that; both in Korea.
pub fn when(ms: i64, now: i64) -> String {
    let day = |ms: i64| (ms.div_euclid(60_000) + 540).div_euclid(1440);
    if day(ms) == day(now) {
        return clock(ms);
    }
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    let z = day(ms) + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    format!("{m}월 {d}일")
}

/// `2026-07` -> `7월`
pub fn month(month: &str) -> String {
    let number = month.split('-').nth(1).unwrap_or(month);
    format!("{}월", number.trim_start_matches('0'))
}

/// `2026-12-26` -> `12월 26일`
pub fn date(day: &str) -> String {
    let mut parts = day.split('-').skip(1).map(|p| p.trim_start_matches('0'));
    match (parts.next(), parts.next()) {
        (Some(m), Some(d)) => format!("{m}월 {d}일"),
        _ => day.into(),
    }
}

pub fn percent(part: f64, whole: f64) -> String {
    let p = if whole > 0.0 {
        100.0 * part / whole
    } else {
        0.0
    };
    match p {
        p if p > 0.0 && p < 1.0 => "1% 미만".into(),
        // Never claim all of it while something is missing.
        p if p < 100.0 => format!("{}%", (p.round() as i64).min(99)),
        _ => "100%".into(),
    }
}

/// The smallest round axis end that covers `max`, always with four even steps.
pub fn axis(max: f64) -> f64 {
    if max <= 0.0 {
        return 1.0;
    }
    let power = 10f64.powf(max.log10().floor());
    [1.0, 2.0, 4.0, 6.0, 8.0, 10.0]
        .into_iter()
        .map(|s| s * power)
        .find(|end| *end >= max * 0.999_999)
        .unwrap_or(10.0 * power)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_like_korean() {
        assert_eq!(money(1520.6), "$1,521");
        assert_eq!(money(41.2), "$41.20");
        assert_eq!(money(0.0642), "$0.064");
        assert_eq!(money(0.0), "$0.00");
        assert_eq!(money(-0.0), "$0.00");
        assert_eq!(tokens(840), "840");
        assert_eq!(tokens(52_446_629), "5,245만");
        assert_eq!(tokens(99_999_999), "1.0억");
        assert_eq!(tokens(35_244_636_858), "352억");
        assert_eq!(ago(65_000), "1분 전");
        assert_eq!(ago(-3), "방금");
        assert_eq!(clock(1_798_246_800_000), "10:00");
        assert_eq!(date("2026-09-05"), "9월 5일");
        assert_eq!(month("2026-07"), "7월");
        assert_eq!(month("2025-11"), "11월");
        let now = 1_798_246_800_000; // 26 December, 10:00
        assert_eq!(when(now - 3_600_000, now), "09:00");
        assert_eq!(when(now - 11 * 3_600_000, now), "12월 25일");
        assert_eq!(when(now - 301 * 86_400_000, now), "2월 28일");
        assert_eq!(percent(999.0, 1000.0), "99%");
    }

    #[test]
    fn unpriced_tokens_show() {
        let sum = |priced| Sum {
            tokens: 1000,
            priced,
            usd: 2.0,
            ..Sum::default()
        };
        assert_eq!(cost(&sum(1000)), "$2.00");
        assert_eq!(cost(&sum(900)), "$2.00 이상");
        assert_eq!(cost(&sum(0)), "단가 없음");
    }

    #[test]
    fn axis_ends_are_round() {
        assert_eq!(axis(41.0), 60.0);
        assert_eq!(axis(1521.0), 2000.0);
        assert_eq!(axis(0.0), 1.0);
        assert_eq!(axis(10.0), 10.0);
    }
}
