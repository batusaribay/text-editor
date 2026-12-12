use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::buffer::{Buffer, Pos};
use crate::config::{Config, Entry, State};
use crate::layout::{Layout, LineLayout, wrap};
use crate::markdown::{MarkdownRenderer, plain};
use crate::picker::{self, Picker};
use crate::theme::Theme;

const UNDO_LIMIT: usize = 400;
const MESSAGE_TTL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Plain,
    Markdown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PromptKind {
    Open,
    SaveAs,
    Rename,
    Find,
}

pub struct Prompt {
    pub kind: PromptKind,
    pub text: String,
    pub cursor: usize,
}

impl Prompt {
    fn new(kind: PromptKind, text: String) -> Prompt {
        let cursor = text.chars().count();
        Prompt { kind, text, cursor }
    }

    pub fn byte_index(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map_or(self.text.len(), |(i, _)| i)
    }

    fn insert(&mut self, ch: char) {
        let at = self.byte_index(self.cursor);
        self.text.insert(at, ch);
        self.cursor += 1;
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let end = self.byte_index(self.cursor);
        let start = self.byte_index(self.cursor - 1);
        self.text.replace_range(start..end, "");
        self.cursor -= 1;
    }

    fn delete(&mut self) {
        if self.cursor >= self.text.chars().count() {
            return;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.text.replace_range(start..end, "");
    }
}

pub struct Replace {
    pub find: String,
    pub replace: String,
    pub cursors: [usize; 2],
    pub field: usize,
}

impl Replace {
    fn new(find: String) -> Replace {
        let field = if find.is_empty() { 0 } else { 1 };
        let cursor = find.chars().count();
        Replace {
            find,
            replace: String::new(),
            cursors: [cursor, 0],
            field,
        }
    }

    fn insert(&mut self, ch: char) {
        let field = self.field;
        let cursor = self.cursors[field];
        let text = if field == 0 {
            &mut self.find
        } else {
            &mut self.replace
        };
        let at = byte_index(text, cursor);
        text.insert(at, ch);
        self.cursors[field] += 1;
    }

    fn backspace(&mut self) {
        let field = self.field;
        let cursor = self.cursors[field];
        if cursor == 0 {
            return;
        }
        let text = if field == 0 {
            &mut self.find
        } else {
            &mut self.replace
        };
        let end = byte_index(text, cursor);
        let start = byte_index(text, cursor - 1);
        text.replace_range(start..end, "");
        self.cursors[field] -= 1;
    }

    fn delete(&mut self) {
        let field = self.field;
        let cursor = self.cursors[field];
        let text = if field == 0 {
            &mut self.find
        } else {
            &mut self.replace
        };
        if cursor >= text.chars().count() {
            return;
        }
        let start = byte_index(text, cursor);
        let end = byte_index(text, cursor + 1);
        text.replace_range(start..end, "");
    }

    fn left(&mut self) {
        let field = self.field;
        self.cursors[field] = self.cursors[field].saturating_sub(1);
    }

    fn right(&mut self) {
        let field = self.field;
        let len = if field == 0 {
            self.find.chars().count()
        } else {
            self.replace.chars().count()
        };
        self.cursors[field] = (self.cursors[field] + 1).min(len);
    }

    fn home(&mut self) {
        self.cursors[self.field] = 0;
    }

    fn end(&mut self) {
        let field = self.field;
        let len = if field == 0 {
            self.find.chars().count()
        } else {
            self.replace.chars().count()
        };
        self.cursors[field] = len;
    }

    fn clear(&mut self) {
        let field = self.field;
        if field == 0 {
            self.find.clear();
        } else {
            self.replace.clear();
        }
        self.cursors[field] = 0;
    }

    fn switch(&mut self) {
        self.field = 1 - self.field;
    }
}

fn byte_index(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map_or(text.len(), |(i, _)| i)
}

struct Snapshot {
    lines: Vec<Vec<char>>,
    cursor: Pos,
    anchor: Option<Pos>,
}

pub struct App {
    pub buf: Buffer,
    pub path: Option<PathBuf>,
    pub cursor: Pos,
    pub anchor: Option<Pos>,
    pub goal: Option<usize>,
    pub mode: Mode,
    pub config: Config,
    pub theme: Theme,

    pub width: u16,
    pub height: u16,
    pub text_left: u16,
    pub text_width: usize,
    pub text_height: usize,
    pub gutter: usize,
    pub number_width: usize,
    pub top: usize,
    pub auto_scroll: bool,

    pub layout: Layout,
    layout_key: Option<(usize, Mode, u64)>,
    version: u64,
    revealed: Option<usize>,
    reveal_backup: Option<LineLayout>,

    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    typing: bool,

    pub prompt: Option<Prompt>,
    pub replace: Option<Replace>,
    pub picker: Option<Picker>,
    picker_root: PathBuf,
    picker_all: bool,
    pub message: String,
    message_at: Instant,
    pub search: Option<String>,
    pub modified: bool,
    pub running: bool,
    pub quit_confirm: bool,
    pub path_label: String,
    pub readonly: bool,
    pub focus: bool,
    pub help: bool,
    pub words: usize,
    dirty_words: bool,
    saved_lines: Vec<Vec<char>>,
    disk: Option<Stamp>,
    disk_notified: bool,
    pub caret: Option<(u16, u16)>,
    pub pending_raw: Option<String>,
    pub clipboard: String,
    last_edit: Instant,
    pub state: State,
}

impl App {
    pub fn new(
        path: Option<PathBuf>,
        initial: Option<String>,
        start_line: Option<usize>,
        markdown: Option<bool>,
        readonly: bool,
        line_numbers: Option<bool>,
        autosave: Option<u64>,
    ) -> io::Result<App> {
        let mut config = Config::load();
        if let Some(value) = line_numbers {
            config.line_numbers = value;
        }
        if let Some(value) = autosave {
            config.autosave = value;
        }
        let state = State::load();
        let mut buf = Buffer::new();
        let mut mode = if markdown.unwrap_or(false) {
            Mode::Markdown
        } else {
            Mode::Plain
        };
        let mut cursor = Pos::default();

        if let Some(text) = initial {
            buf = Buffer::from_text(&text);
        } else if let Some(p) = &path {
            match fs::read(p) {
                Ok(bytes) => {
                    let text = String::from_utf8(bytes).map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "file is not valid UTF-8")
                    })?;
                    buf = Buffer::from_text(&text);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            if markdown.is_none() {
                if let Some(entry) = state.get(p) {
                    mode = if entry.markdown {
                        Mode::Markdown
                    } else {
                        Mode::Plain
                    };
                    cursor = Pos::new(entry.line, entry.col);
                } else if is_markdown_path(p) {
                    mode = Mode::Markdown;
                }
            }
        }
        if let Some(line) = start_line {
            cursor = Pos::new(line.saturating_sub(1), 0);
        }
        cursor = buf.clamp(cursor);
        let words = buf.word_count();
        let saved_lines = buf.lines.clone();
        let path_label = path_label(path.as_deref());
        let disk = path.as_deref().and_then(stamp);
        let picker_root = initial_picker_root(path.as_deref());

        Ok(App {
            buf,
            path,
            cursor,
            anchor: None,
            goal: None,
            mode,
            config,
            theme: Theme::default(),
            width: 0,
            height: 0,
            text_left: 0,
            text_width: 80,
            text_height: 1,
            gutter: 0,
            number_width: 0,
            top: 0,
            auto_scroll: true,
            layout: Layout::default(),
            layout_key: None,
            version: 0,
            revealed: None,
            reveal_backup: None,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
            prompt: None,
            replace: None,
            picker: None,
            picker_root,
            picker_all: false,
            message: String::new(),
            message_at: Instant::now(),
            search: None,
            modified: false,
            running: true,
            quit_confirm: false,
            path_label,
            readonly,
            focus: false,
            help: false,
            words,
            dirty_words: false,
            saved_lines,
            disk,
            disk_notified: false,
            caret: None,
            pending_raw: None,
            clipboard: String::new(),
            last_edit: Instant::now(),
            state,
        })
    }

    pub fn prepare(&mut self, w: u16, h: u16) {
        self.width = w;
        self.height = h;
        self.text_height = (h as usize).saturating_sub(1).max(1);
        let digits = if self.config.line_numbers && !self.focus {
            self.buf.lines.len().to_string().len()
        } else {
            0
        };
        self.number_width = digits;
        self.gutter = if digits > 0 { digits + 3 } else { 1 };
        let avail = (w as usize).saturating_sub(self.gutter).max(1);
        let tw = if self.focus { 80.min(avail) } else { avail };
        self.text_width = tw.max(1);
        self.text_left = (self.gutter + (avail - self.text_width) / 2) as u16;

        self.ensure_layout();
        self.apply_reveal();

        if self.auto_scroll {
            let (row, _) = self.layout.row_of(self.cursor.line, self.cursor.col);
            let flat = self.layout.flat_index(self.cursor.line, row);
            let margin = if self.text_height > 4 { 1 } else { 0 };
            if flat < self.top + margin {
                self.top = flat.saturating_sub(margin);
            }
            if flat + margin >= self.top + self.text_height {
                self.top = (flat + margin + 1).saturating_sub(self.text_height);
            }
        }
        let max_top = self.layout.total.saturating_sub(self.text_height);
        self.top = self.top.min(max_top);
    }

