use std::fs;
use std::path::{Path, PathBuf};

/// Enough for a home folder, small enough that opening the picker stays instant.
const MAX_FILES: usize = 20_000;
const MAX_HITS: usize = 200;

struct FileEntry {
    path: PathBuf,
    display: String,
}

pub struct Hit {
    pub file: usize,
    pub indices: Vec<usize>,
    score: i32,
}

pub struct Picker {
    root: PathBuf,
    ignore: Vec<String>,
    files: Vec<FileEntry>,
    pub all: bool,
    pub hits: Vec<Hit>,
    pub query: String,
    pub cursor: usize,
    pub selected: usize,
    pub top: usize,
}

impl Picker {
    pub fn new(root: PathBuf, all: bool, ignore: Vec<String>) -> Picker {
        let files = scan(&root, all, &ignore);
        let mut picker = Picker {
            root,
            ignore,
            files,
            all,
            hits: Vec::new(),
            query: String::new(),
            cursor: 0,
            selected: 0,
            top: 0,
        };
        picker.refilter();
        picker
    }

    /// Re-scan with hidden files and ignored directories included, keeping the
    /// query and the selected file when it is still there.
    pub fn toggle_all(&mut self) {
        let selected = self.selected_path().map(Path::to_path_buf);
        self.all = !self.all;
        self.files = scan(&self.root, self.all, &self.ignore);
        self.refilter();
        if let Some(path) = selected {
            if let Some(index) = self
                .hits
                .iter()
                .position(|h| self.files[h.file].path == path)
            {
                self.selected = index;
            }
        }
    }

    pub fn display(&self, hit: &Hit) -> &str {
        &self.files[hit.file].display
    }

    pub fn path(&self, hit: &Hit) -> &Path {
        &self.files[hit.file].path
    }

    pub fn selected_path(&self) -> Option<&Path> {
        self.hits.get(self.selected).map(|h| self.path(h))
    }

    pub fn move_by(&mut self, delta: isize, rows: usize) {
        if self.hits.is_empty() {
            self.selected = 0;
            self.top = 0;
            return;
        }
        let last = self.hits.len() - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last as isize) as usize;
        self.clamp_top(rows);
    }

    /// Keep the selected row inside the visible window.
    pub fn clamp_top(&mut self, rows: usize) {
        let rows = rows.max(1);
        if self.selected < self.top {
            self.top = self.selected;
        }
        if self.selected >= self.top + rows {
            self.top = self.selected + 1 - rows;
        }
        let max_top = self.hits.len().saturating_sub(rows);
        self.top = self.top.min(max_top);
    }

    pub fn insert(&mut self, ch: char) {
        let at = self.byte_index(self.cursor);
        self.query.insert(at, ch);
        self.cursor += 1;
        self.refilter();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let end = self.byte_index(self.cursor);
        let start = self.byte_index(self.cursor - 1);
        self.query.replace_range(start..end, "");
        self.cursor -= 1;
        self.refilter();
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.query.chars().count() {
            return;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.query.replace_range(start..end, "");
        self.refilter();
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.query.chars().count();
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.query.chars().count());
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.cursor = 0;
        self.refilter();
    }

    fn byte_index(&self, char_idx: usize) -> usize {
        self.query
            .char_indices()
            .nth(char_idx)
            .map_or(self.query.len(), |(i, _)| i)
    }

    fn refilter(&mut self) {
        let mut hits = Vec::new();
        for (i, file) in self.files.iter().enumerate() {
            let Some((score, indices)) = fuzzy_match(&self.query, &file.display) else {
                continue;
            };
            hits.push(Hit {
                file: i,
                indices,
                score,
            });
        }
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| self.files[a.file].display.cmp(&self.files[b.file].display))
        });
        hits.truncate(MAX_HITS);
        self.hits = hits;
        self.selected = 0;
        self.top = 0;
    }
}

