use crate::layout::{Glyph, glyph};
use crate::theme::{Style, Theme};

fn push_char(out: &mut Vec<Glyph>, ch: char, src: usize, style: Style, tab: usize) {
    if ch == '\t' {
        let col: usize = out.iter().map(|g| g.w as usize).sum();
        let n = tab.max(1) - (col % tab.max(1));
        for _ in 0..n {
            out.push(glyph(' ', src, style));
        }
    } else {
        out.push(glyph(ch, src, style));
    }
}

fn push_range(
    out: &mut Vec<Glyph>,
    chars: &[char],
    from: usize,
    to: usize,
    style: Style,
    tab: usize,
) {
    for (i, &c) in chars
        .iter()
        .enumerate()
        .skip(from)
        .take(to.saturating_sub(from))
    {
        push_char(out, c, i, style, tab);
    }
}

pub fn plain(chars: &[char], tab: usize) -> Vec<Glyph> {
    let mut out = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        push_char(&mut out, c, i, Style::PLAIN, tab);
    }
    out
}

fn styled(chars: &[char], style: Style, tab: usize) -> Vec<Glyph> {
    let mut out = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        push_char(&mut out, c, i, style, tab);
    }
    out
}

pub struct MarkdownRenderer<'a> {
    theme: &'a Theme,
    tab: usize,
    cursor_line: usize,
    enabled: bool,
    fence: Option<char>,
}

impl<'a> MarkdownRenderer<'a> {
    pub fn new(theme: &'a Theme, tab: usize, cursor_line: usize, enabled: bool) -> Self {
        MarkdownRenderer {
            theme,
            tab,
            cursor_line,
            enabled,
            fence: None,
        }
    }

    pub fn line(&mut self, lineno: usize, chars: &[char]) -> Vec<Glyph> {
        if !self.enabled {
            return plain(chars, self.tab);
        }
        // Always classify, even on the cursor line, so fence state stays correct.
        let glyphs = self.markdown(chars);
        if lineno == self.cursor_line {
            return plain(chars, self.tab);
        }
        glyphs
    }

