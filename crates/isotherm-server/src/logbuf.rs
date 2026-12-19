//! Keeps the last log lines in memory, so the UI can attach them to an error
//! report (on a phone there is no terminal to look at).

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const KEEP: usize = 300;

static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Writer for `tracing_subscriber::fmt().with_writer(|| Tee(inner))`: passes
/// everything on to `inner` and keeps a copy.
pub struct Tee<W: Write>(pub W);

impl<W: Write> Write for Tee<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut lines = LINES.lock().unwrap_or_else(|e| e.into_inner());
        for l in text.lines().filter(|l| !l.trim().is_empty()) {
            if lines.len() == KEEP {
                lines.pop_front();
            }
            lines.push_back(format!("{ms} {}", strip_ansi(l)));
        }
        drop(lines);
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// The last `n` lines, oldest first, each starting with the Unix time in ms.
pub fn tail(n: usize) -> Vec<String> {
    let lines = LINES.lock().unwrap_or_else(|e| e.into_inner());
    lines.iter().skip(lines.len().saturating_sub(n)).cloned().collect()
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // ESC [ ... letter
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_lines_without_colours() {
        let mut t = Tee(Vec::new());
        writeln!(t, "\u{1b}[32m INFO\u{1b}[0m first").unwrap();
        writeln!(t, "second").unwrap();
        let last = tail(2);
        assert!(last[0].ends_with(" INFO first"), "{last:?}");
        assert!(last[1].ends_with("second"));
        assert_eq!(t.0.len(), "\u{1b}[32m INFO\u{1b}[0m first\nsecond\n".len());
    }
}
