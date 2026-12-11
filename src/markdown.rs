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
                // The closing fence is blank; the code color marks the block.
                return Vec::new();
            }
            return styled(chars, t.code_block, tab);
        }

        if rest.len() >= 3 && (rest[0] == '`' || rest[0] == '~') {
            let fc = rest[0];
            let run = rest.iter().take_while(|c| **c == fc).count();
            if run >= 3 {
                self.fence = Some(fc);
                // The opening fence shows its language as a quiet label.
                let mut start = indent + run;
                while start < chars.len() && chars[start].is_whitespace() {
                    start += 1;
                }
                let mut end = chars.len();
                while end > start && chars[end - 1].is_whitespace() {
                    end -= 1;
                }
                let mut out = Vec::new();
                push_range(&mut out, chars, start, end, t.marker, tab);
                return out;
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
            let end = heading_end(chars, start);
            return inline(chars, start, end, style, t, tab, 0);
        }

        if rest.first() == Some(&'>') {
            let mut out = Vec::new();
            out.push(glyph('│', indent, t.marker));
            let mut start = indent + 1;
            if start < chars.len() && chars[start] == ' ' {
                out.push(glyph(' ', start, t.quote));
                start += 1;
            }
            out.extend(inline(chars, start, chars.len(), t.quote, t, tab, 0));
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
                0,
            ));
            return out;
        }

        if rest.contains(&'|') {
            let mut out = Vec::with_capacity(chars.len());
            let mut start = 0;
            for (i, &c) in chars.iter().enumerate() {
                if c == '|' {
                    if start < i {
                        out.extend(inline(chars, start, i, Style::PLAIN, t, tab, 0));
                    }
                    out.push(glyph('|', i, t.marker));
                    start = i + 1;
                }
            }
            if start < chars.len() {
                out.extend(inline(chars, start, chars.len(), Style::PLAIN, t, tab, 0));
            }
            return out;
        }

        inline(chars, 0, chars.len(), Style::PLAIN, t, tab, 0)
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
            // For a single marker refuse to match any part of a longer run.
            if n == 1
                && ((i + 1 < to && chars[i + 1] == needle) || (i > 0 && chars[i - 1] == needle))
            {
                i += 1;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

const MAX_DEPTH: usize = 6;

fn inline(
    chars: &[char],
    from: usize,
    to: usize,
    base: Style,
    t: &Theme,
    tab: usize,
    depth: usize,
) -> Vec<Glyph> {
    let mut out = Vec::with_capacity(to.saturating_sub(from));
    if depth > MAX_DEPTH {
        push_range(&mut out, chars, from, to, base, tab);
        return out;
    }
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
            let run = chars[i..to].iter().take_while(|x| **x == c).count().min(3);
            // An underscore inside a word is literal, so x86_64 stays intact.
            let opens = c != '_' || i == from || !chars[i - 1].is_alphanumeric();
            let after = chars.get(i + run).copied().unwrap_or(' ');
            // An opening marker cannot be followed by whitespace.
            if opens && after != ' ' && after != '\t' {
                if let Some(j) = find_run(chars, i + run, to, c, run) {
                    let closes = c != '_' || j + run >= to || !chars[j + run].is_alphanumeric();
                    // A closing marker cannot be preceded by whitespace.
                    if closes && j > i + run && chars[j - 1] != ' ' && chars[j - 1] != '\t' {
                        let mut style = base;
                        if run >= 2 {
                            style = style.patch(t.bold);
                        }
                        if run == 1 || run >= 3 {
                            style = style.patch(t.italic);
                        }
                        out.extend(inline(chars, i + run, j, style, t, tab, depth + 1));
                        i = j + run;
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
                out.extend(inline(
                    chars,
                    i + 2,
                    j,
                    base.patch(t.strike),
                    t,
                    tab,
                    depth + 1,
                ));
                i = j + 2;
                continue;
            }
        }
        if c == '[' || (c == '!' && i + 1 < to && chars[i + 1] == '[') {
            if let Some(next) = link(&mut out, chars, i, to, base, t, tab, depth) {
                i = next;
                continue;
            }
        }
        push_char(&mut out, c, i, base, tab);
        i += 1;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn link(
    out: &mut Vec<Glyph>,
    chars: &[char],
    i: usize,
    to: usize,
    base: Style,
    t: &Theme,
    tab: usize,
    depth: usize,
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
    let end = find_link_end(chars, close + 2, to)?;
    let style = if image {
        base.patch(t.image)
    } else {
        base.patch(t.link)
    };
    if open + 1 < close {
        out.extend(inline(chars, open + 1, close, style, t, tab, depth + 1));
    }
    Some(end + 1)
}

/// Position of the closing parenthesis of a link destination, allowing
/// balanced pairs as in https://en.wikipedia.org/wiki/Foo_(bar).
fn find_link_end(chars: &[char], from: usize, to: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, &c) in chars.iter().enumerate().take(to).skip(from) {
        match c {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// End of an ATX heading, dropping a closing run of hashes.
fn heading_end(chars: &[char], start: usize) -> usize {
    let mut end = chars.len();
    let mut k = end;
    while k > start && chars[k - 1] == '#' {
        k -= 1;
    }
    if k < end {
        if k == start {
            return start;
        }
        if chars[k - 1] == ' ' {
            end = k - 1;
            while end > start && chars[end - 1] == ' ' {
                end -= 1;
            }
        }
    }
    end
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
    fn underscores_inside_words_stay_literal() {
        assert_eq!(
            render("linux-x86_64, windows-x86_64", 99, true),
            "linux-x86_64, windows-x86_64"
        );
        assert_eq!(render("my_file_name.md", 99, true), "my_file_name.md");
    }

    #[test]
    fn underscore_emphasis_still_works() {
        assert_eq!(render("a _word_ here", 99, true), "a word here");
        assert_eq!(render("__bold__", 99, true), "bold");
    }

    #[test]
    fn triple_emphasis_is_bold_and_italic() {
        assert_eq!(render("***both***", 99, true), "both");
    }

    #[test]
    fn emphasis_nests() {
        assert_eq!(render("**bold *italic* end**", 99, true), "bold italic end");
        assert_eq!(render("*italic **bold** end*", 99, true), "italic bold end");
    }

    #[test]
    fn heading_drops_closing_hashes() {
        assert_eq!(render("## Title ##", 99, true), "Title");
        assert_eq!(render("# Title #", 99, true), "Title");
        assert_eq!(render("## C#", 99, true), "C#");
    }

    #[test]
    fn link_text_is_parsed() {
        assert_eq!(
            render("[**bold** text](https://x.y)", 99, true),
            "bold text"
        );
    }

    #[test]
    fn link_urls_may_contain_parentheses() {
        assert_eq!(render("[wiki](https://x.y/a_(b))", 99, true), "wiki");
    }

    #[test]
    fn table_cells_keep_emphasis() {
        assert_eq!(render("| **a** | b |", 99, true), "| a | b |");
    }

    #[test]
    fn fence_opening_shows_language_label() {
        let theme = Theme::default();
        let mut r = MarkdownRenderer::new(&theme, 4, 99, true);
        let fence: Vec<char> = "```rust".chars().collect();
        let out: String = r.line(0, &fence).iter().map(|g| g.ch).collect();
        assert_eq!(out, "rust");
    }

    #[test]
    fn fence_closing_is_blank() {
        let theme = Theme::default();
        let mut r = MarkdownRenderer::new(&theme, 4, 99, true);
        let open: Vec<char> = "```".chars().collect();
        assert!(r.line(0, &open).is_empty());
        assert!(r.line(1, &open).is_empty());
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
