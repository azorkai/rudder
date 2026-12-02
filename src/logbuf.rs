//! Bounded log buffer: a ring of lines capped by line count and by bytes.

use std::collections::VecDeque;

pub const MAX_LINES: usize = 50_000;
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
/// A single line longer than this is cut (minified JSON, binary noise).
pub const MAX_LINE: usize = 32 * 1024;

#[derive(Default)]
pub struct LogBuffer {
    lines: VecDeque<String>,
    bytes: usize,
    max_lines: usize,
    max_bytes: usize,
    /// Lines evicted from the front because of the caps.
    pub dropped: u64,
    /// Total lines ever pushed.
    pub total: u64,
}

impl LogBuffer {
    pub fn new() -> Self {
        Self::with_caps(MAX_LINES, MAX_BYTES)
    }

    pub fn with_caps(max_lines: usize, max_bytes: usize) -> Self {
        LogBuffer {
            max_lines,
            max_bytes,
            ..Default::default()
        }
    }

    pub fn push(&mut self, line: String) {
        let line = sanitize(line);
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        self.total += 1;
        while self.lines.len() > self.max_lines || self.bytes > self.max_bytes {
            match self.lines.pop_front() {
                Some(l) => {
                    self.bytes -= l.len() + 1;
                    self.dropped += 1;
                }
                None => break,
            }
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.bytes = 0;
    }

    pub fn get(&self, i: usize) -> Option<&str> {
        self.lines.get(i).map(String::as_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(String::as_str)
    }

    /// Everything as one text block (for "copy all").
    pub fn text(&self) -> String {
        let mut s = String::with_capacity(self.bytes);
        for l in &self.lines {
            s.push_str(l);
            s.push('\n');
        }
        s
    }

    /// Indices of lines containing `needle` (case-insensitive). Empty needle matches all.
    pub fn matching(&self, needle: &str) -> Vec<usize> {
        if needle.is_empty() {
            return (0..self.lines.len()).collect();
        }
        let n = needle.to_lowercase();
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.to_lowercase().contains(&n))
            .map(|(i, _)| i)
            .collect()
    }
}

/// Strip ANSI escape sequences and control characters, cut absurdly long lines.
pub fn sanitize(line: String) -> String {
    let needs = line.len() > MAX_LINE
        || line
            .chars()
            .any(|c| c == '\x1b' || c == '\r' || (c.is_control() && c != '\t'));
    if !needs {
        return line;
    }
    let mut out = String::with_capacity(line.len().min(MAX_LINE));
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if out.len() >= MAX_LINE {
            out.push('…');
            break;
        }
        match c {
            '\x1b' => {
                // CSI: ESC [ params final(0x40-0x7e); OSC: ESC ] ... BEL/ST; other: skip one char.
                match chars.peek() {
                    Some('[') => {
                        chars.next();
                        for d in chars.by_ref() {
                            if ('\x40'..='\x7e').contains(&d) {
                                break;
                            }
                        }
                    }
                    Some(']') => {
                        chars.next();
                        while let Some(d) = chars.next() {
                            if d == '\x07' {
                                break;
                            }
                            if d == '\x1b' {
                                chars.next();
                                break;
                            }
                        }
                    }
                    Some(_) => {
                        chars.next();
                    }
                    None => {}
                }
            }
            '\r' => {}
            '\t' => out.push_str("    "),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_by_lines() {
        let mut b = LogBuffer::with_caps(3, usize::MAX);
        for i in 0..10 {
            b.push(format!("line {i}"));
        }
        assert_eq!(b.len(), 3);
        assert_eq!(b.get(0), Some("line 7"));
        assert_eq!(b.dropped, 7);
        assert_eq!(b.total, 10);
    }

    #[test]
    fn caps_by_bytes() {
        let mut b = LogBuffer::with_caps(usize::MAX, 50);
        for _ in 0..20 {
            b.push("0123456789".into());
        }
        assert!(b.bytes() <= 50);
        assert_eq!(b.len(), 4); // 4 * 11 = 44 <= 50
        b.clear();
        assert_eq!(b.bytes(), 0);
    }

    #[test]
    fn strips_ansi_and_truncates() {
        assert_eq!(
            sanitize("\x1b[31merror\x1b[0m: boom\r".into()),
            "error: boom"
        );
        assert_eq!(sanitize("\x1b]0;title\x07x".into()), "x");
        let long = "a".repeat(MAX_LINE * 2);
        let s = sanitize(long);
        assert!(s.len() <= MAX_LINE + 4);
        assert!(s.ends_with('…'));
    }

    #[test]
    fn search_is_case_insensitive() {
        let mut b = LogBuffer::new();
        b.push("Starting server".into());
        b.push("GET /health 200".into());
        b.push("ERROR failed".into());
        assert_eq!(b.matching("error"), vec![2]);
        assert_eq!(b.matching("").len(), 3);
        assert!(b.text().ends_with("ERROR failed\n"));
    }
}
