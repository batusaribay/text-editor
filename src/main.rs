mod app;
mod buffer;
mod config;
mod draw;
mod layout;
mod markdown;
mod picker;
mod theme;

use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    self, BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen,
    LeaveAlternateScreen,
};

use app::App;
use draw::Painter;

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Opts {
    path: Option<String>,
    line: Option<usize>,
    markdown: bool,
    plain: bool,
    readonly: bool,
    line_numbers: Option<bool>,
    autosave: Option<u64>,
}

enum Parsed {
    Run(Opts),
    Help,
    Version,
}

fn main() -> ExitCode {
    let opts = match parse_args(std::env::args().skip(1)) {
        Ok(Parsed::Help) => {
            print_help();
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Version) => {
            println!("text-editor {VERSION}");
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Run(opts)) => opts,
        Err(msg) => {
            eprintln!("text-editor: {msg}");
            eprintln!("try 'text-editor --help'");
            return ExitCode::from(2);
        }
    };

    match run(opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("text-editor: {e}");
            ExitCode::from(1)
        }
    }
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Parsed, String> {
    let mut opts = Opts {
        path: None,
        line: None,
        markdown: false,
        plain: false,
        readonly: false,
        line_numbers: None,
        autosave: None,
    };
    let mut args = args.peekable();
    let mut positional_only = false;
    while let Some(arg) = args.next() {
        if !positional_only && arg == "--" {
            positional_only = true;
            continue;
        }
        if !positional_only && arg.starts_with('-') && arg != "-" {
            let (flag, inline) = match arg.split_once('=') {
                Some((f, v)) => (f, Some(v.to_string())),
                None => (arg.as_str(), None),
            };
            let mut value = |name: &str| -> Result<String, String> {
                if let Some(v) = inline.clone() {
                    return Ok(v);
                }
                args.next().ok_or_else(|| format!("{name} needs a value"))
            };
            match flag {
                "-h" | "--help" => return Ok(Parsed::Help),
                "-V" | "--version" => return Ok(Parsed::Version),
                "-m" | "--markdown" => opts.markdown = true,
                "-p" | "--plain" => opts.plain = true,
                "-r" | "--readonly" => opts.readonly = true,
                "--line-numbers" => {
                    if opts.line_numbers == Some(false) {
                        return Err(
                            "--line-numbers and --no-line-numbers cannot be used together"
                                .to_string(),
                        );
                    }
                    opts.line_numbers = Some(true);
                }
                "--no-line-numbers" => {
                    if opts.line_numbers == Some(true) {
                        return Err(
                            "--line-numbers and --no-line-numbers cannot be used together"
                                .to_string(),
                        );
                    }
                    opts.line_numbers = Some(false);
                }
                "--autosave" => {
                    let v = value("--autosave")?;
                    let n: u64 = v
                        .parse()
                        .map_err(|_| format!("invalid autosave value: {v}"))?;
                    opts.autosave = Some(n);
                }
                "-l" | "--line" => {
                    let v = value("--line")?;
                    let n: usize = v.parse().map_err(|_| format!("invalid line number: {v}"))?;
                    if n == 0 {
                        return Err("line numbers start at 1".to_string());
                    }
                    opts.line = Some(n);
                }
                other => return Err(format!("unknown option: {other}")),
            }
            continue;
        }
        if opts.path.is_some() {
            return Err("only one file can be opened at a time".to_string());
        }
        opts.path = Some(arg);
    }
    if opts.markdown && opts.plain {
        return Err("--markdown and --plain cannot be used together".to_string());
    }
    Ok(Parsed::Run(opts))
}

fn print_help() {
    println!("A Rust CLI for editing text and markdown");
    println!();
    println!("Usage: text-editor [OPTIONS] [FILE]");
    println!();
    println!("Arguments:");
    println!("  [FILE]  File to edit, or - to read stdin");
    println!();
    println!("Options:");
    println!("  -m, --markdown         Start with markdown rendering on");
    println!("  -p, --plain            Start with markdown rendering off");
    println!("      --line-numbers     Show source line numbers");
    println!("      --no-line-numbers  Hide source line numbers");
    println!("  -r, --readonly         Open the file without allowing edits");
    println!("      --autosave <N>     Save after N seconds without typing, 0 disables");
    println!("  -l, --line <N>         Place the cursor on line N");
    println!("  -h, --help             Print help");
    println!("  -V, --version          Print version");
}

fn run(opts: Opts) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "stdout is not a terminal, run text-editor in a terminal",
        ));
    }
    let mut initial = None;
    let mut path = None;
    match opts.path.as_deref() {
        Some("-") => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text)?;
            initial = Some(text);
        }
        Some(p) => path = Some(PathBuf::from(p)),
        None => {}
    }

    let mode = if opts.markdown {
        Some(true)
    } else if opts.plain {
        Some(false)
    } else {
        None
    };

    let mut app = App::new(
        path,
        initial,
        opts.line,
        mode,
        opts.readonly,
        opts.line_numbers,
        opts.autosave,
    )?;
    let mut painter = Painter::new();

    terminal::enable_raw_mode()?;
    if let Err(e) = execute!(
        painter.out(),
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableMouseCapture,
        Hide
    ) {
        let _ = terminal::disable_raw_mode();
        return Err(e);
    }

    install_panic_hook();

    let result = event_loop(&mut app, &mut painter);

    let _ = execute!(
        painter.out(),
        DisableMouseCapture,
        DisableBracketedPaste,
        Show,
        LeaveAlternateScreen
    );
    let _ = terminal::disable_raw_mode();
    result
}

fn install_panic_hook() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(
            io::stdout(),
            DisableMouseCapture,
            DisableBracketedPaste,
            Show,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
        hook(info);
    }));
}

fn event_loop(app: &mut App, painter: &mut Painter) -> io::Result<()> {
    let mut dirty = true;
    while app.running {
        if dirty {
            let (w, h) = terminal::size()?;
            execute!(painter.out(), BeginSynchronizedUpdate)?;
            draw::draw(app, painter, w, h)?;
            if let Some(raw) = app.take_raw() {
                painter.reset_state();
                painter.out().write_all(raw.as_bytes())?;
            }
            match app.caret {
                Some((x, y)) => execute!(painter.out(), MoveTo(x, y), Show)?,
                None => execute!(painter.out(), Hide)?,
            }
            painter.reset_state();
            execute!(painter.out(), EndSynchronizedUpdate)?;
            painter.flush()?;
            dirty = false;
        }

        if !app.running {
            break;
        }
        if !event::poll(Duration::from_millis(250))? {
            if app.tick() {
                dirty = true;
            }
            continue;
        }
        match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => app.on_key(k),
            Event::Mouse(m) => app.on_mouse(m),
            Event::Paste(text) => app.insert_str(&text),
            _ => {}
        }
        dirty = true;
    }
    Ok(())
}