/// Box for the overlay, shared by drawing and mouse hit testing. The top edge
/// is fixed at the largest height, so filtering results does not make the
/// panel jump around while typing.
pub fn box_of(w: u16, h: u16, results: usize) -> (u16, u16, u16, u16) {
    let bw = w.saturating_sub(4).clamp(20, 80).min(w.saturating_sub(2));
    let max_bh = h.saturating_sub(2).clamp(5, 16);
    let bh = (results as u16 + 3).clamp(5, max_bh);
    let x0 = w.saturating_sub(bw) / 2;
    let area = h.saturating_sub(1);
    let y0 = area.saturating_sub(max_bh) / 2;
    (x0, y0, bw, bh)
}

pub fn visible_rows(bh: u16) -> usize {
    bh.saturating_sub(3) as usize
}

fn scan(root: &Path, all: bool, ignore: &[String]) -> Vec<FileEntry> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !all && (name.starts_with('.') || ignore.iter().any(|skip| skip == name.as_ref())) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                // Symlinked directories are skipped by file_type, so a loop
                // in the tree cannot trap the scan.
                stack.push(path);
            } else if kind.is_file() {
                if let Ok(rel) = path.strip_prefix(root) {
                    out.push(FileEntry {
                        display: rel.to_string_lossy().replace('\\', "/"),
                        path,
                    });
                    if out.len() >= MAX_FILES {
                        out.sort_by_key(|a| a.display.to_lowercase());
                        return out;
                    }
                }
            }
        }
    }
    out.sort_by_key(|a| a.display.to_lowercase());
    out
}

fn is_boundary(ch: char) -> bool {
    matches!(ch, '/' | '\\' | '_' | '-' | '.' | ' ')
}

