use crossterm::style::Color;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub reverse: bool,
}

impl Style {
    pub const PLAIN: Style = Style {
        fg: None,
        bg: None,
        bold: false,
        dim: false,
        italic: false,
        underline: false,
        reverse: false,
    };

    pub const fn fg(c: Color) -> Style {
        Style {
            fg: Some(c),
            ..Style::PLAIN
        }
    }

    /// Overlay `other` on top of `self`, keeping anything `other` leaves unset.
    pub fn patch(self, other: Style) -> Style {
        Style {
            fg: other.fg.or(self.fg),
            bg: other.bg.or(self.bg),
            bold: self.bold || other.bold,
            dim: self.dim || other.dim,
            italic: self.italic || other.italic,
            underline: self.underline || other.underline,
            reverse: self.reverse || other.reverse,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub h1: Style,
    pub heading: Style,
    pub marker: Style,
    pub quote: Style,
    pub code: Style,
    pub code_block: Style,
    pub link: Style,
    pub image: Style,
    pub bold: Style,
    pub italic: Style,
    pub strike: Style,
    pub check: Style,
    pub rule: Style,
    pub line_number: Style,
    pub status: Style,
    pub status_accent: Style,
    pub selection: Style,
    pub found: Style,
    pub picker_selected: Style,
    pub picker_match: Style,
}

impl Default for Theme {
    /// ANSI colors only, so the editor inherits whatever the terminal theme is.
    fn default() -> Theme {
        Theme {
            h1: Style::fg(Color::Cyan).patch(Style {
                bold: true,
                underline: true,
                ..Style::PLAIN
            }),
            heading: Style::fg(Color::Cyan).patch(Style {
                bold: true,
                ..Style::PLAIN
            }),
            marker: Style::fg(Color::DarkGrey),
            quote: Style::fg(Color::Green).patch(Style {
                italic: true,
                ..Style::PLAIN
            }),
            code: Style::fg(Color::Yellow),
            code_block: Style::fg(Color::Yellow),
            link: Style::fg(Color::Blue).patch(Style {
                underline: true,
                ..Style::PLAIN
            }),
            image: Style::fg(Color::Magenta).patch(Style {
                underline: true,
                ..Style::PLAIN
            }),
            bold: Style {
                bold: true,
                ..Style::PLAIN
            },
            italic: Style {
                italic: true,
                ..Style::PLAIN
            },
            strike: Style {
                dim: true,
                ..Style::PLAIN
            },
            check: Style::fg(Color::Green).patch(Style {
                bold: true,
                ..Style::PLAIN
            }),
            rule: Style::fg(Color::DarkGrey),
            line_number: Style::fg(Color::DarkGrey),
            status: Style {
                reverse: true,
                ..Style::PLAIN
            },
            status_accent: Style {
                reverse: true,
                bold: true,
                ..Style::PLAIN
            },
            selection: Style {
                reverse: true,
                ..Style::PLAIN
            },
            found: Style::fg(Color::Yellow).patch(Style {
                reverse: true,
                ..Style::PLAIN
            }),
            picker_selected: Style {
                bold: true,
                ..Style::PLAIN
            },
            picker_match: Style {
                bold: true,
                underline: true,
                ..Style::PLAIN
            },
        }
    }
}
