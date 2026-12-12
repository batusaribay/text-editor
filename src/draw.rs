use std::io::{self, Write};

use crossterm::cursor::MoveTo;
use crossterm::queue;
use crossterm::style::{Attribute, Print, SetAttribute, SetBackgroundColor, SetForegroundColor};
use crossterm::terminal::{Clear, ClearType};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Mode, PromptKind};
use crate::picker;
use crate::theme::{Style, Theme};

pub struct Painter {
    out: io::Stdout,
    style: Option<Style>,
    pos: Option<(u16, u16)>,
}

impl Painter {
    pub fn new() -> Painter {
        Painter {
            out: io::stdout(),
            style: None,
            pos: None,
        }
    }

    pub fn out(&mut self) -> &mut io::Stdout {
        &mut self.out
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    pub fn reset_state(&mut self) {
        self.style = None;
        self.pos = None;
    }

    pub fn clear(&mut self) -> io::Result<()> {
        queue!(self.out, Clear(ClearType::All))?;
        self.style = None;
        self.pos = None;
        Ok(())
    }

    fn mv(&mut self, x: u16, y: u16) -> io::Result<()> {
        if self.pos == Some((x, y)) {
            return Ok(());
        }
        queue!(self.out, MoveTo(x, y))?;
        self.pos = Some((x, y));
        Ok(())
    }

    fn set(&mut self, style: Style) -> io::Result<()> {
        if self.style == Some(style) {
            return Ok(());
        }
        self.style = Some(style);
        queue!(self.out, SetAttribute(Attribute::Reset))?;
        if let Some(fg) = style.fg {
            queue!(self.out, SetForegroundColor(fg))?;
        }
        if let Some(bg) = style.bg {
            queue!(self.out, SetBackgroundColor(bg))?;
        }
        if style.bold {
            queue!(self.out, SetAttribute(Attribute::Bold))?;
        }
        if style.dim {
            queue!(self.out, SetAttribute(Attribute::Dim))?;
        }
        if style.italic {
            queue!(self.out, SetAttribute(Attribute::Italic))?;
        }
        if style.underline {
            queue!(self.out, SetAttribute(Attribute::Underlined))?;
        }
        if style.reverse {
            queue!(self.out, SetAttribute(Attribute::Reverse))?;
        }
        Ok(())
    }

    pub fn put(&mut self, x: u16, y: u16, text: &str, style: Style) -> io::Result<u16> {
        if text.is_empty() {
            return Ok(x);
        }
        self.mv(x, y)?;
        self.set(style)?;
        queue!(self.out, Print(text))?;
        let w = UnicodeWidthStr::width(text) as u16;
        self.pos = Some((x.saturating_add(w), y));
        Ok(x.saturating_add(w))
    }

    pub fn fill(&mut self, y: u16, width: u16, style: Style) -> io::Result<()> {
        self.mv(0, y)?;
        self.set(style)?;
        queue!(self.out, Print(" ".repeat(width as usize)))?;
        self.pos = Some((width, y));
        Ok(())
    }
}

pub fn draw(app: &mut App, p: &mut Painter, w: u16, h: u16) -> io::Result<()> {
    app.prepare(w, h);
    app.caret = None;

    p.clear()?;

    let height = app.text_height;
    let sel = app.selection();
    let theme = app.theme;
    let modal = app.help
        || app.quit_confirm
        || app.prompt.is_some()
        || app.picker.is_some()
        || app.replace.is_some();

    for y in 0..height {
        let flat = app.top + y;
        if flat >= app.layout.total {
            break;
        }
        let (line, row) = app.layout.locate(flat);
        let visual = &app.layout.lines[line].rows[row];

        if app.number_width > 0 && row == 0 {
            let label = format!("{:>width$}", line + 1, width = app.number_width);
            let left = app.gutter.saturating_sub(app.number_width + 2);
            p.put(left as u16, y as u16, &label, theme.line_number)?;
        }

        let hits = app.search_hits(line);
        let mut x = app.text_left;
        let mut run = String::new();
        let mut run_style = Style::PLAIN;
        let mut run_start = x;

        for g in &visual.glyphs {
            let mut style = g.style;
            let pos = crate::buffer::Pos::new(line, g.src);
            if let Some((a, b)) = sel {
                if pos >= a && pos < b {
                    style = style.patch(theme.selection);
                }
            }
            if hits.iter().any(|(s, e)| g.src >= *s && g.src < *e) {
                style = style.patch(theme.found);
            }
            if modal {
                style.dim = true;
            }
            if style != run_style && !run.is_empty() {
                p.put(run_start, y as u16, &run, run_style)?;
                run.clear();
                run_start = x;
            }
            run_style = style;
            run.push(g.ch);
            x += g.w as u16;
        }
        if !run.is_empty() {
            p.put(run_start, y as u16, &run, run_style)?;
        }
    }

    if app.focus {
        if !app.message.is_empty() {
            draw_message(app, p, w, h)?;
        }
    } else {
        draw_bar(app, p, w, h)?;
    }

    if app.help {
        draw_help(app, p, w, h)?;
    }
    if app.quit_confirm {
        draw_quit(app, p, w, h)?;
    }
    if app.prompt.is_some() {
        draw_prompt(app, p, w, h)?;
    }
    if app.picker.is_some() {
        draw_picker(app, p, w, h)?;
    }
    if app.replace.is_some() {
        draw_replace(app, p, w, h)?;
    }

    let caret = if app.help || app.quit_confirm {
        None
    } else if app.picker.is_some() {
        picker_caret(app, w, h)
    } else if app.replace.is_some() {
        replace_caret(app, w, h)
    } else if app.prompt.is_some() {
        prompt_caret(app, w, h)
    } else {
        let (row, x) = app.layout.row_of(app.cursor.line, app.cursor.col);
        let flat = app.layout.flat_index(app.cursor.line, row);
        let sy = flat.saturating_sub(app.top);
        if sy < app.text_height {
            Some((app.text_left + x as u16, sy as u16))
        } else {
            None
        }
    };
    app.caret = caret;

    Ok(())
}

fn draw_message(app: &App, p: &mut Painter, w: u16, h: u16) -> io::Result<()> {
    // A compact chip instead of a full bar, so focus mode stays quiet.
    let y = h.saturating_sub(1);
    let text = take_width(&format!(" {} ", app.message), w as usize);
    p.put(0, y, &text, app.theme.status)?;
    Ok(())
}

fn dirty_mark(app: &App) -> &'static str {
    if app.modified { " *" } else { "" }
}

