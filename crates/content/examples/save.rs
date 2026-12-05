//! Opens a save the way Adanos does and says what the hero is and carries, to check the reading
//! without the window. With `--rewrite`, also writes it back unchanged into a copy beside it and
//! checks that the copy reads the same.
//!
//! ```text
//! cargo run --release -p adanos-content --example save -- "C:\Games\Gothic II\Saves\savegame1" [--rewrite]
//! ```
#![allow(clippy::print_stdout)]

use std::path::Path;
use std::process::ExitCode;

use adanos_content::save::Save;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(folder) = args.first() else {
        eprintln!("usage: save <save folder> [--rewrite]");
        return ExitCode::from(2);
    };
    match run(Path::new(folder), args.iter().any(|a| a == "--rewrite")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", error.report());
            ExitCode::FAILURE
        }
    }
}

fn run(folder: &Path, rewrite: bool) -> Result<(), adanos_content::Error> {
    let started = std::time::Instant::now();
    let save = Save::open(folder)?;
    let (info, data) = (&save.save.info, &save.save.data);
    println!(
        "{:?} in {}, day {} {:02}:{:02}, {:?}, read in {:.2?}",
        info.title,
        info.world,
        info.day,
        info.hour,
        info.minute,
        save.game(),
        started.elapsed()
    );
    println!(
        "{} variables, {} dialogues ({} told), {} quest log topics",
        data.symbols.len(),
        data.infos.len(),
        data.infos.iter().filter(|i| i.told).count(),
        data.log.len()
    );
    match save.hero() {
        Some(hero) => {
            println!(
                "hero {}: level {}, {} / {} xp, {} learning points, guild {}, attributes {:?}",
                hero.instance,
                hero.level,
                hero.xp,
                hero.xp_next_level,
                hero.lp,
                hero.guild,
                hero.attributes
            );
            for stack in save.inventory() {
                let equipped = if stack.equipped { " (equipped)" } else { "" };
                println!("  {} × {}{equipped}", stack.instance, stack.amount);
            }
        }
        None => println!("no hero in {}", info.world),
    }

    if rewrite {
        let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let copy = folder.with_file_name(format!("{name}.adanos-check"));
        let _ = std::fs::remove_dir_all(&copy);
        copy_dir(folder, &copy)?;
        let mut copied = Save::open(&copy)?;
        // Marks the world as changed, so that it is written too.
        let _ = copied.hero_mut();
        copied.write()?;
        let again = Save::open(&copy)?;
        let same = again.save.info == save.save.info
            && again.save.data == save.save.data
            && again.world == save.world;
        println!(
            "rewritten into {}: {}",
            copy.display(),
            if same { "the same" } else { "DIFFERENT" }
        );
        let _ = std::fs::remove_dir_all(&copy);
        let _ = std::fs::remove_dir_all(copy.with_file_name(format!("{name}.adanos-check.bak")));
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), adanos_content::Error> {
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| adanos_content::Error::Write { path, source }
    };
    std::fs::create_dir_all(to).map_err(io(to))?;
    for entry in std::fs::read_dir(from).map_err(io(from))?.flatten() {
        if entry.path().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).map_err(io(to))?;
        }
    }
    Ok(())
}
