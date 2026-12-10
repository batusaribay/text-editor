use std::fs;
use std::path::{Path, PathBuf};

pub fn config_dir() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("text-editor");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config").join("text-editor")
}

#[derive(Clone, Debug)]
pub struct Config {
    pub line_numbers: bool,
    pub autosave: u64,
    pub tab_width: usize,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            line_numbers: false,
            autosave: 0,
            tab_width: 4,
        }
    }
}

impl Config {
    pub fn load() -> Config {
        let mut cfg = Config::default();
        let path = config_dir().join("config.toml");
        let Ok(text) = fs::read_to_string(&path) else {
            cfg.write_default();
            return cfg;
        };
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim().trim_matches('"');
            match key {
                "line-numbers" => cfg.line_numbers = parse_bool(value),
                "autosave" => cfg.autosave = value.parse().unwrap_or(0),
                "tab-width" => {
                    cfg.tab_width = value.parse().unwrap_or(4).clamp(1, 16);
                }
                _ => {}
            }
        }
        cfg
    }

    fn write_default(&self) {
        let dir = config_dir();
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let text = "\
# text-editor configuration, every key is optional.

# show source line numbers in a gutter
line-numbers = false

# save automatically after this many seconds of inactivity, 0 disables it
autosave = 0

# spaces inserted by the Tab key, and the width tabs are expanded to
tab-width = 4
";
        let _ = fs::write(dir.join("config.toml"), text);
    }
}

fn parse_bool(v: &str) -> bool {
    matches!(v, "true" | "yes" | "on" | "1")
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub markdown: bool,
}

#[derive(Default)]
pub struct State {
    pub entries: Vec<Entry>,
}

impl State {
    pub fn load() -> State {
        let mut state = State::default();
        let Ok(text) = fs::read_to_string(config_dir().join("state")) else {
            return state;
        };
        for line in text.lines() {
            let mut parts = line.rsplitn(4, '\t');
            let markdown = parts.next().map(|v| v == "md").unwrap_or(false);
            let col = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let row = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let Some(path) = parts.next() else { continue };
            if path.is_empty() {
                continue;
            }
            state.entries.push(Entry {
                path: PathBuf::from(path),
                line: row,
                col,
                markdown,
            });
        }
        state
    }

    pub fn get(&self, path: &Path) -> Option<&Entry> {
        self.entries.iter().find(|e| e.path == path)
    }

    pub fn put(&mut self, entry: Entry) {
        self.entries.retain(|e| e.path != entry.path);
        self.entries.push(entry);
        if self.entries.len() > 200 {
            let drop = self.entries.len() - 200;
            self.entries.drain(0..drop);
        }
    }

    pub fn save(&self) {
        let dir = config_dir();
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let mut text = String::new();
        for e in &self.entries {
            text.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                e.path.to_string_lossy(),
                e.line,
                e.col,
                if e.markdown { "md" } else { "txt" }
            ));
        }
        let _ = fs::write(dir.join("state"), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrips_paths_with_spaces() {
        let mut s = State::default();
        s.put(Entry {
            path: PathBuf::from("/tmp/my notes.md"),
            line: 4,
            col: 7,
            markdown: true,
        });
        let line = format!(
            "{}\t{}\t{}\t{}",
            s.entries[0].path.to_string_lossy(),
            4,
            7,
            "md"
        );
        let mut parts = line.rsplitn(4, '\t');
        assert_eq!(parts.next(), Some("md"));
        assert_eq!(parts.next(), Some("7"));
        assert_eq!(parts.next(), Some("4"));
        assert_eq!(parts.next(), Some("/tmp/my notes.md"));
    }

    #[test]
    fn bools() {
        assert!(parse_bool("true"));
        assert!(!parse_bool("false"));
    }
}
