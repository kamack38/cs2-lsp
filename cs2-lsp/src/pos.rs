//! Byte offsets (tree-sitter) <-> LSP positions, in UTF-8 or UTF-16 columns.

use std::ops::Range as Bytes;
use tower_lsp_server::ls_types::{Position, Range};

pub struct LineIndex<'a> {
    text: &'a str,
    starts: Vec<usize>,
    utf8: bool,
}

impl<'a> LineIndex<'a> {
    pub fn new(text: &'a str, utf8: bool) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self { text, starts, utf8 }
    }

    pub fn position(&self, byte: usize) -> Position {
        let line = self.starts.partition_point(|&s| s <= byte) - 1;
        let start = self.starts[line];
        let col = if self.utf8 {
            byte - start
        } else {
            self.text[start..byte].encode_utf16().count()
        };
        Position::new(line as u32, col as u32)
    }

    pub fn range(&self, r: Bytes<usize>) -> Range {
        Range::new(self.position(r.start), self.position(r.end))
    }

    /// Clamps positions past the end of a line to the line end.
    pub fn byte(&self, p: Position) -> usize {
        let Some(&start) = self.starts.get(p.line as usize) else {
            return self.text.len();
        };
        let end = self
            .starts
            .get(p.line as usize + 1)
            .map_or(self.text.len(), |&e| e - 1);
        let line = &self.text[start..end];
        if self.utf8 {
            let mut col = (p.character as usize).min(line.len());
            while !line.is_char_boundary(col) {
                col -= 1;
            }
            return start + col;
        }
        let mut units = 0;
        for (i, ch) in line.char_indices() {
            if units >= p.character as usize {
                return start + i;
            }
            units += ch.len_utf16();
        }
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_round_trip() {
        let text = "echo \"zażółć 😀\"\nbind x y";
        let idx = LineIndex::new(text, false);
        let emoji = text.find('😀').unwrap();
        assert_eq!(idx.position(emoji), Position::new(0, 13));
        assert_eq!(idx.byte(Position::new(0, 13)), emoji);
        assert_eq!(idx.byte(Position::new(1, 5)), text.find('x').unwrap());
        assert_eq!(idx.byte(Position::new(0, 99)), text.find('\n').unwrap());
    }

    #[test]
    fn utf8_columns_are_bytes() {
        let idx = LineIndex::new("żx", true);
        assert_eq!(idx.position(2), Position::new(0, 2));
        assert_eq!(idx.byte(Position::new(0, 1)), 0); // inside 'ż' snaps back
    }
}