    fn ensure_layout(&mut self) {
        let key = (self.text_width, self.mode, self.version);
        if self.layout_key == Some(key) {
            return;
        }
        self.rebuild();
        self.layout_key = Some(key);
    }

    fn invalidate(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.layout_key = None;
        self.revealed = None;
        self.reveal_backup = None;
    }

    /// Show the source of the cursor line, so editing markdown is never
    /// ambiguous. Only that one line is re-rendered, the rest stay cached.
    fn apply_reveal(&mut self) {
        let target = self.cursor.line;
        if self.revealed == Some(target) {
            return;
        }
        if let Some(old) = self.revealed {
            if let Some(backup) = self.reveal_backup.take() {
                if old < self.layout.lines.len() {
                    self.layout.lines[old] = backup;
                }
            }
        }
        if target >= self.layout.lines.len() {
            return;
        }
        let glyphs = plain(&self.buf.lines[target], self.config.tab_width);
        let rows = wrap(&glyphs, self.layout.width);
        let backup = std::mem::replace(&mut self.layout.lines[target], LineLayout { rows });
        self.reveal_backup = Some(backup);
        self.revealed = Some(target);
        self.layout.recompute();
    }

    fn rebuild(&mut self) {
        let theme = self.theme;
        let width = self.text_width.max(1);
        let enabled = self.mode == Mode::Markdown;
        let mut md = MarkdownRenderer::new(&theme, self.config.tab_width, usize::MAX, enabled);
        let lines = &self.buf.lines;
        self.layout = Layout::build(lines, width, |i, chars| md.line(i, chars));
        if self.dirty_words {
            self.words = self.buf.word_count();
            self.dirty_words = false;
        }
    }

