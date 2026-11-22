//! A glass teletype: 80 columns, 24 lines, upper case, scrolling.

/// Columns.
pub const COLS: usize = 80;
/// Lines.
pub const ROWS: usize = 24;

/// The screen of a simple serial terminal.
pub struct Terminal {
    lines: Vec<Vec<u8>>,
    col: usize,
}

impl Default for Terminal {
    fn default() -> Self {
        Terminal {
            lines: vec![Vec::new()],
            col: 0,
        }
    }
}

impl Terminal {
    /// Shows bytes received from the computer.
    pub fn put(&mut self, bytes: &[u8]) {
        for &b in bytes {
            match b & 0x7F {
                b'\r' => self.col = 0,
                b'\n' => {
                    self.lines.push(Vec::new());
                    if self.lines.len() > ROWS {
                        self.lines.remove(0);
                    }
                }
                0x08 | 0x7F => self.col = self.col.saturating_sub(1),
                0x0C => {
                    self.lines = vec![Vec::new()];
                    self.col = 0;
                }
                c @ 0x20..=0x7E => {
                    if self.col >= COLS {
                        self.put(b"\r\n");
                    }
                    if let Some(line) = self.lines.last_mut() {
                        if line.len() <= self.col {
                            line.resize(self.col, b' ');
                            line.push(c);
                        } else if let Some(slot) = line.get_mut(self.col) {
                            *slot = c;
                        }
                    }
                    self.col += 1;
                }
                _ => {}
            }
        }
    }

    /// The screen as text, one line each.
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Cursor position (column, line).
    pub fn cursor(&self) -> (usize, usize) {
        (self.col, self.lines.len().saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_returns_and_scrolls() {
        let mut t = Terminal::default();
        t.put(b"OK\r\nAB\x08C");
        assert_eq!(t.text(), "OK\nAC");
        for _ in 0..30 {
            t.put(b"X\r\n");
        }
        assert_eq!(t.text().lines().count(), ROWS - 1);
    }
}
