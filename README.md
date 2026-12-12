# text-editor

A Rust TUI for editing text and markdown

![text-editor in a terminal](preview.png)

## Why this exists

Every terminal editor treats a paragraph as one long line, so prose runs off the
right edge and the arrow keys jump to the next paragraph because they move by
logical line. This editor reflows the text to the window width and moves the
cursor one screen row at a time, so writing prose in a terminal feels like
writing in a GUI editor. Markdown files open rendered, everything else opens as
plain text, and F2 switches any file either way.

## How it works

The buffer is a list of lines of characters, indexed by character rather than
byte, so cursor positions stay meaningful with non-ASCII text. A renderer turns
each line into glyphs, and every glyph remembers the source character it came
from. Hidden markdown markers emit no glyph, so the painted line is shorter than
the source, yet each painted cell still knows its origin.

The layout breaks each painted line into visual rows at word boundaries and
records the source column where each row starts. Cursor movement converts
between buffer position and screen row in both directions, which is what makes
Up and Down move by row and Home and End act on the row you can see. Nothing
ever scrolls horizontally, and a word wider than the window is broken.

The line holding the cursor is always painted as raw source, so a hidden marker
can never make an edit ambiguous. Every other line goes through the markdown
renderer: heading hashes disappear, emphasis markers vanish, bullets become
dots, a checked box gains a colored x, links keep their text and drop the URL,
quotes get a bar, and rules become a line. A file with a markdown extension
opens rendered and everything else opens plain; F2 or Alt+M switches any file
either way, and the choice is remembered per file in
`~/.config/text-editor/state`. A markdown file you deliberately put in raw mode
stays raw when you reopen it.

Layout is cached by buffer version and window width, and moving the cursor
re-renders only the line it left and the line it entered, so navigation stays
instant in large files. Alt+Z narrows the text to 80 cells, hides the line
numbers, and removes the status bar, leaving only a transient message line for
saves and errors.

Ctrl+P opens a fuzzy finder rooted at the folder of the current file: typing
filters paths by subsequence, Enter opens the selection, and Esc returns to the
text. Dotfiles and heavy directories stay out of the way until F4, and
`finder-ignore` changes which names count as heavy. Jumping between notes never
needs a file tree or a typed path.

F6 renames or moves the current file. Relative paths resolve against the file's
folder, and the buffer follows the new name.

Ctrl+F finds, Ctrl+H replaces. Enter replaces the next match, Ctrl+A replaces
all in one undo step, and Esc closes the panel. Matching is case-insensitive,
and replacement never overlaps.

The file on disk is never rewrapped on save, because wrapping is a screen
decision and rewriting the file to match the window would make every later diff
noisy. A file keeps its line endings too: CRLF files stay CRLF and LF files stay
LF, so editing a Windows file does not rewrite every line. F1 shows every key,
and save is manual by default so a file cannot change under you.

## Usage

```text
text-editor [OPTIONS] [FILE]

Arguments:
  [FILE]  File to edit, or - to read stdin

Options:
  -m, --markdown         Start with markdown rendering on
  -p, --plain            Start with markdown rendering off
      --line-numbers     Show source line numbers
      --no-line-numbers  Hide source line numbers
  -r, --readonly         Open the file without allowing edits
      --autosave <N>     Save after N seconds without typing, 0 disables
  -l, --line <N>         Place the cursor on line N
  -h, --help             Print help
  -V, --version          Print version
```

```bash
text-editor notes.md
text-editor notes.md --line 40
text-editor --plain draft.md
text-editor --readonly README.md
printf 'piped text\n' | text-editor -
```

## Config

`~/.config/text-editor/config.toml`

```toml
line-numbers = true
autosave = 0
tab-width = 4
finder-ignore = "target, node_modules, dist, build, __pycache__"
```

Every flag overrides the config for that session, and nothing a flag changes is
written back to the config. `finder-ignore` replaces the skip list entirely, so
an empty value makes the finder scan everything by default.

## Installation

**Requirements:** Rust 1.85+.

```bash
cargo install --git https://github.com/batusaribay/text-editor.git --locked
```

## License

This project is licensed under the [MIT License](LICENSE).