fn draw_bar(app: &App, p: &mut Painter, w: u16, h: u16) -> io::Result<()> {
    let theme = app.theme;
    let y = h.saturating_sub(1);
    p.fill(y, w, theme.status)?;

    let right = right_zone(app, w);
    let rw = UnicodeWidthStr::width(right.as_str()) as u16;
    let left_room = (w.saturating_sub(rw).saturating_sub(1)) as usize;

    let mode = match app.mode {
        Mode::Markdown => "[md]",
        Mode::Plain => "[txt]",
    };
    let mut prefix = format!(" {}", mode);
    if app.readonly {
        prefix.push_str(" ro");
    }
    if app.focus {
        prefix.push_str(" focus");
    }
    prefix.push(' ');
    let suffix = dirty_mark(app);

    let used = UnicodeWidthStr::width(prefix.as_str()) + UnicodeWidthStr::width(suffix);
    let mut message = if app.message.is_empty() {
        String::new()
    } else {
        format!("  {}", app.message)
    };
    let mut path_room = left_room.saturating_sub(used + UnicodeWidthStr::width(message.as_str()));
    if path_room < 12 && !message.is_empty() {
        message.clear();
        path_room = left_room.saturating_sub(used);
    }
    let path = if path_room > 0 {
        truncate_left(&app.path_label, path_room)
    } else {
        String::new()
    };
    let left = take_width(&format!("{prefix}{path}{suffix}{message}"), left_room);
    p.put(0, y, &left, theme.status)?;

    if rw < w {
        p.put(w.saturating_sub(rw), y, &right, theme.status)?;
    }
    Ok(())
}