/// Greedy subsequence match. Consecutive letters, word starts, and letters in
/// the file name score higher, so `tp` finds `text-editor/preview.png` first.
pub fn fuzzy_match(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let q: Vec<char> = query.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let smart_case = query.chars().any(|c| c.is_uppercase());
    let basename = t.iter().rposition(|c| *c == '/');

    let mut qi = 0;
    let mut prev: Option<usize> = None;
    let mut indices = Vec::with_capacity(q.len());
    let mut score = 0i32;
    for (i, &ch) in t.iter().enumerate() {
        if qi >= q.len() {
            break;
        }
        let matched = if smart_case {
            ch == q[qi]
        } else {
            ch.eq_ignore_ascii_case(&q[qi])
        };
        if !matched {
            continue;
        }
        indices.push(i);
        score += 8;
        if i == 0 {
            score += 24;
        } else if is_boundary(t[i - 1]) {
            score += 14;
        }
        if let Some(p) = prev {
            if i == p + 1 {
                score += 18;
            } else {
                score -= ((i - p - 1) as i32).min(10);
            }
        }
        if basename.is_some_and(|b| i > b) {
            score += 10;
        }
        prev = Some(i);
        qi += 1;
    }
    if qi < q.len() {
        return None;
    }
    score += 24 - (indices[0] as i32).min(24);
    score += 20 - (t.len() as i32 / 4).min(20);
    Some((score, indices))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("te-picker-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fuzzy_matches_a_subsequence() {
        let (_, indices) = fuzzy_match("rdm", "README.md").unwrap();
        assert_eq!(indices, vec![0, 3, 4]);
    }

    #[test]
    fn fuzzy_rejects_missing_letters() {
        assert!(fuzzy_match("xyz", "README.md").is_none());
    }

    #[test]
    fn fuzzy_is_case_insensitive_for_lowercase_queries() {
        assert!(fuzzy_match("readme", "README.md").is_some());
    }

    #[test]
    fn fuzzy_smart_case_requires_the_written_case() {
        assert!(fuzzy_match("Readme", "README.md").is_none());
        assert!(fuzzy_match("READ", "README.md").is_some());
    }

    #[test]
    fn consecutive_and_word_start_matches_rank_higher() {
        let (a, _) = fuzzy_match("tp", "text-editor/preview.png").unwrap();
        let (b, _) = fuzzy_match("tp", "content/placeholder.md").unwrap();
        assert!(a > b);
    }

    #[test]
    fn scan_skips_hidden_and_ignored_directories() {
        let root = temp_dir("scan");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("notes/a.md"), "a").unwrap();
        fs::write(root.join(".git/secret.md"), "b").unwrap();
        fs::write(root.join("target/out.md"), "c").unwrap();
        let files = scan(&root, false, &["target".to_string()]);
        let names: Vec<&str> = files.iter().map(|f| f.display.as_str()).collect();
        assert_eq!(names, vec!["notes/a.md"]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn scan_all_reveals_hidden_and_ignored_entries() {
        let root = temp_dir("scan-all");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("notes.md"), "a").unwrap();
        fs::write(root.join(".env"), "b").unwrap();
        fs::write(root.join(".git/secret.md"), "c").unwrap();
        fs::write(root.join("target/out.md"), "d").unwrap();
        let ignore = vec!["target".to_string()];

        let hidden = scan(&root, false, &ignore);
        let names: Vec<&str> = hidden.iter().map(|f| f.display.as_str()).collect();
        assert_eq!(names, vec!["notes.md"]);

        let all = scan(&root, true, &ignore);
        let names: Vec<&str> = all.iter().map(|f| f.display.as_str()).collect();
        for expected in [".env", ".git/secret.md", "notes.md", "target/out.md"] {
            assert!(names.contains(&expected), "missing {expected}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn custom_ignore_hides_an_extra_name() {
        let root = temp_dir("custom-ignore");
        fs::create_dir_all(root.join("logs")).unwrap();
        fs::write(root.join("logs/a.md"), "a").unwrap();
        fs::write(root.join("notes.md"), "b").unwrap();
        let files = scan(&root, false, &["logs".to_string()]);
        let names: Vec<&str> = files.iter().map(|f| f.display.as_str()).collect();
        assert_eq!(names, vec!["notes.md"]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn toggle_all_keeps_the_query_and_selection() {
        let root = temp_dir("toggle");
        fs::write(root.join("keep.md"), "").unwrap();
        fs::write(root.join(".hidden.md"), "").unwrap();
        let mut picker = Picker::new(root.clone(), false, Vec::new());
        assert_eq!(picker.hits.len(), 1);
        picker.insert('k');
        assert_eq!(picker.hits.len(), 1);

        picker.toggle_all();
        assert!(picker.all);
        assert_eq!(picker.query, "k");
        assert_eq!(picker.hits.len(), 1);
        assert_eq!(
            picker.selected_path().map(Path::to_path_buf),
            Some(root.join("keep.md"))
        );

        picker.clear();
        assert_eq!(picker.hits.len(), 2);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn picker_filters_and_keeps_selection_in_range() {
        let root = temp_dir("filter");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/todo.md"), "").unwrap();
        fs::write(root.join("notes/journal.md"), "").unwrap();
        let mut picker = Picker::new(root.clone(), false, Vec::new());
        assert_eq!(picker.hits.len(), 2);
        for ch in "todo".chars() {
            picker.insert(ch);
        }
        assert_eq!(picker.hits.len(), 1);
        assert_eq!(picker.display(&picker.hits[0]), "notes/todo.md");
        picker.clear();
        picker.move_by(-5, 10);
        assert_eq!(picker.selected, 0);
        picker.move_by(99, 10);
        assert_eq!(picker.selected, picker.hits.len() - 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn empty_query_lists_every_file() {
        let root = temp_dir("empty");
        fs::write(root.join("b.md"), "").unwrap();
        fs::write(root.join("a.md"), "").unwrap();
        let picker = Picker::new(root.clone(), false, Vec::new());
        let names: Vec<&str> = picker.hits.iter().map(|h| picker.display(h)).collect();
        assert_eq!(names, vec!["a.md", "b.md"]);
        let _ = fs::remove_dir_all(root);
    }
}
