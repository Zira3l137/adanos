//! Adanos: a content workbench for Gothic. It runs a game's scripts the way the engine does and
//! shows what they make: every item, NPC and dialogue, with their lines and what they carry.
//!
//! ```text
//! adanos [GAME FOLDER] [--mod ID]
//! ```

// No console window behind Adanos on Windows, except in debug builds where its log helps.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod appearance;
mod browser;
mod conflicts;
mod detail;
mod prefs;
mod save_editor;
mod saves;
mod settings;
mod translator;
mod voice;
mod workspace;

use std::borrow::Cow;
use std::path::PathBuf;

use clap::Parser;
use gpui_kit::AppContext as _;
use gpui_kit::AssetSource;
use gpui_kit::SharedString;
use gpui_kit::WindowBounds;
use gpui_kit::WindowOptions;
use gpui_kit::component::TitleBar;
use gpui_kit::px;
use gpui_kit::size;

use crate::workspace::Startup;
use crate::workspace::Workspace;

/// A content workbench for Gothic: its items, NPCs and dialogues, from the game's own scripts.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// A Gothic folder to open, the one holding `Data` and `_work`.
    game: Option<PathBuf>,
    /// A mod to open it with, by the name of its `.ini` in `System`.
    #[arg(long = "mod", value_name = "ID", requires = "game")]
    with_mod: Option<String>,
}

gpui_kit::assets::icon_assets!(
    AdanosIcons,
    [
        ArrowLeft,
        ArrowRight,
        Backpack,
        BookOpen,
        ChevronRight,
        CircleAlert,
        FileText,
        FolderOpen,
        HardDrive,
        Gem,
        Layers,
        MessageSquareText,
        Mic,
        Moon,
        Palette,
        Play,
        RefreshCw,
        RotateCcw,
        Save,
        ScrollText,
        Search,
        Settings,
        Shapes,
        Shirt,
        Square,
        Sun,
        Sword,
        Trash,
        Users,
        X
    ]
);

struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        match AdanosIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(AdanosIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Where crashes are described. A window app that panics on Windows just disappears, so this is
/// the only trace it leaves.
fn crash_log() -> PathBuf {
    std::env::temp_dir().join("adanos").join("crash.log")
}

/// Adds each panic to the crash log. Every one is kept: a panic inside a window procedure is
/// followed by a second, "panic in a function that cannot unwind", and only the first says what
/// went wrong.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write as _;
        let path = crash_log();
        let thread = std::thread::current();
        let report = format!(
            "adanos {} panicked at {} on thread {}\n{info}\n\n{}\n\n",
            env!("CARGO_PKG_VERSION"),
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            thread.name().unwrap_or("<unnamed>"),
            std::backtrace::Backtrace::force_capture(),
        );
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
        if let Ok(mut file) = file {
            let _ = file.write_all(report.as_bytes());
        }
        default(info);
    }));
}

fn main() {
    log_panics();
    // In release builds on Windows the program has no console of its own, so `--help` goes to the
    // terminal it was started from, if any.
    #[cfg(windows)]
    attach_console();

    let cli = Cli::parse();
    let startup = match cli.game {
        Some(path) => Startup::Open { path, with_mod: cli.with_mod },
        None => Startup::Welcome,
    };

    gpui_kit::application().with_assets(Assets).run(move |cx| {
        gpui_kit::init(cx);
        cx.set_global(prefs::Prefs::load());
        cx.set_global(voice::Voices::default());
        actions::bind(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1360.), px(860.)), cx)),
            titlebar: Some(TitleBar::title_bar_options()),
            window_min_size: Some(size(px(860.), px(520.))),
            app_id: Some("adanos".into()),
            ..WindowOptions::default()
        };
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            appearance::apply(window, cx);
            cx.new(|cx| Workspace::new(startup, window, cx))
        });
        if let Err(error) = opened {
            eprintln!("adanos: cannot open the window: {error:#}");
            cx.quit();
        }
        cx.activate(true);
    });
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn attach_console() {
    use windows::Win32::System::Console::ATTACH_PARENT_PROCESS;
    use windows::Win32::System::Console::AttachConsole;
    // SAFETY: a plain request about this process; it fails harmlessly when there is no parent
    // console or one is attached already.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}