fn right_zone(app: &App, w: u16) -> String {
    let pos = format!("{}:{}", app.cursor.line + 1, app.cursor.col + 1);
    let full = format!("{}  {} w  F1 help ", pos, app.words);
    let room = (w as usize) * 2 / 3;
    if UnicodeWidthStr::width(full.as_str()) <= room {
        return full;
    }
    let short = format!("{pos}  F1 help ");
    if UnicodeWidthStr::width(short.as_str()) <= room {
        return short;
    }
    "F1 help ".to_string()
}

fn prompt_size(w: u16) -> (u16, u16) {
    (w.saturating_sub(4).clamp(12, 72), 5)
}

fn box_origin(w: u16, h: u16, bw: u16, bh: u16) -> (u16, u16) {
    let x0 = w.saturating_sub(bw) / 2;
    let area = h.saturating_sub(1);
    let y0 = area.saturating_sub(bh) / 2;
    (x0, y0)
}

fn panel(p: &mut Painter, x0: u16, y0: u16, bw: u16, bh: u16, style: Style) -> io::Result<()> {
    let blank = " ".repeat(bw as usize);
    for y in y0..y0 + bh {
        p.put(x0, y, &blank, style)?;
    }
    Ok(())
}

fn input_view(text: &str, cursor: usize, room: usize) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let mut start = chars.len();
    let mut used = 0;
    while start > 0 {
        let w = UnicodeWidthChar::width(chars[start - 1]).unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        start -= 1;
    }
    let shown: String = chars[start..].iter().collect();
    (shown, cursor.saturating_sub(start))
}

fn draw_prompt(app: &App, p: &mut Painter, w: u16, h: u16) -> io::Result<()> {
    let Some(prompt) = &app.prompt else {
        return Ok(());
    };
    let theme = app.theme;
    let (bw, bh) = prompt_size(w);
    let (x0, y0) = box_origin(w, h, bw, bh);
    panel(p, x0, y0, bw, bh, theme.status)?;

    p.put(
        x0 + 1,
        y0 + 1,
        prompt_label(prompt.kind),
        theme.status_accent,
    )?;
    let room = bw.saturating_sub(2) as usize;
    let (shown, _) = input_view(&prompt.text, prompt.cursor, room);
    p.put(x0 + 1, y0 + 2, &shown, theme.status)?;
    let hint = match prompt.kind {
        PromptKind::Open => "Enter open   Esc cancel",
        PromptKind::SaveAs => "Enter save   Esc cancel",
        PromptKind::Rename => "Enter rename   Esc cancel",
        PromptKind::Find => "Enter find   Esc cancel",
    };
    p.put(x0 + 1, y0 + 3, &take_width(hint, room), theme.status)?;
    Ok(())
}

fn prompt_caret(app: &App, w: u16, h: u16) -> Option<(u16, u16)> {
    let prompt = app.prompt.as_ref()?;
    let (bw, bh) = prompt_size(w);
    let (x0, y0) = box_origin(w, h, bw, bh);
    let room = bw.saturating_sub(2) as usize;
    let (shown, cursor) = input_view(&prompt.text, prompt.cursor, room);
    let before: String = shown.chars().take(cursor).collect();
    let x = x0 + 1 + UnicodeWidthStr::width(before.as_str()) as u16;
    Some((x.min(w.saturating_sub(1)), y0 + 2))
}

fn replace_size(w: u16) -> (u16, u16) {
    (w.saturating_sub(4).clamp(24, 72), 5)
}

