//! Takes a game's texts out into a `.po` file, or puts a translated one back, as Adanos does,
//! without the window.
//!
//! ```text
//! cargo run --release -p adanos-content --example translate -- <game> [--mod <id>] export <file.po>
//! cargo run --release -p adanos-content --example translate -- <game> [--mod <id>] install <file.po> <name> [<code page>]
//! ```
#![allow(clippy::print_stdout)]

use std::process::ExitCode;

use adanos_content::Codepage;
use adanos_content::Content;
use adanos_content::Error;
use adanos_content::Game;
use adanos_content::translation::Install;
use adanos_content::translation::Sources;
use adanos_content::translation::Translations;
use adanos_content::translation::to_po;
use adanos_content::translation::translate;

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let with_mod = args.iter().position(|a| a == "--mod").map(|at| {
        let id = args.get(at + 1).cloned().unwrap_or_default();
        args.drain(at..(at + 2).min(args.len()));
        id
    });
    match run(&args, with_mod.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String], with_mod: Option<&str>) -> Result<(), String> {
    let report = |e: Error| e.report();
    let [root, command, file, rest @ ..] = args else {
        return Err("usage: translate <game> [--mod <id>] export <file.po> | install <file.po> <name> [<code page>]".into());
    };
    let game = Game::open(root).map_err(report)?;
    let chosen = match with_mod {
        Some(id) => Some(game.find_mod(id).ok_or(format!("no mod {id}"))?),
        None => None,
    };
    let files = game.mount(chosen).map_err(report)?;
    let codepage = Content::load(&files, None).map_err(report)?.codepage;
    let sources = Sources::load(&files).map_err(report)?;
    let texts = sources.texts(codepage);
    println!(
        "{} texts, {} of them not surely shown, in {codepage}",
        texts.len(),
        texts.iter().filter(|t| !t.sure).count()
    );

    match command.as_str() {
        "export" => {
            let po = to_po(&texts, &Translations::default(), &game.name(), codepage);
            std::fs::write(file, po).map_err(|e| e.to_string())?;
            println!("written to {file}");
        }
        "install" => {
            let [name, rest @ ..] = rest else { return Err("install needs a name".into()) };
            let target = match rest.first() {
                Some(id) => Codepage::from_id(id).ok_or(format!("no code page {id}"))?,
                None => codepage,
            };
            let po = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
            let translations = Translations::from_po(&po).map_err(|e| format!("{file}: {e}"))?;
            println!(
                "{} translations, {} of texts the game does not have",
                translations.len(),
                translations.unmatched(&texts)
            );
            let done = translate(&sources, &texts, &translations, target).map_err(report)?;
            let install = Install::new(&game, chosen, name);
            install.write(&done.files, game.version()).map_err(report)?;
            println!(
                "{} texts translated, {} left out for letters {target} lacks, written to {}",
                done.texts,
                done.unwritable.len(),
                install.archive.display()
            );
        }
        other => return Err(format!("no command {other}")),
    }
    Ok(())
}
