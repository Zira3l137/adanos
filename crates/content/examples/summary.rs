//! Loads a game the way Adanos does and says what it found, to check the loading without the
//! window.
//!
//! ```text
//! cargo run --release -p adanos-content --example summary -- "C:\Games\Gothic II" [mod id] [NAME]
//! ```
#![allow(clippy::print_stdout)]

use std::process::ExitCode;

use adanos_content::Content;
use adanos_content::Game;
use adanos_content::Kind;
use adanos_content::Speaker;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(root) = args.first() else {
        eprintln!("usage: summary <game folder> [mod id] [instance name]");
        return ExitCode::from(2);
    };
    match run(root, args.get(1).map(String::as_str), args.get(2).map(String::as_str)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", error.report());
            ExitCode::FAILURE
        }
    }
}

fn run(root: &str, mod_id: Option<&str>, show: Option<&str>) -> Result<(), adanos_content::Error> {
    let game = Game::open(root)?;
    println!(
        "{}: {} archives, mods: {:?}",
        game.name(),
        game.archives.len(),
        game.mods.iter().map(|m| &m.id).collect::<Vec<_>>()
    );
    let with = mod_id.filter(|id| !id.is_empty()).and_then(|id| game.find_mod(id));
    let started = std::time::Instant::now();
    let files = game.mount(with)?;
    let content = Content::load(&files, None)?;
    println!(
        "loaded in {:?}: {} entries; texts in {}; scripts from {}; library {}",
        started.elapsed(),
        content.entries.len(),
        content.codepage,
        if content.scripts_in_archive { "an archive" } else { "the folder" },
        if content.has_library { "found" } else { "missing" },
    );
    for class in &content.classes {
        let failed = class.entries.iter().filter(|&&i| content.entry(i).error.is_some()).count();
        println!("  {:<20} {:>6} ({failed} stopped early)", class.name, class.entries.len());
    }
    let lines: usize =
        content.entries.iter().filter_map(|e| e.dialogue.as_ref()).map(|d| d.lines.len()).sum();
    let unknown = content
        .entries
        .iter()
        .filter_map(|e| e.dialogue.as_ref())
        .flat_map(|d| &d.lines)
        .filter(|l| content.said(l).is_none())
        .count();
    println!("  {lines} spoken lines, {unknown} without text");
    for kind in [Kind::Item, Kind::Npc, Kind::Dialogue] {
        if let Some(class) = content.class_of_kind(kind) {
            let first: Vec<String> =
                class.entries.iter().take(3).map(|&i| content.label(i)).collect();
            println!("  {kind:?}: {first:?}");
        }
    }
    if let Some(index) = show.and_then(|name| content.by_name(name)) {
        let entry = content.entry(index);
        println!("\n{} — {}", entry.name, content.label(index));
        for member in &entry.members {
            println!("  {:<20} {:?}", member.name, member.values);
        }
        if let Some(npc) = &entry.npc {
            println!(
                "  inventory {:?}",
                npc.inventory
                    .iter()
                    .map(|&(i, n)| (content.by_symbol(i).map(|e| content.label(e)), n))
                    .collect::<Vec<_>>()
            );
            println!("  body {:?} visual {:?}", npc.body, npc.visual);
            println!(
                "  dialogues {:?}",
                npc.dialogues.iter().map(|&d| content.label(d)).collect::<Vec<_>>()
            );
        }
        if let Some(dialogue) = &entry.dialogue {
            for line in &dialogue.lines {
                let who = match &line.speaker {
                    Speaker::Npc => "NPC",
                    Speaker::Hero => "Hero",
                    Speaker::Other(n) => n,
                };
                let said = content.said(line);
                println!(
                    "  {who}: {} [{}]",
                    said.map_or(String::from("?"), |s| content.text(&s.text)),
                    said.map_or("", |s| s.voice.as_str())
                );
            }
            for choice in &dialogue.choices {
                println!(
                    "  > {} ({}, {} lines)",
                    content.text(&choice.text),
                    choice.function,
                    choice.lines.len()
                );
            }
        }
        if let Some(error) = &entry.error {
            println!("  stopped early: {error}");
        }
    }
    Ok(())
}
