//! Tiny RFC 3339 parser and kubectl-style durations (no date/time dependency).

/// Seconds since the Unix epoch for `YYYY-MM-DDTHH:MM:SS[.fraction](Z|+HH:MM|-HH:MM)`.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> { s.get(a..z)?.parse::<i64>().ok() };
    if b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b't' || b[10] == b' ') {
        return None;
    }
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
    }
    let offset = match b.get(i)? {
        b'Z' | b'z' => 0,
        sign @ (b'+' | b'-') => {
            let oh = num(i + 1, i + 3)?;
            let om = num(i + 4, i + 6).unwrap_or(0);
            let v = oh * 3600 + om * 60;
            if *sign == b'+' { v } else { -v }
        }
        _ => return None,
    };
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + sec - offset)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `YYYY-MM-DDTHH:MM:SSZ` for epoch seconds.
pub fn fmt_rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// kubectl's `duration.HumanDuration` (AGE column): `45s`, `3m12s`, `2h5m`, `4d6h`, `3y10d`.
pub fn human_duration(secs: i64) -> String {
    let s = secs.max(0);
    if s < 120 {
        return format!("{s}s");
    }
    let m = s / 60;
    if m < 10 {
        return format!("{m}m{}s", s % 60);
    }
    if m < 180 {
        return format!("{m}m");
    }
    let h = s / 3600;
    if h < 8 {
        return format!("{h}h{}m", m % 60);
    }
    if h < 48 {
        return format!("{h}h");
    }
    let d = h / 24;
    if d < 8 {
        return format!("{d}d{}h", h % 24);
    }
    if d < 730 {
        return format!("{d}d");
    }
    format!("{}y{}d", d / 365, d % 365)
}

/// Age of an RFC 3339 timestamp relative to `now`.
pub fn age_of(ts: &str, now: i64) -> String {
    match parse_rfc3339(ts) {
        Some(t) => human_duration(now - t),
        None => "-".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_instants() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(parse_rfc3339("2026-12-01T10:20:30Z"), Some(1_796_120_430));
        // fraction and offsets
        assert_eq!(
            parse_rfc3339("2026-12-01T10:20:30.123456Z"),
            Some(1_796_120_430)
        );
        assert_eq!(
            parse_rfc3339("2026-12-01T12:20:30+02:00"),
            Some(1_796_120_430)
        );
        assert_eq!(parse_rfc3339("garbage"), None);
        assert_eq!(parse_rfc3339("2026-13-01T10:20:30Z"), None);
    }

    #[test]
    fn formats_and_parses_back() {
        for t in [0, 951_868_800, 1_796_120_430, 1_709_164_800, 4_102_444_799] {
            assert_eq!(parse_rfc3339(&fmt_rfc3339(t)), Some(t), "{t}");
        }
        assert_eq!(fmt_rfc3339(1_796_120_430), "2026-12-01T10:20:30Z");
    }

    #[test]
    fn leap_years() {
        // 2024-02-29 exists, 2024-03-01 is one day later.
        let a = parse_rfc3339("2024-02-29T00:00:00Z").unwrap();
        let b = parse_rfc3339("2024-03-01T00:00:00Z").unwrap();
        assert_eq!(b - a, 86_400);
    }

    #[test]
    fn durations_match_kubectl() {
        assert_eq!(human_duration(5), "5s");
        assert_eq!(human_duration(119), "119s");
        assert_eq!(human_duration(125), "2m5s");
        assert_eq!(human_duration(12 * 60), "12m");
        assert_eq!(human_duration(3 * 3600 + 5 * 60), "3h5m");
        assert_eq!(human_duration(10 * 3600), "10h");
        assert_eq!(human_duration(3 * 86_400 + 4 * 3600), "3d4h");
        assert_eq!(human_duration(20 * 86_400), "20d");
        assert_eq!(human_duration(800 * 86_400), "2y70d");
        assert_eq!(human_duration(-5), "0s");
    }
}
