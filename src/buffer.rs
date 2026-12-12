#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }
}

#[derive(Clone, Debug)]
pub struct Buffer {
    pub lines: Vec<Vec<char>>,
    pub crlf: bool,
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer {
            lines: vec![Vec::new()],
            crlf: false,
        }
    }

    pub fn from_text(text: &str) -> Buffer {
        let crlf = text.contains("\r\n");
        let mut lines: Vec<Vec<char>> = text
            .split('\n')
            .map(|l| l.trim_end_matches('\r').chars().collect())
            .collect();
        if lines.is_empty() {
            lines.push(Vec::new());
        }
        Buffer { lines, crlf }
    }

    pub fn text(&self) -> String {
        self.join("\n")
    }

    /// Text as it should be written to disk, keeping the file's line endings.
    pub fn file_text(&self) -> String {
        if self.crlf {
            self.join("\r\n")
        } else {
            self.text()
        }
    }

    fn join(&self, sep: &str) -> String {
        let mut out = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            out.extend(line.iter());
        }
        out
    }

    pub fn len(&self, line: usize) -> usize {
        self.lines.get(line).map_or(0, |l| l.len())
    }

    pub fn last_pos(&self) -> Pos {
        let line = self.lines.len() - 1;
        Pos::new(line, self.len(line))
    }

    pub fn clamp(&self, pos: Pos) -> Pos {
        let line = pos.line.min(self.lines.len() - 1);
        let col = pos.col.min(self.len(line));
        Pos::new(line, col)
    }

    pub fn char_at(&self, pos: Pos) -> Option<char> {
        self.lines
            .get(pos.line)
            .and_then(|l| l.get(pos.col))
            .copied()
    }

    pub fn insert(&mut self, pos: Pos, ch: char) {
        let line = pos.line.min(self.lines.len() - 1);
        let col = pos.col.min(self.len(line));
        self.lines[line].insert(col, ch);
    }

    /// Split the line at `pos`, returning the cursor position after the split.
    pub fn split(&mut self, pos: Pos) -> Pos {
        let line = pos.line.min(self.lines.len() - 1);
        let col = pos.col.min(self.len(line));
        let tail: Vec<char> = self.lines[line].split_off(col);
        self.lines.insert(line + 1, tail);
        Pos::new(line + 1, 0)
    }

    /// Backspace at `pos`: removes the character before the cursor.
    pub fn delete_back(&mut self, pos: Pos) -> Pos {
        let line = pos.line.min(self.lines.len() - 1);
        let col = pos.col.min(self.len(line));
        if col > 0 {
            self.lines[line].remove(col - 1);
            Pos::new(line, col - 1)
        } else if line > 0 {
            let tail = self.lines.remove(line);
            let prev = line - 1;
            let col = self.lines[prev].len();
            self.lines[prev].extend(tail);
            Pos::new(prev, col)
        } else {
            pos
        }
    }

    /// Delete at `pos`: removes the character under the cursor.
    pub fn delete_forward(&mut self, pos: Pos) -> Pos {
        let line = pos.line.min(self.lines.len() - 1);
        let col = pos.col.min(self.len(line));
        if col < self.lines[line].len() {
            self.lines[line].remove(col);
        } else if line + 1 < self.lines.len() {
            let tail = self.lines.remove(line + 1);
            self.lines[line].extend(tail);
        }
        Pos::new(line, col)
    }

    pub fn delete_range(&mut self, a: Pos, b: Pos) -> Pos {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let a = self.clamp(a);
        let b = self.clamp(b);
        if a == b {
            return a;
        }
        if a.line == b.line {
            self.lines[a.line].drain(a.col..b.col);
        } else {
            let tail: Vec<char> = self.lines[b.line][b.col..].to_vec();
            self.lines[a.line].truncate(a.col);
            self.lines[a.line].extend(tail);
            self.lines.drain(a.line + 1..=b.line);
        }
        a
    }

    /// Remove whole lines, newlines included, and return where the cursor
    /// should land. Removing the last line lands at the end of the one before.
    pub fn delete_lines(&mut self, start: usize, end: usize) -> Pos {
        let start = start.min(self.lines.len() - 1);
        let end = end.min(self.lines.len() - 1);
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        self.lines.drain(start..=end);
        if self.lines.is_empty() {
            self.lines.push(Vec::new());
            return Pos::new(0, 0);
        }
        if start >= self.lines.len() {
            let line = self.lines.len() - 1;
            Pos::new(line, self.lines[line].len())
        } else {
            Pos::new(start, 0)
        }
    }

    pub fn slice(&self, a: Pos, b: Pos) -> String {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let a = self.clamp(a);
        let b = self.clamp(b);
        let mut out = String::new();
        if a.line == b.line {
            out.extend(self.lines[a.line][a.col..b.col].iter());
            return out;
        }
        out.extend(self.lines[a.line][a.col..].iter());
        for line in &self.lines[a.line + 1..b.line] {
            out.push('\n');
            out.extend(line.iter());
        }
        out.push('\n');
        out.extend(self.lines[b.line][..b.col].iter());
        out
    }

    pub fn word_count(&self) -> usize {
        let mut count = 0;
        for line in &self.lines {
            let text: String = line.iter().collect();
            let text = strip_ordered_marker(text.trim_start());
            count += text
                .split_whitespace()
                .filter(|w| w.chars().any(|c| c.is_alphanumeric()))
                .count();
        }
        count
    }

    /// Move forward to the start of the next word.
    pub fn next_word(&self, pos: Pos) -> Pos {
        let mut pos = self.clamp(pos);
        while let Some(c) = self.char_at(pos) {
            if !is_word_char(c) {
                break;
            }
            pos.col += 1;
        }
        loop {
            match self.char_at(pos) {
                Some(c) if !is_word_char(c) => pos.col += 1,
                Some(_) => return pos,
                None => {
                    if pos.line + 1 >= self.lines.len() {
                        return pos;
                    }
                    pos = Pos::new(pos.line + 1, 0);
                }
            }
        }
    }

    pub fn prev_word(&self, pos: Pos) -> Pos {
        let mut pos = self.clamp(pos);
        loop {
            if pos.col == 0 {
                if pos.line == 0 {
                    return pos;
                }
                pos = Pos::new(pos.line - 1, self.len(pos.line - 1));
                continue;
            }
            let c = self.char_at(Pos::new(pos.line, pos.col - 1)).unwrap_or(' ');
            if is_word_char(c) {
                break;
            }
            pos.col -= 1;
        }
        while pos.col > 0 {
            let c = self.char_at(Pos::new(pos.line, pos.col - 1)).unwrap_or(' ');
            if !is_word_char(c) {
                break;
            }
            pos.col -= 1;
        }
        pos
    }
}

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn strip_ordered_marker(s: &str) -> &str {
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &s[digits..];
        let rest = rest
            .strip_prefix('.')
            .or_else(|| rest.strip_prefix(')'))
            .unwrap_or("");
        if let Some(rest) = rest.strip_prefix(' ') {
            return rest;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_keeps_trailing_newline() {
        let text = "one\ntwo\n";
        assert_eq!(Buffer::from_text(text).text(), text);
        assert_eq!(Buffer::from_text("").text(), "");
    }

    #[test]
    fn crlf_is_normalized_but_preserved_for_disk() {
        let b = Buffer::from_text("one\r\ntwo\r\n");
        assert!(b.crlf);
        assert_eq!(b.text(), "one\ntwo\n");
        assert_eq!(b.file_text(), "one\r\ntwo\r\n");
    }

    #[test]
    fn lf_files_stay_lf_on_disk() {
        let b = Buffer::from_text("one\ntwo\n");
        assert!(!b.crlf);
        assert_eq!(b.file_text(), "one\ntwo\n");
    }

    #[test]
    fn mixed_endings_are_saved_as_crlf() {
        let b = Buffer::from_text("one\r\ntwo\nthree");
        assert!(b.crlf);
        assert_eq!(b.file_text(), "one\r\ntwo\r\nthree");
    }

    #[test]
    fn crlf_is_normalized() {
        assert_eq!(Buffer::from_text("a\r\nb").text(), "a\nb");
    }

    #[test]
    fn delete_back_joins_lines() {
        let mut b = Buffer::from_text("ab\ncd");
        let p = b.delete_back(Pos::new(1, 0));
        assert_eq!(p, Pos::new(0, 2));
        assert_eq!(b.text(), "abcd");
    }

    #[test]
    fn delete_range_across_lines() {
        let mut b = Buffer::from_text("hello\nworld");
        let p = b.delete_range(Pos::new(0, 1), Pos::new(1, 3));
        assert_eq!(p, Pos::new(0, 1));
        assert_eq!(b.text(), "hld");
    }

    #[test]
    fn delete_lines_removes_a_middle_line() {
        let mut b = Buffer::from_text("a\nb\nc");
        let p = b.delete_lines(1, 1);
        assert_eq!(p, Pos::new(1, 0));
        assert_eq!(b.text(), "a\nc");
    }

    #[test]
    fn delete_lines_removes_a_range() {
        let mut b = Buffer::from_text("a\nb\nc\nd");
        let p = b.delete_lines(1, 2);
        assert_eq!(p, Pos::new(1, 0));
        assert_eq!(b.text(), "a\nd");
    }

    #[test]
    fn delete_lines_lands_at_the_end_of_the_previous_line() {
        let mut b = Buffer::from_text("a\nb");
        let p = b.delete_lines(1, 1);
        assert_eq!(p, Pos::new(0, 1));
        assert_eq!(b.text(), "a");
    }

    #[test]
    fn delete_lines_keeps_one_empty_line() {
        let mut b = Buffer::from_text("only");
        let p = b.delete_lines(0, 0);
        assert_eq!(p, Pos::new(0, 0));
        assert_eq!(b.text(), "");
    }

    #[test]
    fn slice_across_lines() {
        let b = Buffer::from_text("hello\nworld");
        assert_eq!(b.slice(Pos::new(0, 2), Pos::new(1, 2)), "llo\nwo");
    }

    #[test]
    fn words() {
        let b = Buffer::from_text("one two\nthree");
        assert_eq!(b.word_count(), 3);
    }

    #[test]
    fn words_ignore_list_markers() {
        let b = Buffer::from_text("- one\n- two\n\n1. three\n2. four\n-\n``");
        assert_eq!(b.word_count(), 4);
    }

    #[test]
    fn word_motion() {
        let b = Buffer::from_text("one two three");
        assert_eq!(b.next_word(Pos::new(0, 0)), Pos::new(0, 4));
        assert_eq!(b.next_word(Pos::new(0, 4)), Pos::new(0, 8));
        assert_eq!(b.prev_word(Pos::new(0, 8)), Pos::new(0, 4));
        assert_eq!(b.prev_word(Pos::new(0, 1)), Pos::new(0, 0));
    }

    #[test]
    fn ordering() {
        assert!(Pos::new(0, 5) < Pos::new(1, 0));
        assert!(Pos::new(0, 5) < Pos::new(0, 6));
    }
}