fn draw_replace(app: &App, p: &mut Painter, w: u16, h: u16) -> io::Result<()> {
    let Some(rep) = &app.replace else {
        return Ok(());
    };
    let theme = app.theme;
    let (bw, bh) = replace_size(w);
    let (x0, y0) = box_origin(w, h, bw, bh);
    panel(p, x0, y0, bw, bh, theme.status)?;

    let input_x = x0 + 9;
    let room = bw.saturating_sub(10) as usize;
    let fields = [("find", &rep.find), ("replace", &rep.replace)];
    for (i, (label, text)) in fields.iter().enumerate() {
        let y = y0 + 1 + i as u16;
        let style = if rep.field == i {
            theme.status_accent
        } else {
            theme.status
        };
        p.put(x0 + 1, y, &format!("{label:<7}"), style)?;
        let (shown, _) = input_view(text.as_str(), rep.cursors[i], room);
        p.put(input_x, y, &shown, theme.status)?;
    }

    let hint = "Enter next   Ctrl+A all   Tab field   Esc close";
    p.put(
        x0 + 1,
        y0 + 3,
        &take_width(hint, bw.saturating_sub(2) as usize),
        theme.status,
    )?;
    Ok(())
}

fn replace_caret(app: &App, w: u16, h: u16) -> Option<(u16, u16)> {
    let rep = app.replace.as_ref()?;
    let (bw, _bh) = replace_size(w);
    let (x0, y0) = box_origin(w, h, bw, 5);
    let room = bw.saturating_sub(10) as usize;
    let text = if rep.field == 0 {
        &rep.find
    } else {
        &rep.replace
    };
    let (shown, cursor) = input_view(text, rep.cursors[rep.field], room);
    let before: String = shown.chars().take(cursor).collect();
    let x = x0 + 9 + UnicodeWidthStr::width(before.as_str()) as u16;
    Some((x.min(x0 + bw.saturating_sub(2)), y0 + 1 + rep.field as u16))
}

