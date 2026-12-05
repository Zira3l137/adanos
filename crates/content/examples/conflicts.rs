//! Says what a game, with a mod or without, loads, and where its archives overlap, as Adanos's
//! conflicts view does, without the window.
//!
//! ```text
//! cargo run --release -p adanos-content --example conflicts -- <game> [--mod <id>]
//! ```
#![allow(clippy::print_stdout)]

use std::process::ExitCode;

use adanos_content::Game;
use adanos_content::conflicts::check;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(root) = args.first() else {
        eprintln!("usage: conflicts <game> [--mod <id>]");
        return ExitCode::from(2);
    };
    let with_mod = args.iter().position(|a| a == "--mod").and_then(|at| args.get(at + 1));
    let result = Game::open(root).and_then(|game| {
        let chosen = with_mod.and_then(|id| game.find_mod(id));
        let started = std::time::Instant::now();
        let report = check(&game, chosen)?;
        println!("checked in {:.2?}", started.elapsed());
        Ok(report)
    });
    let report = match result {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{}", error.report());
            return ExitCode::FAILURE;
        }
    };
    for archive in &report.archives {
        println!(
            "{:<32} {:>7} files: {:>6} own, {:>6} taken over others, {:>6} lost to others",
            archive.name(),
            archive.files,
            archive.own,
            archive.taken,
            archive.lost
        );
    }
    println!("{} files in more than one archive", report.overlaps.len());
    for overlap in report.overlaps.iter().take(20) {
        let names: Vec<String> =
            overlap.archives.iter().map(|&a| report.archives[a].name()).collect();
        let tie = if overlap.tie { " (as old as the next)" } else { "" };
        let same = if overlap.identical { " (the same file)" } else { "" };
        println!("  {:?} {}: {}{tie}{same}", overlap.risk, overlap.path, names.join(" over "));
    }
    for diff in &report.scripts {
        println!(
            "{} from {} replaces {}'s: {} added, {} gone, {} changed",
            diff.path,
            report.archives[diff.taken].name(),
            report.archives[diff.replaced].name(),
            diff.added.len(),
            diff.removed.len(),
            diff.changed.len()
        );
        for change in diff.changed.iter().take(10) {
            println!("    changed {} {}", change.kind, change.name);
        }
    }
    println!("{} loose files the archives hide", report.shadowed.len());
    ExitCode::SUCCESS
}
