use unicode_width::UnicodeWidthChar;

use crate::theme::Style;

#[derive(Clone, Debug)]
pub struct Glyph {
    pub ch: char,
    pub w: u8,
    pub src: usize,
    pub style: Style,
}

pub fn glyph(ch: char, src: usize, style: Style) -> Glyph {
    Glyph {
        ch,
        w: UnicodeWidthChar::width(ch).unwrap_or(0).min(2) as u8,
        src,
        style,
    }
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub glyphs: Vec<Glyph>,
    pub start: usize,
    pub end: usize,
}

impl Row {
    #[allow(dead_code)]
    pub fn width(&self) -> usize {
        self.glyphs.iter().map(|g| g.w as usize).sum()
    }

    /// End of the row ignoring trailing spaces, so the cursor does not sit past
    /// the text when a line wraps at a space.
    pub fn trim_end(&self) -> usize {
        let mut end = self.end;
        for g in self.glyphs.iter().rev() {
            if g.ch == ' ' {
                end = g.src;
            } else {
                break;
            }
        }
        end.max(self.start)
    }
}

#[derive(Clone, Debug, Default)]
pub struct LineLayout {
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub lines: Vec<LineLayout>,
    pub starts: Vec<usize>,
    pub total: usize,
    pub width: usize,
}

impl Layout {
    pub fn build(
        lines: &[Vec<char>],
        width: usize,
        mut render: impl FnMut(usize, &[char]) -> Vec<Glyph>,
    ) -> Layout {
        let width = width.max(1);
        let mut out = Layout {
            lines: Vec::with_capacity(lines.len()),
            starts: Vec::with_capacity(lines.len()),
            total: 0,
            width,
        };
        for (i, line) in lines.iter().enumerate() {
            let glyphs = render(i, line);
            let rows = wrap(&glyphs, width);
            out.lines.push(LineLayout { rows });
        }
        out.recompute();
        out
    }

    pub fn recompute(&mut self) {
        self.starts.clear();
        self.starts.reserve(self.lines.len());
        let mut total = 0;
        for line in &self.lines {
            self.starts.push(total);
            total += line.rows.len();
        }
        self.total = total;
    }

    pub fn flat_index(&self, line: usize, row: usize) -> usize {
        self.starts.get(line).copied().unwrap_or(0) + row
    }

    pub fn locate(&self, flat: usize) -> (usize, usize) {
        if self.starts.is_empty() {
            return (0, 0);
        }
        let flat = flat.min(self.total.saturating_sub(1));
        let line = match self.starts.binary_search(&flat) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        (line, flat - self.starts[line])
    }

    /// Which visual row holds `col`, and the cell offset inside that row.
    pub fn row_of(&self, line: usize, col: usize) -> (usize, usize) {
        let Some(ll) = self.lines.get(line) else {
            return (0, 0);
        };
        if ll.rows.is_empty() {
            return (0, 0);
        }
        let mut idx = ll.rows.len() - 1;
        for (i, r) in ll.rows.iter().enumerate() {
            if col < r.end {
                idx = i;
                break;
            }
        }
        let row = &ll.rows[idx];
        let mut x = 0;
        for g in &row.glyphs {
            if g.src >= col {
                break;
            }
            x += g.w as usize;
        }
        (idx, x)
    }

    /// Source column for a cell offset inside a visual row.
    pub fn col_at(&self, line: usize, row: usize, x: usize) -> usize {
        let Some(ll) = self.lines.get(line) else {
            return 0;
        };
        let Some(r) = ll.rows.get(row) else {
            return 0;
        };
        let mut acc = 0;
        for g in &r.glyphs {
            if x < acc + g.w as usize {
                return g.src;
            }
            acc += g.w as usize;
        }
        r.trim_end()
    }
}

pub fn wrap(glyphs: &[Glyph], width: usize) -> Vec<Row> {
    let width = width.max(1);
    if glyphs.is_empty() {
        return vec![Row {
            glyphs: Vec::new(),
            start: 0,
            end: 0,
        }];
    }
    let mut rows = Vec::new();
    let mut start = 0;
    while start < glyphs.len() {
        let mut end = start;
        let mut used = 0;
        let mut last_space: Option<usize> = None;
        while end < glyphs.len() {
            let w = glyphs[end].w as usize;
            if used + w > width {
                break;
            }
            used += w;
            if glyphs[end].ch == ' ' {
                last_space = Some(end);
            }
            end += 1;
        }
        let break_at = if end >= glyphs.len() {
            glyphs.len()
        } else if let Some(sp) = last_space {
            sp + 1
        } else if end > start {
            end
        } else {
            start + 1
        };
        let break_at = break_at.max(start + 1).min(glyphs.len());
        let slice = &glyphs[start..break_at];
        rows.push(Row {
            glyphs: slice.to_vec(),
            start: slice.first().map_or(0, |g| g.src),
            end: slice.last().map_or(0, |g| g.src + 1),
        });
        start = break_at;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Style;

    fn glyphs(text: &str) -> Vec<Glyph> {
        text.chars()
            .enumerate()
            .map(|(i, c)| glyph(c, i, Style::PLAIN))
            .collect()
    }

    fn widths(rows: &[Row]) -> Vec<usize> {
        rows.iter().map(|r| r.width()).collect()
    }

    #[test]
    fn empty_line_has_one_row() {
        let rows = wrap(&[], 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].width(), 0);
    }

    #[test]
    fn short_line_is_one_row() {
        let rows = wrap(&glyphs("hello"), 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].end, 5);
    }

    #[test]
    fn breaks_at_space() {
        let rows = wrap(&glyphs("hello world"), 8);
        assert_eq!(rows.len(), 2);
        assert_eq!(widths(&rows), vec![6, 5]);
        assert_eq!(rows[0].start, 0);
        assert_eq!(rows[1].start, 6);
    }

    #[test]
    fn hard_breaks_long_words() {
        let rows = wrap(&glyphs("abcdefghij"), 4);
        assert_eq!(rows.len(), 3);
        assert!(widths(&rows).iter().all(|w| *w <= 4));
    }

    #[test]
    fn trims_trailing_spaces_at_break() {
        let rows = wrap(&glyphs("hello world"), 8);
        assert_eq!(rows[0].trim_end(), 5);
    }

    #[test]
    fn wide_chars_count_two_cells() {
        let rows = wrap(&glyphs("日本語"), 5);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].width(), 4);
    }

    #[test]
    fn cursor_mapping_round_trips() {
        let lines = vec!["hello world foo".chars().collect()];
        let layout = Layout::build(&lines, 8, |_, chars| {
            chars
                .iter()
                .enumerate()
                .map(|(i, c)| glyph(*c, i, Style::PLAIN))
                .collect()
        });
        for col in 0..=15 {
            let (row, x) = layout.row_of(0, col);
            assert_eq!(layout.col_at(0, row, x), col, "col {col}");
        }
    }

    #[test]
    fn locate_maps_back() {
        let lines = vec![
            "aaaa bbbb".chars().collect(),
            String::new().chars().collect(),
            "c".chars().collect(),
        ];
        let layout = Layout::build(&lines, 5, |_, chars| {
            chars
                .iter()
                .enumerate()
                .map(|(i, c)| glyph(*c, i, Style::PLAIN))
                .collect()
        });
        assert_eq!(layout.total, 4);
        assert_eq!(layout.locate(0), (0, 0));
        assert_eq!(layout.locate(1), (0, 1));
        assert_eq!(layout.locate(2), (1, 0));
        assert_eq!(layout.locate(3), (2, 0));
    }
}