    pub fn selection(&self) -> Option<(Pos, Pos)> {
        let anchor = self.anchor?;
        Some(if anchor <= self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        })
    }

    fn set_pos(&mut self, pos: Pos, extend: bool) {
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = self.buf.clamp(pos);
        self.typing = false;
        self.auto_scroll = true;
    }

    fn snapshot(&mut self) {
        self.undo.push(Snapshot {
            lines: self.buf.lines.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// One snapshot for a single edit action.
    fn begin_edit(&mut self) {
        self.snapshot();
        self.typing = false;
        self.invalidate();
    }

    /// A run of typed characters is one undo step, so only the first pick
    /// character of the run takes a snapshot.
    fn begin_typing(&mut self) {
        if !self.typing || self.undo.is_empty() {
            self.snapshot();
        }
        self.typing = true;
        self.invalidate();
    }

    fn flash(&mut self, message: impl Into<String>) {
        self.message = message.into();
        self.message_at = Instant::now();
    }

    /// Recompute the dirty flag against the last saved content, so typing
    /// something and deleting it again leaves the buffer clean.
    fn touched(&mut self) {
        self.dirty_words = true;
        self.modified = self.buf.lines != self.saved_lines;
        self.last_edit = Instant::now();
    }

    fn mark_saved(&mut self) {
        self.saved_lines = self.buf.lines.clone();
        self.modified = false;
        self.dirty_words = true;
    }

    fn refuse_readonly(&mut self) -> bool {
        if self.readonly {
            self.flash("read-only");
            return true;
        }
        false
    }

    fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            self.cursor = self.buf.delete_range(a, b);
            self.anchor = None;
            true
        } else {
            false
        }
    }

    pub fn insert_char(&mut self, ch: char) {
        if self.refuse_readonly() {
            return;
        }
        self.begin_typing();
        self.delete_selection();
        self.buf.insert(self.cursor, ch);
        self.cursor.col += 1;
        self.touched();
    }

    pub fn insert_str(&mut self, text: &str) {
        if self.refuse_readonly() {
            return;
        }
        self.begin_edit();
        self.delete_selection();
        for ch in text.chars() {
            if ch == '\r' {
                continue;
            }
            if ch == '\n' {
                self.cursor = self.buf.split(self.cursor);
            } else {
                self.buf.insert(self.cursor, ch);
                self.cursor.col += 1;
            }
        }
        self.touched();
    }

    pub fn newline(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        self.begin_edit();
        self.delete_selection();
        let prefix = if self.mode == Mode::Markdown {
            list_prefix(&self.buf.lines[self.cursor.line][..self.cursor.col])
        } else {
            None
        };
        match prefix {
            Some((text_start, _)) if self.rest_is_blank(text_start) => {
                self.buf.lines[self.cursor.line].drain(0..text_start);
                self.cursor.col = 0;
            }
            Some((_, next)) => {
                self.cursor = self.buf.split(self.cursor);
                for ch in next.chars() {
                    let col = self.cursor.col;
                    self.buf.insert(Pos::new(self.cursor.line, col), ch);
                    self.cursor.col += 1;
                }
            }
            None => {
                self.cursor = self.buf.split(self.cursor);
            }
        }
        self.touched();
    }

    fn rest_is_blank(&self, from: usize) -> bool {
        self.buf.lines[self.cursor.line]
            .get(from..)
            .map(|s| s.iter().all(|c| c.is_whitespace()))
            .unwrap_or(true)
    }

    pub fn backspace(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        if self.selection().is_none() && self.cursor.col == 0 && self.cursor.line == 0 {
            return;
        }
        self.begin_edit();
        if !self.delete_selection() {
            self.cursor = self.buf.delete_back(self.cursor);
        }
        self.touched();
    }

    pub fn delete_forward(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        let at_end = self.cursor.col >= self.buf.len(self.cursor.line)
            && self.cursor.line + 1 >= self.buf.lines.len();
        if self.selection().is_none() && at_end {
            return;
        }
        self.begin_edit();
        if !self.delete_selection() {
            self.cursor = self.buf.delete_forward(self.cursor);
        }
        self.touched();
    }

    pub fn delete_line(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        let (start, end) = match self.selection() {
            Some((a, b)) => {
                // A selection that ends at the start of a line does not touch
                // that line, so leave it alone.
                let end = if b.line > a.line && b.col == 0 {
                    b.line - 1
                } else {
                    b.line
                };
                (a.line, end)
            }
            None => (self.cursor.line, self.cursor.line),
        };
        self.begin_edit();
        self.cursor = self.buf.delete_lines(start, end);
        self.anchor = None;
        self.touched();
    }

    pub fn delete_word_back(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        if self.selection().is_some() {
            self.begin_edit();
            self.delete_selection();
            self.touched();
            return;
        }
        let from = self.buf.prev_word(self.cursor);
        if from == self.cursor {
            return;
        }
        self.begin_edit();
        self.cursor = self.buf.delete_range(from, self.cursor);
        self.anchor = None;
        self.touched();
    }

    pub fn delete_word_forward(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        if self.selection().is_some() {
            self.begin_edit();
            self.delete_selection();
            self.touched();
            return;
        }
        let to = self.buf.next_word(self.cursor);
        if to == self.cursor {
            return;
        }
        self.begin_edit();
        self.cursor = self.buf.delete_range(self.cursor, to);
        self.anchor = None;
        self.touched();
    }

    fn visual_col(&self) -> usize {
        self.layout.row_of(self.cursor.line, self.cursor.col).1
    }

    pub fn tab(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        let tab = self.config.tab_width;
        let col = self.visual_col();
        let n = tab - (col % tab);
        for _ in 0..n {
            self.insert_char(' ');
        }
    }

    pub fn outdent(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        let tab = self.config.tab_width;
        if self.cursor.col == 0 {
            return;
        }
        self.begin_edit();
        let line = &mut self.buf.lines[self.cursor.line];
        let mut removed = 0;
        while removed < tab && self.cursor.col > 0 && line[self.cursor.col - 1] == ' ' {
            line.remove(self.cursor.col - 1);
            self.cursor.col -= 1;
            removed += 1;
        }
        self.touched();
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(Snapshot {
                lines: self.buf.lines.clone(),
                cursor: self.cursor,
                anchor: self.anchor,
            });
            self.buf.lines = s.lines;
            self.cursor = self.buf.clamp(s.cursor);
            self.anchor = s.anchor;
            self.typing = false;
            self.touched();
            self.invalidate();
        } else {
            self.flash("nothing to undo");
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(Snapshot {
                lines: self.buf.lines.clone(),
                cursor: self.cursor,
                anchor: self.anchor,
            });
            self.buf.lines = s.lines;
            self.cursor = self.buf.clamp(s.cursor);
            self.anchor = s.anchor;
            self.typing = false;
            self.touched();
            self.invalidate();
        } else {
            self.flash("nothing to redo");
        }
    }

    // Movement -------------------------------------------------------------

    fn current_flat(&self) -> usize {
        let (row, _) = self.layout.row_of(self.cursor.line, self.cursor.col);
        self.layout.flat_index(self.cursor.line, row)
    }

    fn vertical(&mut self, delta: isize, extend: bool) {
        let flat = self.current_flat() as isize + delta;
        if flat < 0 || flat as usize >= self.layout.total {
            return;
        }
        let want = self.goal.unwrap_or_else(|| self.visual_col());
        let (line, row) = self.layout.locate(flat as usize);
        let col = self.layout.col_at(line, row, want);
        self.set_pos(Pos::new(line, col), extend);
        self.goal = Some(want);
    }

    fn row_start(&mut self, extend: bool) {
        let (row, _) = self.layout.row_of(self.cursor.line, self.cursor.col);
        let col = self.layout.lines[self.cursor.line].rows[row].start;
        self.set_pos(Pos::new(self.cursor.line, col), extend);
        self.goal = None;
    }

    fn row_end(&mut self, extend: bool) {
        let (row, _) = self.layout.row_of(self.cursor.line, self.cursor.col);
        let col = self.layout.lines[self.cursor.line].rows[row].trim_end();
        self.set_pos(Pos::new(self.cursor.line, col), extend);
        self.goal = None;
    }

    fn left(&mut self, extend: bool) {
        let pos = Pos::new(self.cursor.line, self.cursor.col.saturating_sub(1));
        self.set_pos(pos, extend);
        self.goal = None;
    }

    fn right(&mut self, extend: bool) {
        let end = self.buf.len(self.cursor.line);
        let pos = Pos::new(self.cursor.line, (self.cursor.col + 1).min(end));
        self.set_pos(pos, extend);
        self.goal = None;
    }

    fn paragraph(&mut self, down: bool, extend: bool) {
        let n = self.buf.lines.len();
        let blank = |i: usize| self.buf.lines[i].iter().all(|c| c.is_whitespace());
        let mut line = self.cursor.line;
        if down {
            // First line of the next block.
            while line < n && !blank(line) {
                line += 1;
            }
            while line < n && blank(line) {
                line += 1;
            }
            if line >= n {
                line = n - 1;
            }
        } else {
            // Start of the current block, then the start of the previous one.
            while line > 0 && !blank(line - 1) {
                line -= 1;
            }
            if line == self.cursor.line && self.cursor.col == 0 {
                while line > 0 && blank(line - 1) {
                    line -= 1;
                }
                while line > 0 && !blank(line - 1) {
                    line -= 1;
                }
            }
        }
        self.set_pos(Pos::new(line, 0), extend);
        self.goal = None;
    }

    fn select_all(&mut self) {
        self.anchor = Some(Pos::default());
        self.cursor = self.buf.last_pos();
        self.auto_scroll = true;
    }

    // Clipboard ------------------------------------------------------------

    pub fn copy(&mut self) {
        if let Some((a, b)) = self.selection() {
            let text = self.buf.slice(a, b);
            if !text.is_empty() {
                self.pending_raw = Some(osc52(&text));
                self.clipboard = text;
                self.flash("copied");
            }
        } else {
            self.flash("nothing selected, Ctrl+Q quits");
        }
    }

    pub fn cut(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        if let Some((a, b)) = self.selection() {
            let text = self.buf.slice(a, b);
            if text.is_empty() {
                return;
            }
            self.pending_raw = Some(osc52(&text));
            self.clipboard = text;
            self.begin_edit();
            self.cursor = self.buf.delete_range(a, b);
            self.anchor = None;
            self.touched();
            self.flash("cut");
        } else {
            self.flash("nothing selected");
        }
    }

    pub fn paste_clipboard(&mut self) {
        if self.clipboard.is_empty() {
            self.flash("clipboard is empty");
            return;
        }
        let text = self.clipboard.clone();
        self.insert_str(&text);
    }

    // Files ----------------------------------------------------------------

    pub fn save(&mut self) {
        if self.readonly {
            self.flash("read-only");
            return;
        }
        let Some(path) = self.path.clone() else {
            self.prompt = Some(Prompt::new(PromptKind::SaveAs, String::new()));
            return;
        };
        match fs::write(&path, self.buf.file_text()) {
            Ok(_) => {
                self.mark_saved();
                self.disk = stamp(&path);
                self.disk_notified = false;
                self.flash("saved");
                self.remember();
                self.state.save();
            }
            Err(e) => self.flash(format!("save failed: {e}")),
        }
    }

    fn save_as(&mut self, raw: &str) {
        let path = expand_path(raw);
        if path.as_os_str().is_empty() {
            return;
        }
        if self.readonly {
            self.flash("read-only");
            return;
        }
        match fs::write(&path, self.buf.file_text()) {
            Ok(_) => {
                self.path = Some(path);
                self.path_label = path_label(self.path.as_deref());
                self.mark_saved();
                self.disk = self.path.as_deref().and_then(stamp);
                self.disk_notified = false;
                self.flash("saved");
                self.remember();
                self.state.save();
            }
            Err(e) => self.flash(format!("save failed: {e}")),
        }
    }

    pub fn rename_prompt(&mut self) {
        if self.readonly {
            self.flash("read-only");
            return;
        }
        let Some(path) = &self.path else {
            self.prompt = Some(Prompt::new(PromptKind::SaveAs, String::new()));
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        self.prompt = Some(Prompt::new(PromptKind::Rename, name));
    }

    fn rename(&mut self, raw: &str) {
        if self.readonly {
            self.flash("read-only");
            return;
        }
        let Some(old) = self.path.clone() else {
            self.prompt = Some(Prompt::new(PromptKind::SaveAs, String::new()));
            return;
        };
        let raw = raw.trim();
        if raw.is_empty() {
            return;
        }
        let typed = expand_path(raw);
        let parent = old.parent().unwrap_or_else(|| Path::new("."));
        let new = if typed.is_absolute() {
            typed
        } else {
            parent.join(typed)
        };
        let same = match (fs::canonicalize(&new), fs::canonicalize(&old)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if same {
            if self.modified {
                self.save();
            } else {
                self.flash("same name");
            }
            return;
        }
        if new.exists() {
            self.flash("file exists");
            return;
        }
        match fs::write(&new, self.buf.file_text()) {
            Ok(_) => {
                let removed = match fs::remove_file(&old) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e),
                };
                self.state.remove(&old);
                self.path = Some(new.clone());
                self.path_label = path_label(self.path.as_deref());
                let abs = fs::canonicalize(&new).unwrap_or_else(|_| new.clone());
                if !abs.starts_with(&self.picker_root) {
                    if let Some(parent) = abs.parent() {
                        self.picker_root = parent.to_path_buf();
                    }
                }
                self.mark_saved();
                self.disk = stamp(&new);
                self.disk_notified = false;
                self.remember();
                match removed {
                    Ok(()) => self.flash("renamed"),
                    Err(e) => self.flash(format!("renamed, but could not remove old file: {e}")),
                }
            }
            Err(e) => self.flash(format!("rename failed: {e}")),
        }
    }

    fn open_file(&mut self, raw: &str) {
        let path = expand_path(raw);
        if path.as_os_str().is_empty() {
            return;
        }
        self.load_path(&path);
    }

    /// Load a path from the open prompt or the fuzzy picker.
    fn load_path(&mut self, path: &Path) -> bool {
        if self.modified {
            self.flash("unsaved changes, save first");
            return false;
        }
        match fs::read(path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => {
                    // Keep the old file's cursor and mode before moving on.
                    self.remember();
                    self.buf = Buffer::from_text(&text);
                    self.path = Some(path.to_path_buf());
                    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                    if !abs.starts_with(&self.picker_root) {
                        if let Some(parent) = abs.parent() {
                            self.picker_root = parent.to_path_buf();
                        }
                    }
                    self.path_label = path_label(self.path.as_deref());
                    self.cursor = Pos::default();
                    self.anchor = None;
                    self.undo.clear();
                    self.redo.clear();
                    self.mark_saved();
                    self.disk = stamp(path);
                    self.disk_notified = false;
                    self.top = 0;
                    self.invalidate();
                    if let Some(entry) = self.state.get(path) {
                        self.mode = if entry.markdown {
                            Mode::Markdown
                        } else {
                            Mode::Plain
                        };
                        self.cursor = self.buf.clamp(Pos::new(entry.line, entry.col));
                    } else {
                        self.mode = if is_markdown_path(path) {
                            Mode::Markdown
                        } else {
                            Mode::Plain
                        };
                    }
                    self.flash(format!("opened {}", path.display()));
                    self.invalidate();
                    true
                }
                Err(_) => {
                    self.flash("file is not valid UTF-8");
                    false
                }
            },
            Err(e) => {
                self.flash(format!("open failed: {e}"));
                false
            }
        }
    }

    fn remember(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.state.put(Entry {
            path,
            line: self.cursor.line,
            col: self.cursor.col,
            markdown: self.mode == Mode::Markdown,
        });
    }

    pub fn quit(&mut self) {
        self.message.clear();
        if self.modified {
            self.quit_confirm = true;
            return;
        }
        self.finish();
    }

    fn finish(&mut self) {
        if self.path.is_some() {
            self.remember();
            self.state.save();
        }
        self.running = false;
    }

    fn quit_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Char('s') | KeyCode::Enter => {
                self.quit_confirm = false;
                if self.path.is_some() {
                    self.save();
                    if !self.modified {
                        self.finish();
                    }
                } else {
                    self.prompt = Some(Prompt::new(PromptKind::SaveAs, String::new()));
                }
            }
            KeyCode::Char('d') => {
                self.quit_confirm = false;
                self.finish();
            }
            KeyCode::Esc => self.quit_confirm = false,
            _ => {}
        }
    }

    pub fn toggle_mode(&mut self) {
        self.mode = match self.mode {
            Mode::Plain => Mode::Markdown,
            Mode::Markdown => Mode::Plain,
        };
        self.invalidate();
        self.remember();
        self.state.save();
        let message = match self.mode {
            Mode::Markdown => "markdown rendering on",
            Mode::Plain => "markdown rendering off",
        };
        self.flash(message);
    }

    // Search ---------------------------------------------------------------

    pub fn find_prompt(&mut self) {
        let text = self.search.clone().unwrap_or_default();
        self.prompt = Some(Prompt::new(PromptKind::Find, text));
    }

    pub fn find(&mut self, forward: bool) {
        let Some(query) = self.search.clone().filter(|q| !q.is_empty()) else {
            self.find_prompt();
            return;
        };
        let pat: Vec<char> = query.chars().collect();
        let mut hits: Vec<(usize, usize)> = Vec::new();
        for (li, line) in self.buf.lines.iter().enumerate() {
            for start in find_in_line(line, &pat) {
                hits.push((li, start));
            }
        }
        if hits.is_empty() {
            self.flash(format!("not found: {query}"));
            return;
        }
        let cursor = (self.cursor.line, self.cursor.col);
        let next = if forward {
            hits.iter().find(|h| **h > cursor).or_else(|| hits.first())
        } else {
            hits.iter()
                .rev()
                .find(|h| **h < cursor)
                .or_else(|| hits.last())
        };
        if let Some(&(line, col)) = next {
            self.set_pos(Pos::new(line, col), false);
            self.flash(format!("{} matches", hits.len()));
        }
    }

    pub fn replace_prompt(&mut self) {
        if self.readonly {
            self.flash("read-only");
            return;
        }
        let mut find = self.search.clone().unwrap_or_default();
        if let Some((a, b)) = self.selection() {
            if a.line == b.line {
                let text = self.buf.slice(a, b);
                if !text.is_empty() {
                    find = text;
                    self.cursor = a;
                    self.anchor = None;
                }
            }
        }
        self.search = if find.is_empty() {
            None
        } else {
            Some(find.clone())
        };
        self.replace = Some(Replace::new(find));
    }

    fn replace_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        match k.code {
            KeyCode::Esc => {
                self.sync_replace_search();
                self.replace = None;
            }
            KeyCode::Enter => self.replace_next(),
            KeyCode::Tab | KeyCode::BackTab => {
                if let Some(r) = self.replace.as_mut() {
                    r.switch();
                }
            }
            KeyCode::Char('a') if ctrl => self.replace_all(),
            _ => {
                let Some(r) = self.replace.as_mut() else {
                    return;
                };
                match k.code {
                    KeyCode::Char('u') if ctrl => r.clear(),
                    KeyCode::Backspace => r.backspace(),
                    KeyCode::Delete => r.delete(),
                    KeyCode::Left => r.left(),
                    KeyCode::Right => r.right(),
                    KeyCode::Home => r.home(),
                    KeyCode::End => r.end(),
                    KeyCode::Char(c) if !ctrl && !alt => r.insert(c),
                    _ => {}
                }
                self.sync_replace_search();
            }
        }
    }

    fn sync_replace_search(&mut self) {
        if let Some(r) = &self.replace {
            if r.field == 0 {
                self.search = if r.find.is_empty() {
                    None
                } else {
                    Some(r.find.clone())
                };
            }
        }
    }

    fn next_match(&self, pat: &[char]) -> Option<(usize, usize, usize)> {
        let mut line = self.cursor.line;
        let mut from = self.cursor.col;
        while line < self.buf.lines.len() {
            if let Some(start) = find_from(&self.buf.lines[line], pat, from) {
                return Some((line, start, start + pat.len()));
            }
            line += 1;
            from = 0;
        }
        None
    }

    fn replace_next(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        let Some(r) = self.replace.as_ref() else {
            return;
        };
        if r.find.is_empty() {
            self.flash("nothing to find");
            return;
        }
        let pat: Vec<char> = r.find.chars().collect();
        let rep: Vec<char> = r.replace.chars().collect();
        let Some((line, start, end)) = self.next_match(&pat) else {
            self.flash("no more matches");
            return;
        };
        self.begin_edit();
        self.buf.lines[line].splice(start..end, rep.iter().copied());
        self.cursor = Pos::new(line, start + rep.len());
        self.anchor = None;
        self.touched();
        self.flash("replaced");
    }

    fn replace_all(&mut self) {
        if self.refuse_readonly() {
            return;
        }
        let Some(r) = self.replace.as_ref() else {
            return;
        };
        if r.find.is_empty() {
            self.flash("nothing to find");
            return;
        }
        let pat: Vec<char> = r.find.chars().collect();
        let rep: Vec<char> = r.replace.chars().collect();
        let mut lines = Vec::with_capacity(self.buf.lines.len());
        let mut total = 0;
        for line in &self.buf.lines {
            let (new, count) = replace_in_line(line, &pat, &rep);
            total += count;
            lines.push(new);
        }
        if total == 0 {
            self.flash("no matches");
            return;
        }
        self.begin_edit();
        self.buf.lines = lines;
        self.cursor = self.buf.clamp(self.cursor);
        self.anchor = None;
        self.touched();
        self.flash(format!("{total} replaced"));
    }

    pub fn search_hits(&self, line: usize) -> Vec<(usize, usize)> {
        let Some(query) = &self.search else {
            return Vec::new();
        };
        if query.is_empty() {
            return Vec::new();
        }
        let pat: Vec<char> = query.chars().collect();
        let Some(chars) = self.buf.lines.get(line) else {
            return Vec::new();
        };
        find_in_line(chars, &pat)
            .into_iter()
            .map(|start| (start, start + pat.len()))
            .collect()
    }

    // Fuzzy finder ---------------------------------------------------------

    pub fn open_picker(&mut self) {
        self.picker = Some(Picker::new(
            self.picker_root.clone(),
            self.picker_all,
            self.config.ignore.clone(),
        ));
    }

    fn picker_accept(&mut self) {
        let Some(path) = self
            .picker
            .as_ref()
            .and_then(Picker::selected_path)
            .map(Path::to_path_buf)
        else {
            self.flash("no matches");
            return;
        };
        if self.load_path(&path) {
            self.picker = None;
        }
    }

    fn picker_move(&mut self, delta: isize) {
        let results = self.picker.as_ref().map_or(0, |p| p.hits.len());
        let rows = picker::visible_rows(picker::box_of(self.width, self.height, results).3);
        if let Some(p) = self.picker.as_mut() {
            p.move_by(delta, rows);
        }
    }

    fn picker_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let results = self.picker.as_ref().map_or(0, |p| p.hits.len());
        let rows =
            picker::visible_rows(picker::box_of(self.width, self.height, results).3) as isize;
        match k.code {
            KeyCode::Esc => self.picker = None,
            KeyCode::Enter => self.picker_accept(),
            KeyCode::F(4) => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.toggle_all();
                    self.picker_all = picker.all;
                }
            }
            KeyCode::Up => self.picker_move(-1),
            KeyCode::Down => self.picker_move(1),
            KeyCode::PageUp => self.picker_move(-rows),
            KeyCode::PageDown => self.picker_move(rows),
            KeyCode::Char('p') if ctrl => self.picker_move(-1),
            KeyCode::Char('n') if ctrl => self.picker_move(1),
            KeyCode::Char('u') if ctrl => {
                if let Some(p) = self.picker.as_mut() {
                    p.clear();
                }
            }
            _ => {
                let Some(picker) = self.picker.as_mut() else {
                    return;
                };
                match k.code {
                    KeyCode::Backspace => picker.backspace(),
                    KeyCode::Delete => picker.delete(),
                    KeyCode::Left => picker.left(),
                    KeyCode::Right => picker.right(),
                    KeyCode::Home => picker.home(),
                    KeyCode::End => picker.end(),
                    KeyCode::Char(c) if !ctrl && !alt => picker.insert(c),
                    _ => {}
                }
            }
        }
    }

    fn picker_mouse(&mut self, m: MouseEvent) {
        let results = self.picker.as_ref().map_or(0, |p| p.hits.len());
        let (x0, y0, bw, bh) = picker::box_of(self.width, self.height, results);
        let inside =
            m.column >= x0 && m.column < x0 + bw && m.row >= y0 && m.row < y0.saturating_add(bh);
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if !inside || m.row < y0 + 2 || m.row >= y0 + bh - 1 {
                    return;
                }
                let index = (m.row - (y0 + 2)) as usize;
                if let Some(picker) = self.picker.as_mut() {
                    let hit = picker.top + index;
                    if hit < picker.hits.len() {
                        picker.selected = hit;
                    } else {
                        return;
                    }
                }
                self.picker_accept();
            }
            MouseEventKind::ScrollDown if inside => self.picker_move(3),
            MouseEventKind::ScrollUp if inside => self.picker_move(-3),
            _ => {}
        }
    }

    // Prompt ---------------------------------------------------------------

    fn prompt_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => {
                self.prompt = None;
                return;
            }
            KeyCode::Enter => {
                let Some(prompt) = self.prompt.take() else {
                    return;
                };
                match prompt.kind {
                    PromptKind::Open => self.open_file(&prompt.text),
                    PromptKind::SaveAs => self.save_as(&prompt.text),
                    PromptKind::Rename => self.rename(&prompt.text),
                    PromptKind::Find => {
                        self.search = Some(prompt.text);
                        self.find(true);
                    }
                }
                return;
            }
            _ => {}
        }

        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        match k.code {
            KeyCode::Backspace => prompt.backspace(),
            KeyCode::Delete => prompt.delete(),
            KeyCode::Left => prompt.cursor = prompt.cursor.saturating_sub(1),
            KeyCode::Right => {
                if prompt.cursor < prompt.text.chars().count() {
                    prompt.cursor += 1;
                }
            }
            KeyCode::Home => prompt.cursor = 0,
            KeyCode::End => prompt.cursor = prompt.text.chars().count(),
            KeyCode::Char('u') if ctrl => {
                prompt.text.clear();
                prompt.cursor = 0;
            }
            KeyCode::Char(c) if !ctrl => prompt.insert(c),
            _ => {}
        }
    }

    // Events ---------------------------------------------------------------

    pub fn on_key(&mut self, k: KeyEvent) {
        if self.help {
            if matches!(k.code, KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('q')) {
                self.help = false;
            }
            return;
        }
        if self.quit_confirm {
            self.quit_key(k);
            return;
        }
        if self.replace.is_some() {
            self.message.clear();
            self.replace_key(k);
            return;
        }
        if self.prompt.is_some() {
            self.message.clear();
            self.prompt_key(k);
            return;
        }
        if self.picker.is_some() {
            self.message.clear();
            self.picker_key(k);
            return;
        }
        self.message.clear();

        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let alt = k.modifiers.contains(KeyModifiers::ALT);

        match k.code {
            KeyCode::Char('q') if ctrl => self.quit(),
            KeyCode::Char('s') if ctrl => self.save(),
            KeyCode::Char('p') if ctrl => self.open_picker(),
            KeyCode::Char('o') if ctrl => {
                let start = self
                    .path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.prompt = Some(Prompt::new(PromptKind::Open, start));
            }
            KeyCode::Char('f') if ctrl => self.find_prompt(),
            KeyCode::Char('h') if ctrl => self.replace_prompt(),
            KeyCode::Char('z') if ctrl => {
                if shift {
                    self.redo();
                } else {
                    self.undo();
                }
            }
            KeyCode::Char('y') if ctrl => self.redo(),
            KeyCode::Char('a') if ctrl => self.select_all(),
            KeyCode::Char('c') if ctrl => self.copy(),
            KeyCode::Char('x') if ctrl => self.cut(),
            KeyCode::Char('v') if ctrl => self.paste_clipboard(),
            KeyCode::Char('m') if alt => self.toggle_mode(),
            KeyCode::Char('z') if alt => {
                self.focus = !self.focus;
                self.invalidate();
            }
            KeyCode::F(1) => self.help = true,
            KeyCode::F(2) => self.toggle_mode(),
            KeyCode::F(3) => self.find(!shift),
            KeyCode::F(6) => self.rename_prompt(),
            KeyCode::Esc => {
                self.anchor = None;
                self.goal = None;
            }
            KeyCode::Enter => self.newline(),
            KeyCode::Tab => self.tab(),
            KeyCode::BackTab => self.outdent(),
            KeyCode::Char('k') if ctrl => self.delete_line(),
            KeyCode::Backspace if ctrl || alt => self.delete_word_back(),
            KeyCode::Delete if ctrl || alt => self.delete_word_forward(),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete_forward(),
            KeyCode::Left if ctrl => {
                let pos = self.buf.prev_word(self.cursor);
                self.set_pos(pos, shift);
                self.goal = None;
            }
            KeyCode::Right if ctrl => {
                let pos = self.buf.next_word(self.cursor);
                self.set_pos(pos, shift);
                self.goal = None;
            }
            KeyCode::Left => self.left(shift),
            KeyCode::Right => self.right(shift),
            KeyCode::Up if ctrl => self.paragraph(false, shift),
            KeyCode::Down if ctrl => self.paragraph(true, shift),
            KeyCode::Up => self.vertical(-1, shift),
            KeyCode::Down => self.vertical(1, shift),
            KeyCode::PageUp => {
                let n = self.text_height.saturating_sub(1).max(1) as isize;
                self.vertical(-n, shift);
            }
            KeyCode::PageDown => {
                let n = self.text_height.saturating_sub(1).max(1) as isize;
                self.vertical(n, shift);
            }
            KeyCode::Home if ctrl => {
                self.set_pos(Pos::default(), shift);
                self.goal = None;
            }
            KeyCode::End if ctrl => {
                self.set_pos(self.buf.last_pos(), shift);
                self.goal = None;
            }
            KeyCode::Home => self.row_start(shift),
            KeyCode::End => self.row_end(shift),
            KeyCode::Char(c) if !ctrl && !alt => self.insert_char(c),
            _ => {}
        }
    }

    pub fn on_mouse(&mut self, m: MouseEvent) {
        if self.picker.is_some() {
            self.picker_mouse(m);
            return;
        }
        if self.help || self.quit_confirm || self.prompt.is_some() || self.replace.is_some() {
            return;
        }
        let max_top = self.layout.total.saturating_sub(self.text_height);
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let x = m.column as usize;
                let y = m.row as usize;
                if y >= self.text_height || x < self.text_left as usize {
                    return;
                }
                let flat = self.top + y;
                if flat >= self.layout.total {
                    return;
                }
                let (line, row) = self.layout.locate(flat);
                let col = self.layout.col_at(line, row, x - self.text_left as usize);
                let extend = m.modifiers.contains(KeyModifiers::SHIFT);
                self.set_pos(Pos::new(line, col), extend);
                self.message.clear();
            }
            MouseEventKind::ScrollDown => {
                self.top = (self.top + 3).min(max_top);
                self.auto_scroll = false;
            }
            MouseEventKind::ScrollUp => {
                self.top = self.top.saturating_sub(3);
                self.auto_scroll = false;
            }
            _ => {}
        }
    }

    /// A buffer that is empty and untouched, so the first screen can offer a hint.
    #[allow(dead_code)]
    pub fn is_new_buffer(&self) -> bool {
        self.buf.lines.len() == 1 && self.buf.lines[0].is_empty() && !self.modified
    }

    pub fn tick(&mut self) -> bool {
        let mut changed = false;
        if !self.message.is_empty() && self.message_at.elapsed() >= MESSAGE_TTL {
            self.message.clear();
            changed = true;
        }
        if self.config.autosave > 0
            && self.modified
            && !self.readonly
            && self.path.is_some()
            && self.last_edit.elapsed() >= Duration::from_secs(self.config.autosave)
        {
            self.save();
            changed = true;
        }
        changed |= self.check_disk();
        changed
    }

    /// Reload a clean buffer when the file changed underneath, and warn once
    /// when there are local edits that a reload would discard.
    fn check_disk(&mut self) -> bool {
        let Some(path) = self.path.clone() else {
            return false;
        };
        let Some(current) = stamp(&path) else {
            return false;
        };
        if self.disk == Some(current) {
            self.disk_notified = false;
            return false;
        }
        if self.modified {
            if !self.disk_notified {
                self.disk_notified = true;
                self.flash("changed on disk");
                return true;
            }
            return false;
        }
        let Ok(bytes) = fs::read(&path) else {
            self.disk = Some(current);
            return false;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            self.disk = Some(current);
            self.flash("file is not valid UTF-8");
            return true;
        };
        let fresh = Buffer::from_text(&text);
        let mut redraw = false;
        if fresh.lines != self.buf.lines {
            self.buf = fresh;
            self.cursor = self.buf.clamp(self.cursor);
            self.anchor = None;
            self.undo.clear();
            self.redo.clear();
            self.saved_lines = self.buf.lines.clone();
            self.modified = false;
            self.dirty_words = true;
            self.invalidate();
            self.flash("reloaded");
            redraw = true;
        } else if fresh.crlf != self.buf.crlf {
            self.buf.crlf = fresh.crlf;
            redraw = true;
        }
        self.disk = Some(current);
        self.disk_notified = false;
        redraw
    }

    pub fn take_raw(&mut self) -> Option<String> {
        self.pending_raw.take()
    }
}