fn draw_picker(app: &mut App, p: &mut Painter, w: u16, h: u16) -> io::Result<()> {
    let theme = app.theme;
    let results = app.picker.as_ref().map_or(0, |p| p.hits.len());
    let (x0, y0, bw, bh) = picker::box_of(w, h, results);
    let rows = picker::visible_rows(bh);
    if let Some(picker) = app.picker.as_mut() {
        picker.clamp_top(rows);
    }
    let Some(picker) = app.picker.as_ref() else {
        return Ok(());
    };
    panel(p, x0, y0, bw, bh, theme.status)?;

    let room = bw.saturating_sub(4) as usize;
    p.put(x0 + 1, y0 + 1, ">", theme.status_accent)?;
    let (shown, _) = input_view(&picker.query, picker.cursor, room);
    p.put(x0 + 3, y0 + 1, &shown, theme.status)?;

    if picker.hits.is_empty() {
        let note = if picker.query.is_empty() {
            "no files"
        } else {
            "no matches"
        };
        p.put(
            x0 + 1,
            y0 + 2,
            &take_width(note, bw.saturating_sub(2) as usize),
            theme.status.patch(Style {
                dim: true,
                ..Style::PLAIN
            }),
        )?;
    } else {
        let text_room = bw.saturating_sub(2) as usize;
        for i in 0..rows {
            let Some(hit) = picker.hits.get(picker.top + i) else {
                break;
            };
            let y = y0 + 2 + i as u16;
            let selected = picker.top + i == picker.selected;
            if selected {
                let blank = " ".repeat(text_room);
                p.put(x0 + 1, y, &blank, theme.picker_selected)?;
            }
            draw_picker_row(
                p,
                x0 + 1,
                y,
                text_room,
                picker.display(hit),
                &hit.indices,
                selected,
                theme,
            )?;
        }
    }

    let hint_style = theme.status.patch(Style {
        dim: true,
        ..Style::PLAIN
    });
    let toggle = if picker.all {
        "F4 hide all"
    } else {
        "F4 reveal all"
    };
    let hint = if picker.hits.is_empty() {
        format!("{toggle}   Enter open   Esc close")
    } else {
        format!("{toggle}   Enter open   Esc close   Up/Down move")
    };
    let count = if picker.hits.is_empty() {
        "0 files".to_string()
    } else {
        format!("{} / {}", picker.selected + 1, picker.hits.len())
    };
    let count_w = UnicodeWidthStr::width(count.as_str()) as u16;
    let hint_room = bw.saturating_sub(2 + count_w + 2) as usize;
    p.put(
        x0 + 1,
        y0 + bh - 1,
        &take_width(&hint, hint_room),
        hint_style,
    )?;
    if count_w + 1 < bw {
        p.put(x0 + bw - 1 - count_w, y0 + bh - 1, &count, hint_style)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_picker_row(
    p: &mut Painter,
    x: u16,
    y: u16,
    room: usize,
    display: &str,
    indices: &[usize],
    selected: bool,
    theme: Theme,
) -> io::Result<()> {
    let chars: Vec<char> = display.chars().collect();
    // Long paths lose their leading directories, never the file name.
    let mut start = chars.len();
    let mut used = 0;
    while start > 0 {
        let w = UnicodeWidthChar::width(chars[start - 1]).unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        start -= 1;
    }

    let base = if selected {
        theme.picker_selected
    } else {
        theme.status
    };
    let slash = chars.iter().rposition(|c| *c == '/');
    let mut x = x;
    let mut run = String::new();
    let mut run_style = Style::PLAIN;
    for (i, ch) in chars.iter().enumerate().skip(start) {
        let mut style = if slash.is_some_and(|s| i <= s) {
            base.patch(Style {
                dim: true,
                ..Style::PLAIN
            })
        } else {
            base.patch(Style {
                bold: true,
                ..Style::PLAIN
            })
        };
        if indices.contains(&i) {
            style = style.patch(theme.picker_match);
        }
        if style != run_style && !run.is_empty() {
            p.put(x, y, &run, run_style)?;
            x = x.saturating_add(UnicodeWidthStr::width(run.as_str()) as u16);
            run.clear();
        }
        run_style = style;
        run.push(*ch);
    }
    if !run.is_empty() {
        p.put(x, y, &run, run_style)?;
    }
    Ok(())
}

fn picker_caret(app: &App, w: u16, h: u16) -> Option<(u16, u16)> {
    let picker = app.picker.as_ref()?;
    let (x0, y0, bw, _) = picker::box_of(w, h, picker.hits.len());
    let room = bw.saturating_sub(4) as usize;
    let (shown, cursor) = input_view(&picker.query, picker.cursor, room);
    let before: String = shown.chars().take(cursor).collect();
    let x = x0 + 3 + UnicodeWidthStr::width(before.as_str()) as u16;
    Some((x.min(x0 + bw.saturating_sub(2)), y0 + 1))
}

fn draw_quit(app: &App, p: &mut Painter, w: u16, h: u16) -> io::Result<()> {
    let theme = app.theme;
    let bw = w.saturating_sub(4).clamp(16, 56);
    let bh = 4;
    let (x0, y0) = box_origin(w, h, bw, bh);
    panel(p, x0, y0, bw, bh, theme.status)?;
    p.put(
        x0 + 1,
        y0 + 1,
        &take_width("Unsaved changes", bw.saturating_sub(2) as usize),
        theme.status_accent,
    )?;
    p.put(
        x0 + 1,
        y0 + 2,
        &take_width(
            "S save   D discard   Esc cancel",
            bw.saturating_sub(2) as usize,
        ),
        theme.status,
    )?;
    Ok(())
}

fn prompt_label(kind: PromptKind) -> &'static str {
    match kind {
        PromptKind::Open => "open",
        PromptKind::SaveAs => "save as",
        PromptKind::Rename => "rename",
        PromptKind::Find => "find",
    }
}

fn take_width(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max {
            break;
        }
        used += w;
        out.push(ch);
    }
    out
}