    fn markdown(&mut self, chars: &[char]) -> Vec<Glyph> {
        let t = self.theme;
        let tab = self.tab;
        let indent = chars.iter().take_while(|c| **c == ' ').count();
        let rest = &chars[indent..];

        if let Some(fc) = self.fence {
            let run = rest.iter().take_while(|c| **c == fc).count();
            let closes = run >= 3
                && rest[run..]
                    .iter()
                    .all(|c| *c == ' ' || *c == fc || *c == '\r');
            if closes {
                self.fence = None;
                return styled(chars, t.marker, tab);
            }
            return styled(chars, t.code_block, tab);
        }

        if rest.len() >= 3 && (rest[0] == '`' || rest[0] == '~') {
            let fc = rest[0];
            let run = rest.iter().take_while(|c| **c == fc).count();
            if run >= 3 {
                self.fence = Some(fc);
                return styled(chars, t.marker, tab);
            }
        }

        if is_rule(rest) {
            let mut out = Vec::with_capacity(chars.len());
            for (i, _) in chars.iter().enumerate() {
                out.push(glyph('─', i, t.rule));
            }
            return out;
        }

        if let Some(level) = heading_level(rest) {
            let style = if level == 1 { t.h1 } else { t.heading };
            let start = (indent + level + 1).min(chars.len());
            return inline(chars, start, chars.len(), style, t, tab);
        }

        if rest.first() == Some(&'>') {
            let mut out = Vec::new();
            out.push(glyph('│', indent, t.marker));
            let mut start = indent + 1;
            if start < chars.len() && chars[start] == ' ' {
                out.push(glyph(' ', start, t.quote));
                start += 1;
            }
            out.extend(inline(chars, start, chars.len(), t.quote, t, tab));
            return out;
        }

        if let Some(m) = list_marker(chars) {
            let mut out = Vec::new();
            for i in 0..m.indent {
                out.push(glyph(' ', i, Style::PLAIN));
            }
            match m.kind {
                ListKind::Bullet => {
                    out.push(glyph('•', m.marker_start, t.marker));
                    out.push(glyph(' ', m.marker_start + 1, Style::PLAIN));
                }
                ListKind::Task { checked } => {
                    // Plain ASCII boxes on purpose: the glyphs U+2610 and
                    // U+2611 are missing from common terminal fonts.
                    out.push(glyph('[', m.marker_start, t.marker));
                    let mid = if checked { 'x' } else { ' ' };
                    let mid_style = if checked { t.check } else { t.marker };
                    out.push(glyph(mid, m.marker_start + 1, mid_style));
                    out.push(glyph(']', m.marker_start + 2, t.marker));
                    out.push(glyph(' ', m.marker_start + 3, Style::PLAIN));
                }
                ListKind::Ordered => {
                    push_range(&mut out, chars, m.marker_start, m.text_start, t.marker, tab);
                }
            }
            let base = if matches!(m.kind, ListKind::Task { checked: true }) {
                t.strike
            } else {
                Style::PLAIN
            };
            out.extend(inline(
                chars,
                m.text_start.min(chars.len()),
                chars.len(),
                base,
                t,
                tab,
            ));
            return out;
        }

        if rest.contains(&'|') {
            let mut out = Vec::with_capacity(chars.len());
            for (i, &c) in chars.iter().enumerate() {
                if c == '|' {
                    out.push(glyph('|', i, t.marker));
                } else {
                    push_char(&mut out, c, i, Style::PLAIN, tab);
                }
            }
            return out;
        }

        inline(chars, 0, chars.len(), Style::PLAIN, t, tab)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKind {
    Bullet,
    Ordered,
    Task { checked: bool },
}

struct ListMarker {
    indent: usize,
    marker_start: usize,
    text_start: usize,
    kind: ListKind,
}

fn list_marker(chars: &[char]) -> Option<ListMarker> {
    let indent = chars.iter().take_while(|c| **c == ' ').count();
    let rest = &chars[indent..];
    if rest.is_empty() {
        return None;
    }

    let bullet = matches!(rest[0], '-' | '*' | '+');
    if bullet {
        if rest.len() < 2 || rest[1] != ' ' {
            return None;
        }
        // Task list: - [ ] text / - [x] text
        if rest.len() >= 5 && rest[2] == '[' && rest[4] == ']' && rest[5.min(rest.len() - 1)] == ' '
        {
            let checked = matches!(rest[3], 'x' | 'X');
            return Some(ListMarker {
                indent,
                marker_start: indent + 2,
                text_start: indent + 6,
                kind: ListKind::Task { checked },
            });
        }
        return Some(ListMarker {
            indent,
            marker_start: indent,
            text_start: indent + 2,
            kind: ListKind::Bullet,
        });
    }

    let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 9 {
        let sep = rest.get(digits).copied();
        if matches!(sep, Some('.') | Some(')')) && rest.get(digits + 1) == Some(&' ') {
            return Some(ListMarker {
                indent,
                marker_start: indent,
                text_start: indent + digits + 2,
                kind: ListKind::Ordered,
            });
        }
    }

    None
}

fn heading_level(chars: &[char]) -> Option<usize> {
    let hashes = chars.iter().take_while(|c| **c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    match chars.get(hashes) {
        None => Some(hashes),
        Some(' ') => Some(hashes),
        _ => None,
    }
}

fn is_rule(chars: &[char]) -> bool {
    let mut count = 0;
    for &c in chars {
        match c {
            '-' | '*' | '_' => count += 1,
            ' ' | '\t' => {}
            _ => return false,
        }
    }
    count >= 3
}

fn find_char(chars: &[char], from: usize, to: usize, needle: char) -> Option<usize> {
    (from..to).find(|&i| chars[i] == needle)
}

fn find_run(chars: &[char], from: usize, to: usize, needle: char, n: usize) -> Option<usize> {
    let mut i = from;
    while i + n <= to {
        if chars[i] == needle && (1..n).all(|k| chars[i + k] == needle) {
            // For a single marker refuse to match the start of a longer run.
            if n == 1 && i + 1 < to && chars[i + 1] == needle {
                i += 1;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

fn inline(
    chars: &[char],
    from: usize,
    to: usize,
    base: Style,
    t: &Theme,
    tab: usize,
) -> Vec<Glyph> {
    let mut out = Vec::with_capacity(to.saturating_sub(from));
    let mut i = from;
    while i < to {
        let c = chars[i];
        if c == '\\' && i + 1 < to && chars[i + 1].is_ascii_punctuation() {
            push_char(&mut out, chars[i + 1], i + 1, base, tab);
            i += 2;
            continue;
        }
        if c == '`' {
            if let Some(j) = find_char(chars, i + 1, to, '`') {
                push_range(&mut out, chars, i + 1, j, base.patch(t.code), tab);
                i = j + 1;
            } else {
                push_char(&mut out, c, i, base, tab);
                i += 1;
            }
            continue;
        }
        if c == '*' || c == '_' {
            let dbl = i + 1 < to && chars[i + 1] == c;
            let n = if dbl { 2 } else { 1 };
            // An opening marker cannot be followed by whitespace.
            if i + n < to && chars[i + n] != ' ' && chars[i + n] != '\t' {
                if let Some(j) = find_run(chars, i + n, to, c, n) {
                    // A closing marker cannot be preceded by whitespace.
                    if j > i + n && chars[j - 1] != ' ' && chars[j - 1] != '\t' {
                        let style = if dbl {
                            base.patch(t.bold)
                        } else {
                            base.patch(t.italic)
                        };
                        push_range(&mut out, chars, i + n, j, style, tab);
                        i = j + n;
                        continue;
                    }
                }
            }
            push_char(&mut out, c, i, base, tab);
            i += 1;
            continue;
        }
        if c == '~' && i + 1 < to && chars[i + 1] == '~' {
            if let Some(j) = find_run(chars, i + 2, to, '~', 2) {
                push_range(&mut out, chars, i + 2, j, base.patch(t.strike), tab);
                i = j + 2;
                continue;
            }
        }
        if c == '[' || (c == '!' && i + 1 < to && chars[i + 1] == '[') {
            if let Some(next) = link(&mut out, chars, i, to, base, t, tab) {
                i = next;
                continue;
            }
        }
        push_char(&mut out, c, i, base, tab);
        i += 1;
    }
    out
}

fn link(
    out: &mut Vec<Glyph>,
    chars: &[char],
    i: usize,
    to: usize,
    base: Style,
    t: &Theme,
    tab: usize,
) -> Option<usize> {
    let image = chars[i] == '!';
    let open = if image { i + 1 } else { i };
    if open >= to || chars[open] != '[' {
        return None;
    }
    let close = find_char(chars, open + 1, to, ']')?;
    if close + 1 >= to || chars[close + 1] != '(' {
        return None;
    }
    let end = find_char(chars, close + 2, to, ')')?;
    let style = if image {
        base.patch(t.image)
    } else {
        base.patch(t.link)
    };
    push_range(out, chars, open + 1, close, style, tab);
    Some(end + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(line: &str, cursor: usize, md: bool) -> String {
        let theme = Theme::default();
        let mut r = MarkdownRenderer::new(&theme, 4, cursor, md);
        let chars: Vec<char> = line.chars().collect();
        r.line(0, &chars).iter().map(|g| g.ch).collect()
    }

    #[test]
    fn plain_mode_is_verbatim() {
        assert_eq!(render("# hi **x**", 99, false), "# hi **x**");
    }

    #[test]
    fn cursor_line_is_verbatim() {
        assert_eq!(render("# hi", 0, true), "# hi");
    }

    #[test]
    fn heading_hides_hashes() {
        assert_eq!(render("## Title", 99, true), "Title");
        assert_eq!(render("# Title", 99, true), "Title");
    }

    #[test]
    fn bold_hides_markers() {
        assert_eq!(render("a **bold** b", 99, true), "a bold b");
    }

    #[test]
    fn italic_and_code() {
        assert_eq!(render("a *it* b", 99, true), "a it b");
        assert_eq!(render("a `code` b", 99, true), "a code b");
    }

    #[test]
    fn links_keep_text_only() {
        assert_eq!(render("see [docs](https://x.y)", 99, true), "see docs");
    }

    #[test]
    fn bullets_become_dots() {
        assert_eq!(render("- one", 99, true), "• one");
    }

    #[test]
    fn task_lists_become_boxes() {
        assert_eq!(render("- [ ] todo", 99, true), "[ ] todo");
        assert_eq!(render("- [x] done", 99, true), "[x] done");
    }

    #[test]
    fn ordered_lists_are_kept() {
        assert_eq!(render("12. item", 99, true), "12. item");
    }

    #[test]
    fn quotes_get_a_bar() {
        assert_eq!(render("> said", 99, true), "│ said");
    }

    #[test]
    fn rules_are_collapsed() {
        assert_eq!(render("---", 99, true), "───");
    }

    #[test]
    fn code_fences_are_raw() {
        let theme = Theme::default();
        let mut r = MarkdownRenderer::new(&theme, 4, 99, true);
        let fence: Vec<char> = "```".chars().collect();
        let code: Vec<char> = "let x = **1**;".chars().collect();
        r.line(0, &fence);
        let out: String = r.line(1, &code).iter().map(|g| g.ch).collect();
        assert_eq!(out, "let x = **1**;");
    }

    #[test]
    fn unmatched_markers_are_literal() {
        assert_eq!(render("2 * 3 * 4", 99, true), "2 * 3 * 4");
    }

    #[test]
    fn escaped_markers_are_literal() {
        assert_eq!(render(r"\*not italic\*", 99, true), "*not italic*");
    }

    #[test]
    fn source_indices_survive_hidden_markers() {
        let theme = Theme::default();
        let mut r = MarkdownRenderer::new(&theme, 4, 99, true);
        let chars: Vec<char> = "## T".chars().collect();
        let glyphs = r.line(0, &chars);
        assert_eq!(glyphs[0].src, 3);
    }
}