fn find_in_line(line: &[char], pat: &[char]) -> Vec<usize> {
    let mut hits = Vec::new();
    if pat.is_empty() || line.len() < pat.len() {
        return hits;
    }
    let mut i = 0;
    while i + pat.len() <= line.len() {
        if line[i..i + pat.len()]
            .iter()
            .zip(pat)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            hits.push(i);
        }
        i += 1;
    }
    hits
}

fn find_from(line: &[char], pat: &[char], from: usize) -> Option<usize> {
    if pat.is_empty() || line.len() < pat.len() {
        return None;
    }
    let mut i = from.min(line.len());
    while i + pat.len() <= line.len() {
        if line[i..i + pat.len()]
            .iter()
            .zip(pat)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Replace non-overlapping matches in one line, case-insensitively.
fn replace_in_line(line: &[char], pat: &[char], rep: &[char]) -> (Vec<char>, usize) {
    if pat.is_empty() {
        return (line.to_vec(), 0);
    }
    let mut out = Vec::with_capacity(line.len());
    let mut count = 0;
    let mut i = 0;
    while i < line.len() {
        if i + pat.len() <= line.len()
            && line[i..i + pat.len()]
                .iter()
                .zip(pat)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            out.extend_from_slice(rep);
            count += 1;
            i += pat.len();
        } else {
            out.push(line[i]);
            i += 1;
        }
    }
    (out, count)
}

/// Prefix to insert after a newline inside a markdown list, and where the
/// marker text starts on the current line.
fn list_prefix(chars: &[char]) -> Option<(usize, String)> {
    let indent = chars.iter().take_while(|c| **c == ' ').count();
    let rest = &chars[indent..];
    if rest.is_empty() {
        return None;
    }
    let indent_s: String = chars[..indent].iter().collect();

    if rest[0] == '>' {
        let mut end = 0;
        while end < rest.len() && rest[end] == '>' {
            end += 1;
        }
        if rest.get(end) == Some(&' ') {
            end += 1;
        }
        let prefix: String = rest[..end].iter().collect();
        return Some((indent + end, format!("{indent_s}{prefix}")));
    }

    if matches!(rest[0], '-' | '*' | '+') && rest.get(1) == Some(&' ') {
        if rest.get(2) == Some(&'[') && rest.get(4) == Some(&']') && rest.get(5) == Some(&' ') {
            return Some((indent + 6, format!("{indent_s}{} [ ] ", rest[0])));
        }
        return Some((indent + 2, format!("{indent_s}{} ", rest[0])));
    }

    let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 9 {
        if let Some(sep @ ('.' | ')')) = rest.get(digits).copied() {
            if rest.get(digits + 1) == Some(&' ') {
                let n: u64 = rest[..digits]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .unwrap_or(1);
                return Some((indent + digits + 2, format!("{indent_s}{}{sep} ", n + 1)));
            }
        }
    }

    None
}

/// The fuzzy finder starts at the working directory, unless the opened file
/// lives outside it.
fn initial_picker_root(path: Option<&Path>) -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cwd = fs::canonicalize(&cwd).unwrap_or(cwd);
    let Some(p) = path else {
        return cwd;
    };
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    };
    let abs = fs::canonicalize(&abs).unwrap_or(abs);
    if abs.starts_with(&cwd) {
        cwd
    } else {
        abs.parent().map_or(cwd, Path::to_path_buf)
    }
}

