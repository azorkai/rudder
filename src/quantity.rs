//! Kubernetes resource quantities (`250m`, `128Mi`, `1500000n`) and their display forms.

/// CPU quantity in millicores. Accepts `n`, `u`, `m` and plain / fractional cores.
pub fn parse_cpu_milli(q: &str) -> Option<f64> {
    let q = q.trim();
    if q.is_empty() {
        return None;
    }
    let (num, scale) = match q.as_bytes()[q.len() - 1] {
        b'n' => (&q[..q.len() - 1], 1e-6),
        b'u' => (&q[..q.len() - 1], 1e-3),
        b'm' => (&q[..q.len() - 1], 1.0),
        _ => (q, 1000.0),
    };
    num.parse::<f64>().ok().map(|v| v * scale)
}

/// Memory / storage quantity in bytes (binary and decimal suffixes, exponent form).
pub fn parse_bytes(q: &str) -> Option<f64> {
    let q = q.trim();
    if q.is_empty() {
        return None;
    }
    const SUFFIX: &[(&str, f64)] = &[
        ("Ki", 1024.0),
        ("Mi", 1024.0 * 1024.0),
        ("Gi", 1024.0 * 1024.0 * 1024.0),
        ("Ti", 1024.0 * 1024.0 * 1024.0 * 1024.0),
        ("Pi", 1024.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0),
        ("k", 1e3),
        ("K", 1e3),
        ("M", 1e6),
        ("G", 1e9),
        ("T", 1e12),
        ("P", 1e15),
        ("m", 1e-3),
    ];
    for (suf, mult) in SUFFIX {
        if let Some(num) = q.strip_suffix(suf) {
            return num.parse::<f64>().ok().map(|v| v * mult);
        }
    }
    q.parse::<f64>().ok()
}

pub fn fmt_cpu(milli: f64) -> String {
    if milli >= 1000.0 {
        format!("{:.1}", milli / 1000.0)
    } else {
        format!("{}m", milli.round() as i64)
    }
}

pub fn fmt_bytes(b: f64) -> String {
    const U: &[&str] = &["B", "Ki", "Mi", "Gi", "Ti", "Pi"];
    let mut v = b.max(0.0);
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{}B", v as i64)
    } else if v >= 100.0 {
        format!("{:.0}{}", v, U[i])
    } else {
        format!("{:.1}{}", v, U[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu() {
        assert_eq!(parse_cpu_milli("250m"), Some(250.0));
        assert_eq!(parse_cpu_milli("2"), Some(2000.0));
        assert_eq!(parse_cpu_milli("0.5"), Some(500.0));
        assert_eq!(parse_cpu_milli("1500000n"), Some(1.5));
        assert_eq!(parse_cpu_milli(""), None);
        assert_eq!(fmt_cpu(1500.0), "1.5");
        assert_eq!(fmt_cpu(12.4), "12m");
    }

    #[test]
    fn memory() {
        assert_eq!(parse_bytes("128Mi"), Some(128.0 * 1024.0 * 1024.0));
        assert_eq!(parse_bytes("1Gi"), Some(1_073_741_824.0));
        assert_eq!(parse_bytes("500M"), Some(5e8));
        assert_eq!(parse_bytes("1024"), Some(1024.0));
        assert_eq!(parse_bytes("x"), None);
        assert_eq!(fmt_bytes(128.0 * 1024.0 * 1024.0), "128Mi");
        assert_eq!(fmt_bytes(1536.0 * 1024.0), "1.5Mi");
        assert_eq!(fmt_bytes(12.0), "12B");
    }
}