/// Keep the tail of a string, so a long path still ends with the file name.
fn truncate_left(text: &str, max: usize) -> String {
    if UnicodeWidthStr::width(text) <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut tail: Vec<char> = Vec::new();
    let mut used = 0;
    for ch in text.chars().rev() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w + 1 > max {
            break;
        }
        used += w;
        tail.push(ch);
    }
    tail.reverse();
    format!("…{}", tail.into_iter().collect::<String>())
}

const HELP_ROWS: &[(&str, &str, &str, &str)] = &[
    ("Ctrl+Q", "quit", "Ctrl+S", "save"),
    ("Ctrl+P", "fuzzy open", "Ctrl+O", "open path"),
    ("F6", "rename file", "Ctrl+F", "find"),
    ("Ctrl+H", "replace", "F3", "find next"),
    ("Shift+F3", "find previous", "Ctrl+Z", "undo"),
    ("Ctrl+Y", "redo", "Ctrl+A", "select all"),
    ("Ctrl+C", "copy", "Ctrl+X", "cut"),
    ("Ctrl+V", "paste", "Ctrl+K", "delete line"),
    (
        "Ctrl+Backspace",
        "delete word",
        "Ctrl+Delete",
        "delete word fwd",
    ),
    ("F2 / Alt+M", "markdown on/off", "Alt+Z", "focus mode"),
    ("Arrows", "move by row", "Esc", "clear selection"),
    ("Ctrl+Left/Right", "word", "Ctrl+Up/Down", "paragraph"),
    ("Home/End", "row ends", "Ctrl+Home/End", "file ends"),
    ("PgUp/PgDn", "scroll", "", ""),
];

fn help_lines() -> Vec<String> {
    let key_w = HELP_ROWS.iter().map(|r| r.0.len()).max().unwrap_or(0);
    let action_w = HELP_ROWS.iter().map(|r| r.1.len()).max().unwrap_or(0);
    let key2_w = HELP_ROWS.iter().map(|r| r.2.len()).max().unwrap_or(0);
    let mut lines = vec!["text-editor".to_string(), String::new()];
    for (key, action, key2, action2) in HELP_ROWS {
        let mut line = format!("{:<kw$}  {:<aw$}", key, action, kw = key_w, aw = action_w);
        if !key2.is_empty() {
            line.push_str(&format!("  {:<k2w$}  {}", key2, action2, k2w = key2_w));
        }
        lines.push(line.trim_end().to_string());
    }
    lines.push(String::new());
    lines.push("Press Esc to close".to_string());
    lines
}

fn draw_help(app: &mut App, p: &mut Painter, w: u16, h: u16) -> io::Result<()> {
    let lines = help_lines();
    let content = lines
        .iter()
        .map(|line| UnicodeWidthStr::width(line.as_str()))
        .max()
        .unwrap_or(0) as u16;
    let bw = (content + 2).min(w.saturating_sub(2)).max(20);
    let bh = (lines.len() as u16 + 2).min(h.saturating_sub(1));
    let (x0, y0) = box_origin(w, h, bw, bh);
    let style = app.theme.status;
    panel(p, x0, y0, bw, bh, style)?;
    for (i, line) in lines.iter().enumerate() {
        let y = y0 + 1 + i as u16;
        if y >= y0 + bh {
            break;
        }
        let text = take_width(line, bw.saturating_sub(2) as usize);
        let line_style = if i == 0 {
            app.theme.status_accent
        } else {
            style
        };
        p.put(x0 + 1, y, &text, line_style)?;
    }
    app.caret = None;
    Ok(())
}