fn is_markdown_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "md" | "markdown" | "mdown" | "mkd" | "mkdn"
    )
}

/// Absolute path with the home directory shortened to ~, so several windows
/// never show the same bare filename for different files.
fn path_label(path: Option<&Path>) -> String {
    let Some(p) = path else {
        return "[no name]".to_string();
    };
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    if let Some(home) = std::env::var("HOME").ok().filter(|h| !h.is_empty()) {
        if let Ok(rest) = abs.strip_prefix(Path::new(&home)) {
            if rest.as_os_str().is_empty() {
                return "~".to_string();
            }
            return format!("~/{}", rest.display());
        }
    }
    abs.display().to_string()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some(Stamp {
        modified: meta.modified().ok()?,
        len: meta.len(),
    })
}

fn expand_path(raw: &str) -> PathBuf {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

fn osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x1b\\", base64(text.as_bytes()))
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(text: &str, markdown: bool) -> App {
        let mut app = App::new(
            None,
            Some(text.to_string()),
            None,
            Some(markdown),
            false,
            Some(false),
            None,
        )
        .unwrap();
        app.prepare(40, 20);
        app
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("te-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn typing_run_is_one_undo_step() {
        let mut app = app("", false);
        for c in "hello".chars() {
            app.insert_char(c);
        }
        assert_eq!(app.buf.text(), "hello");
        app.undo();
        assert_eq!(app.buf.text(), "");
        app.redo();
        assert_eq!(app.buf.text(), "hello");
    }

    #[test]
    fn movement_breaks_the_typing_run() {
        let mut app = app("", false);
        app.insert_char('a');
        app.right(false);
        app.insert_char('b');
        app.undo();
        assert_eq!(app.buf.text(), "a");
        app.undo();
        assert_eq!(app.buf.text(), "");
    }

    #[test]
    fn vertical_moves_by_visual_row() {
        let mut app = app("aaaa bbbb cccc", false);
        app.prepare(6, 10);
        app.vertical(1, false);
        assert_eq!(app.cursor.line, 0);
        assert_eq!(app.cursor.col, 5);
        app.vertical(1, false);
        assert_eq!(app.cursor.col, 10);
        app.vertical(-1, false);
        assert_eq!(app.cursor.col, 5);
    }

    #[test]
    fn vertical_keeps_the_goal_column() {
        let mut app = app("long line here\nx\n", false);
        app.prepare(20, 10);
        app.cursor = Pos::new(0, 12);
        app.vertical(1, false);
        assert_eq!(app.cursor, Pos::new(1, 1));
        app.vertical(-1, false);
        assert_eq!(app.cursor, Pos::new(0, 12));
    }

    #[test]
    fn paragraph_jumps_between_blocks() {
        let mut app = app("one\ntwo\n\nthree\nfour\n", false);
        app.paragraph(true, false);
        assert_eq!(app.cursor, Pos::new(3, 0));
        app.paragraph(false, false);
        assert_eq!(app.cursor, Pos::new(0, 0));
    }

    #[test]
    fn newline_continues_a_list() {
        let mut app = app("- item", true);
        app.cursor = app.buf.last_pos();
        app.newline();
        assert_eq!(app.buf.text(), "- item\n- ");
        assert_eq!(app.cursor, Pos::new(1, 2));
    }

    #[test]
    fn newline_clears_an_empty_list_item() {
        let mut app = app("- ", true);
        app.cursor = app.buf.last_pos();
        app.newline();
        assert_eq!(app.buf.text(), "");
        assert_eq!(app.cursor, Pos::new(0, 0));
    }

    #[test]
    fn newline_does_not_add_bullets_in_plain_mode() {
        let mut app = app("- item", false);
        app.cursor = app.buf.last_pos();
        app.newline();
        assert_eq!(app.buf.text(), "- item\n");
    }

    #[test]
    fn backspace_at_start_does_not_mark_modified() {
        let mut app = app("", false);
        app.backspace();
        app.delete_forward();
        assert!(!app.modified);
    }

    #[test]
    fn reveal_line_keeps_source_while_editing() {
        let mut app = app("# Title\n\nbody", true);
        app.prepare(40, 10);
        let cols: usize = app.layout.lines[0].rows.iter().map(|r| r.width()).sum();
        assert_eq!(cols, 7);
        app.vertical(1, false);
        app.prepare(40, 10);
        let cols: usize = app.layout.lines[0].rows.iter().map(|r| r.width()).sum();
        assert_eq!(cols, 5);
    }

    #[test]
    fn selection_survives_extend() {
        let mut app = app("hello", false);
        app.cursor = Pos::new(0, 1);
        app.right(true);
        app.right(true);
        assert_eq!(app.selection(), Some((Pos::new(0, 1), Pos::new(0, 3))));
        app.insert_char('X');
        assert_eq!(app.buf.text(), "hXlo");
    }

    #[test]
    fn markdown_extension_selects_the_mode() {
        let dir = std::env::temp_dir();
        let md = dir.join(format!("te-mode-{}.md", std::process::id()));
        let txt = dir.join(format!("te-mode-{}.txt", std::process::id()));
        std::fs::write(&md, "# hi").unwrap();
        std::fs::write(&txt, "hi").unwrap();

        let auto = App::new(Some(md.clone()), None, None, None, false, None, None).unwrap();
        assert_eq!(auto.mode, Mode::Markdown);
        let forced =
            App::new(Some(md.clone()), None, None, Some(false), false, None, None).unwrap();
        assert_eq!(forced.mode, Mode::Plain);
        let plain = App::new(Some(txt.clone()), None, None, None, false, None, None).unwrap();
        assert_eq!(plain.mode, Mode::Plain);
        let forced_md =
            App::new(Some(txt.clone()), None, None, Some(true), false, None, None).unwrap();
        assert_eq!(forced_md.mode, Mode::Markdown);

        let _ = std::fs::remove_file(md);
        let _ = std::fs::remove_file(txt);
    }

    #[test]
    fn deleting_back_to_saved_text_clears_modified() {
        let mut app = app("hi", false);
        app.cursor = app.buf.last_pos();
        app.insert_char('!');
        assert!(app.modified);
        app.backspace();
        assert!(!app.modified);
    }

    #[test]
    fn ctrl_k_deletes_the_current_line() {
        let mut app = app("one\ntwo\nthree", false);
        app.cursor = Pos::new(1, 1);
        app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        assert_eq!(app.buf.text(), "one\nthree");
        assert_eq!(app.cursor, Pos::new(1, 0));
        app.undo();
        assert_eq!(app.buf.text(), "one\ntwo\nthree");
    }

    #[test]
    fn ctrl_k_deletes_selected_lines() {
        let mut app = app("one\ntwo\nthree", false);
        app.anchor = Some(Pos::new(0, 1));
        app.cursor = Pos::new(1, 1);
        app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        assert_eq!(app.buf.text(), "three");
        assert_eq!(app.cursor, Pos::new(0, 0));
    }

    #[test]
    fn selection_ending_at_a_line_start_keeps_that_line() {
        let mut app = app("one\ntwo\nthree", false);
        app.anchor = Some(Pos::new(0, 1));
        app.cursor = Pos::new(1, 0);
        app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        assert_eq!(app.buf.text(), "two\nthree");
    }

    #[test]
    fn ctrl_backspace_deletes_the_previous_word() {
        let mut app = app("hello world", false);
        app.cursor = app.buf.last_pos();
        app.on_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL));
        assert_eq!(app.buf.text(), "hello ");
    }

    #[test]
    fn alt_backspace_deletes_the_previous_word() {
        let mut app = app("hello world", false);
        app.cursor = app.buf.last_pos();
        app.on_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT));
        assert_eq!(app.buf.text(), "hello ");
    }

    #[test]
    fn ctrl_delete_deletes_the_next_word() {
        let mut app = app("hello world", false);
        app.on_key(KeyEvent::new(KeyCode::Delete, KeyModifiers::CONTROL));
        assert_eq!(app.buf.text(), "world");
    }

    #[test]
    fn undo_back_to_saved_text_clears_modified() {
        let mut app = app("hi", false);
        app.cursor = app.buf.last_pos();
        app.insert_char('!');
        assert!(app.modified);
        app.undo();
        assert!(!app.modified);
        app.redo();
        assert!(app.modified);
    }

    #[test]
    fn unsaved_changes_block_switching_files() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("te-switch-{}.md", std::process::id()));
        std::fs::write(&path, "other").unwrap();
        let mut app = app("hi", false);
        app.insert_char('!');
        assert!(!app.load_path(&path));
        assert_eq!(app.buf.text(), "!hi");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn load_path_switches_the_buffer() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("te-load-{}.txt", std::process::id()));
        std::fs::write(&path, "fresh").unwrap();
        let mut app = app("old", false);
        assert!(app.load_path(&path));
        assert_eq!(app.buf.text(), "fresh");
        assert_eq!(app.path.as_deref(), Some(path.as_path()));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn f6_opens_a_rename_prompt_with_the_file_name() {
        let dir = temp_dir("rename-prompt");
        let old = dir.join("old.md");
        std::fs::write(&old, "hello").unwrap();
        let mut app = App::new(
            Some(old.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            None,
        )
        .unwrap();
        app.on_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE));
        let prompt = app.prompt.as_ref().unwrap();
        assert_eq!(prompt.kind, PromptKind::Rename);
        assert_eq!(prompt.text, "old.md");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_moves_the_file_and_the_buffer() {
        let dir = temp_dir("rename-clean");
        let old = dir.join("old.md");
        let new = dir.join("new.md");
        std::fs::write(&old, "hello").unwrap();
        let mut app = App::new(
            Some(old.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            None,
        )
        .unwrap();
        app.rename("new.md");
        assert_eq!(app.path.as_deref(), Some(new.as_path()));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "hello");
        assert!(!old.exists());
        assert!(!app.modified);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_moves_unsaved_edits_to_the_new_file() {
        let dir = temp_dir("rename-edits");
        let old = dir.join("old.md");
        let new = dir.join("new.md");
        std::fs::write(&old, "hello").unwrap();
        let mut app = App::new(
            Some(old.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            None,
        )
        .unwrap();
        app.insert_char('!');
        app.rename("new.md");
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "!hello");
        assert!(!old.exists());
        assert!(!app.modified);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_resolves_relative_paths_against_the_file_folder() {
        let dir = temp_dir("rename-sub");
        let old = dir.join("old.md");
        let new = dir.join("sub").join("new.md");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(&old, "hello").unwrap();
        let mut app = App::new(
            Some(old.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            None,
        )
        .unwrap();
        app.rename("sub/new.md");
        assert_eq!(app.path.as_deref(), Some(new.as_path()));
        assert!(new.exists());
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_refuses_an_existing_destination() {
        let dir = temp_dir("rename-exists");
        let old = dir.join("old.md");
        let other = dir.join("other.md");
        std::fs::write(&old, "old").unwrap();
        std::fs::write(&other, "keep").unwrap();
        let mut app = App::new(
            Some(old.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            None,
        )
        .unwrap();
        app.rename("other.md");
        assert_eq!(app.path.as_deref(), Some(old.as_path()));
        assert!(old.exists());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
        assert_eq!(app.message, "file exists");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_refuses_readonly_files() {
        let dir = temp_dir("rename-readonly");
        let old = dir.join("old.md");
        std::fs::write(&old, "hello").unwrap();
        let mut app =
            App::new(Some(old.clone()), None, None, None, true, Some(false), None).unwrap();
        app.on_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE));
        assert!(app.prompt.is_none());
        assert_eq!(app.message, "read-only");
        app.rename("new.md");
        assert!(old.exists());
        assert!(!dir.join("new.md").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_without_a_path_opens_save_as() {
        let mut app = app("hello", false);
        app.on_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE));
        assert_eq!(app.prompt.as_ref().unwrap().kind, PromptKind::SaveAs);
    }

    #[test]
    fn rename_to_the_same_name_saves_in_place() {
        let dir = temp_dir("rename-same");
        let old = dir.join("old.md");
        std::fs::write(&old, "hello").unwrap();
        let mut app = App::new(
            Some(old.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            None,
        )
        .unwrap();
        app.insert_char('!');
        app.rename("old.md");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "!hello");
        assert_eq!(app.path.as_deref(), Some(old.as_path()));
        assert!(!app.modified);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_keeps_crlf_line_endings() {
        let dir = temp_dir("rename-crlf");
        let old = dir.join("old.md");
        let new = dir.join("new.md");
        std::fs::write(&old, "one\r\ntwo\r\n").unwrap();
        let mut app = App::new(
            Some(old.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            None,
        )
        .unwrap();
        assert!(app.buf.crlf);
        app.rename("new.md");
        assert_eq!(std::fs::read(&new).unwrap(), b"one\r\ntwo\r\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ctrl_h_prefills_replace_from_the_selection() {
        let mut app = app("hello world", false);
        app.anchor = Some(Pos::new(0, 0));
        app.cursor = Pos::new(0, 5);
        app.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL));
        let replace = app.replace.as_ref().unwrap();
        assert_eq!(replace.find, "hello");
        assert_eq!(replace.field, 1);
        assert_eq!(app.search.as_deref(), Some("hello"));
        assert_eq!(app.cursor, Pos::new(0, 0));
        assert_eq!(app.anchor, None);
    }

    #[test]
    fn replace_next_replaces_one_match_at_a_time() {
        let mut app = app("one two one", false);
        let mut replace = Replace::new("one".to_string());
        replace.replace = "x".to_string();
        app.replace = Some(replace);
        app.replace_next();
        assert_eq!(app.buf.text(), "x two one");
        app.replace_next();
        assert_eq!(app.buf.text(), "x two x");
        app.replace_next();
        assert_eq!(app.message, "no more matches");
    }

    #[test]
    fn replace_all_is_one_undo_step() {
        let mut app = app("one two one", false);
        let mut replace = Replace::new("one".to_string());
        replace.replace = "x".to_string();
        app.replace = Some(replace);
        app.replace_all();
        assert_eq!(app.buf.text(), "x two x");
        assert_eq!(app.message, "2 replaced");
        app.undo();
        assert_eq!(app.buf.text(), "one two one");
        app.redo();
        assert_eq!(app.buf.text(), "x two x");
    }

    #[test]
    fn replace_all_skips_overlapping_matches() {
        let mut app = app("aaaa", false);
        let mut replace = Replace::new("aa".to_string());
        replace.replace = "x".to_string();
        app.replace = Some(replace);
        app.replace_all();
        assert_eq!(app.buf.text(), "xx");
    }

    #[test]
    fn replace_refuses_readonly_files() {
        let mut app = App::new(
            None,
            Some("hello".to_string()),
            None,
            None,
            true,
            Some(false),
            None,
        )
        .unwrap();
        app.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL));
        assert!(app.replace.is_none());
        assert_eq!(app.message, "read-only");
    }

    #[test]
    fn replace_tab_switches_fields() {
        let mut app = app("hello", false);
        app.on_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL));
        assert_eq!(app.replace.as_ref().unwrap().field, 0);
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.replace.as_ref().unwrap().field, 1);
        app.on_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        assert_eq!(app.replace.as_ref().unwrap().field, 0);
    }

    #[test]
    fn picker_enter_opens_the_selected_file() {
        let dir = std::env::temp_dir().join(format!("te-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("chosen.md"), "picked").unwrap();
        let mut app = app("old", false);
        app.picker = Some(crate::picker::Picker::new(dir.clone(), false, Vec::new()));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.picker.is_none());
        assert_eq!(app.buf.text(), "picked");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn f4_reveals_hidden_files_in_the_picker() {
        let dir = std::env::temp_dir().join(format!("te-pick-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("visible.md"), "a").unwrap();
        std::fs::write(dir.join(".hidden.md"), "b").unwrap();
        let mut app = app("old", false);
        app.picker = Some(crate::picker::Picker::new(dir.clone(), false, Vec::new()));
        assert_eq!(app.picker.as_ref().unwrap().hits.len(), 1);
        app.on_key(KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE));
        assert_eq!(app.picker.as_ref().unwrap().hits.len(), 2);
        assert!(app.picker_all);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn focus_hides_line_numbers_and_restores_them() {
        let mut app = App::new(
            None,
            Some("one\ntwo".to_string()),
            None,
            None,
            false,
            Some(true),
            None,
        )
        .unwrap();
        app.prepare(100, 20);
        assert!(app.number_width > 0);
        assert!(app.gutter > 1);

        app.focus = true;
        app.prepare(100, 20);
        assert_eq!(app.number_width, 0);
        assert_eq!(app.gutter, 1);
        assert_eq!(app.text_width, 80);

        app.focus = false;
        app.prepare(100, 20);
        assert!(app.number_width > 0);
        assert!(app.gutter > 1);
    }

    #[test]
    fn quit_asks_before_discarding_changes() {
        let mut app = app("hi", false);
        app.insert_char('!');
        app.quit();
        assert!(app.quit_confirm);
        assert!(app.running);
        app.on_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert!(!app.running);
    }

    #[test]
    fn clean_quit_does_not_ask() {
        let mut app = app("hi", false);
        app.quit();
        assert!(!app.running);
    }

    #[test]
    fn flags_override_the_config() {
        let app = App::new(
            None,
            Some(String::new()),
            None,
            None,
            false,
            Some(true),
            Some(7),
        )
        .unwrap();
        assert!(app.config.line_numbers);
        assert_eq!(app.config.autosave, 7);
    }

    #[test]
    fn path_label_is_absolute() {
        let dir = std::env::temp_dir();
        let label = path_label(Some(&dir.join("notes.md")));
        assert!(label.ends_with("notes.md"));
        assert!(label.starts_with(dir.display().to_string().as_str()));
        assert_eq!(path_label(None), "[no name]");
    }

    #[test]
    fn reloads_a_clean_buffer_when_the_file_changes() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("te-reload-{}.md", std::process::id()));
        std::fs::write(&path, "one").unwrap();
        let mut app = App::new(
            Some(path.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            Some(0),
        )
        .unwrap();
        std::fs::write(&path, "one two three").unwrap();
        app.tick();
        assert_eq!(app.buf.text(), "one two three");
        assert!(!app.modified);
        assert_eq!(app.message, "reloaded");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn reloads_line_endings_when_only_they_change() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("te-crlf-reload-{}.md", std::process::id()));
        std::fs::write(&path, "one\n").unwrap();
        let mut app = App::new(
            Some(path.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            Some(0),
        )
        .unwrap();
        assert!(!app.buf.crlf);
        std::fs::write(&path, "one\r\n").unwrap();
        app.tick();
        assert!(app.buf.crlf);
        assert_eq!(app.buf.text(), "one\n");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn keeps_local_edits_when_the_file_changes() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("te-conflict-{}.md", std::process::id()));
        std::fs::write(&path, "one").unwrap();
        let mut app = App::new(
            Some(path.clone()),
            None,
            None,
            None,
            false,
            Some(false),
            Some(0),
        )
        .unwrap();
        app.insert_char('X');
        std::fs::write(&path, "external").unwrap();
        app.tick();
        assert_eq!(app.buf.text(), "Xone");
        assert!(app.modified);
        assert_eq!(app.message, "changed on disk");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn arrows_stop_at_line_boundaries() {
        let mut app = app("ab\ncd", false);
        app.cursor = Pos::new(0, 2);
        app.right(false);
        assert_eq!(app.cursor, Pos::new(0, 2));
        app.left(false);
        assert_eq!(app.cursor, Pos::new(0, 1));
        app.cursor = Pos::new(0, 0);
        app.left(false);
        assert_eq!(app.cursor, Pos::new(0, 0));
    }

    #[test]
    fn base64_known_values() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn list_prefix_continues_bullets() {
        let chars: Vec<char> = "  - item".chars().collect();
        assert_eq!(list_prefix(&chars), Some((4, "  - ".to_string())));
    }

    #[test]
    fn list_prefix_increments_numbers() {
        let chars: Vec<char> = "9. item".chars().collect();
        assert_eq!(list_prefix(&chars), Some((3, "10. ".to_string())));
    }

    #[test]
    fn list_prefix_keeps_tasks() {
        let chars: Vec<char> = "- [x] done".chars().collect();
        assert_eq!(list_prefix(&chars), Some((6, "- [ ] ".to_string())));
    }

    #[test]
    fn list_prefix_quotes() {
        let chars: Vec<char> = "> said".chars().collect();
        assert_eq!(list_prefix(&chars), Some((2, "> ".to_string())));
    }

    #[test]
    fn list_prefix_ignores_paragraphs() {
        let chars: Vec<char> = "hello".chars().collect();
        assert_eq!(list_prefix(&chars), None);
    }

    #[test]
    fn find_is_ascii_case_insensitive() {
        let line: Vec<char> = "Hello hello".chars().collect();
        let pat: Vec<char> = "hello".chars().collect();
        assert_eq!(find_in_line(&line, &pat), vec![0, 6]);
    }

    #[test]
    fn find_reports_overlaps() {
        let line: Vec<char> = "aaaa".chars().collect();
        let pat: Vec<char> = "aa".chars().collect();
        assert_eq!(find_in_line(&line, &pat), vec![0, 1, 2]);
    }

    #[test]
    fn replace_is_case_insensitive_and_non_overlapping() {
        let line: Vec<char> = "aaaa aaaa".chars().collect();
        let pat: Vec<char> = "aa".chars().collect();
        let rep: Vec<char> = "x".chars().collect();
        let (out, count) = replace_in_line(&line, &pat, &rep);
        assert_eq!(out.iter().collect::<String>(), "xx xx");
        assert_eq!(count, 4);

        let line: Vec<char> = "Hello hello".chars().collect();
        let pat: Vec<char> = "HELLO".chars().collect();
        let rep: Vec<char> = "hi".chars().collect();
        let (out, count) = replace_in_line(&line, &pat, &rep);
        assert_eq!(out.iter().collect::<String>(), "hi hi");
        assert_eq!(count, 2);
    }

    #[test]
    fn replace_with_an_empty_pattern_changes_nothing() {
        let line: Vec<char> = "hello".chars().collect();
        let (out, count) = replace_in_line(&line, &[], &['x']);
        assert_eq!(count, 0);
        assert_eq!(out, line);
    }
}
