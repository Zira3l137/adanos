//! What each archive a game loads brings, and where two of them bring the same file: which one
//! the engine takes, and what the others lose. For compiled scripts, which are taken whole, what
//! the one taken changes in the code of the ones it replaces.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::hash::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use zenkit::daedalus::Instruction;
use zenkit::daedalus::Script;
use zenkit::daedalus::SymbolKind;
use zenkit::vfs::DiskInfo;
use zenkit::vfs::Overwrite;
use zenkit::vfs::Vfs;

use crate::Error;
use crate::Game;
use crate::Mod;
use crate::game::child;

/// How much it matters which copy of a file the engine takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Risk {
    /// Compiled scripts and the spoken lines: taken whole, so one archive's quests, items and
    /// dialogues replace another's.
    Scripts,
    /// Worlds: one archive's world replaces another's with everything placed in it.
    World,
    /// Meshes, models and animations.
    Model,
    Texture,
    Sound,
    Other,
}

impl Risk {
    pub const ALL: [Risk; 6] =
        [Risk::Scripts, Risk::World, Risk::Model, Risk::Texture, Risk::Sound, Risk::Other];

    pub fn label(self) -> &'static str {
        match self {
            Self::Scripts => "Scripts",
            Self::World => "Worlds",
            Self::Model => "Models",
            Self::Texture => "Textures",
            Self::Sound => "Sounds",
            Self::Other => "Other",
        }
    }

    /// By a file's path in the archives.
    pub fn of(path: &str) -> Self {
        let path = path.to_ascii_uppercase();
        let extension = path.rsplit_once('.').map_or("", |(_, e)| e);
        match extension {
            "DAT" | "BIN" | "CSL" | "LSC" | "SRC" | "D" => Self::Scripts,
            "ZEN" => Self::World,
            "MSH" | "MRM" | "MDS" | "MSB" | "MDL" | "MDH" | "MDM" | "MMB" | "MAN" | "ASC"
            | "3DS" => Self::Model,
            "TEX" | "TGA" | "FNT" => Self::Texture,
            "WAV" | "OGG" | "MP3" | "SGT" | "STY" | "DLS" => Self::Sound,
            _ => Self::Other,
        }
    }
}

/// An archive the game loads.
#[derive(Debug, Clone, PartialEq)]
pub struct Archive {
    pub path: PathBuf,
    /// When it says it was made: of two archives with a file, the engine takes the newer one's.
    pub time: SystemTime,
    /// Whether it is the mod's, rather than one in `Data` that the game always loads.
    pub from_mod: bool,
    pub files: usize,
    /// Files no other archive has.
    pub own: usize,
    /// Files it has that others have too, where the engine takes its copy.
    pub taken: usize,
    /// Files it has that others have too, where the engine takes another's copy.
    pub lost: usize,
}

impl Archive {
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

/// A file more than one archive has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlap {
    /// Its path in the archives, like `_WORK/DATA/SCRIPTS/_COMPILED/GOTHIC.DAT`.
    pub path: String,
    pub risk: Risk,
    /// The archives that have it, by index, the one the engine takes first.
    pub archives: Vec<usize>,
    /// Whether the one taken is as old as the next, so that which one wins depends on the order
    /// the engine happens to find them in.
    pub tie: bool,
    /// Whether every copy is the same, byte for byte, so that it does not matter which is taken.
    pub identical: bool,
}

/// A symbol of the scripts, by name, with what it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Change {
    pub name: String,
    pub kind: &'static str,
}

/// How the scripts the engine takes differ from ones it does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptDiff {
    pub path: String,
    /// The archive whose scripts are taken, and the one whose are not, by index.
    pub taken: usize,
    pub replaced: usize,
    /// Only in the scripts taken.
    pub added: Vec<Change>,
    /// Only in the scripts replaced: what that archive's scripts have that the game loses.
    pub removed: Vec<Change>,
    /// In both, with other code or values.
    pub changed: Vec<Change>,
}

/// What a game, with a mod or without, loads, and where its archives overlap.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// In the order the engine weighs them: the newest first.
    pub archives: Vec<Archive>,
    /// The riskiest first.
    pub overlaps: Vec<Overlap>,
    pub scripts: Vec<ScriptDiff>,
    /// Files in the game's folder that an archive has too: the engine takes the archive's, and
    /// the loose file does nothing.
    pub shadowed: Vec<String>,
}

/// Looks through what the game loads with `with_mod`: the archives in `Data`, and the mod's.
pub fn check(game: &Game, with_mod: Option<&Mod>) -> Result<Report, Error> {
    let mut paths: Vec<(PathBuf, bool)> =
        game.archives.iter().map(|p| (p.clone(), false)).collect();
    if let Some(m) = with_mod {
        paths.extend(m.archives.iter().map(|p| (p.clone(), true)));
    }

    let mut archives = Vec::new();
    let mut mounted = Vec::new();
    for (mount_order, (path, from_mod)) in paths.into_iter().enumerate() {
        let failed = |source| Error::Archive { path: path.clone(), source };
        let time = DiskInfo::read(&path).map_err(failed)?.time;
        let mut vfs = Vfs::new();
        vfs.mount_disk(&path, Overwrite::All).map_err(failed)?;
        let files = vfs.files().count();
        archives.push((
            mount_order,
            Archive { path, time, from_mod, files, own: 0, taken: 0, lost: 0 },
        ));
        mounted.push(vfs);
    }
    // The engine mounts each archive over the ones before only where it is newer, so the newest
    // wins, and of archives as old, the first.
    let mut order: Vec<usize> = (0..archives.len()).collect();
    order.sort_by(|&a, &b| {
        archives[b].1.time.cmp(&archives[a].1.time).then(archives[a].0.cmp(&archives[b].0))
    });

    let mut by_path: HashMap<String, Vec<usize>> = HashMap::new();
    for (rank, &index) in order.iter().enumerate() {
        for node in mounted[index].files() {
            let path = node.path().trim_start_matches('/').to_ascii_uppercase();
            by_path.entry(path).or_default().push(rank);
        }
    }

    let mut ranked: Vec<Archive> = order.iter().map(|&i| archives[i].1.clone()).collect();
    let mut overlaps = Vec::new();
    for (path, holders) in &by_path {
        match holders[..] {
            [only] => ranked[only].own += 1,
            [first, ref rest @ ..] => {
                ranked[first].taken += 1;
                for &other in rest {
                    ranked[other].lost += 1;
                }
                let tie = ranked[first].time == ranked[rest[0]].time;
                let identical = identical(&mounted, &order, path, holders);
                overlaps.push(Overlap {
                    path: path.clone(),
                    risk: Risk::of(path),
                    archives: holders.clone(),
                    tie,
                    identical,
                });
            }
            [] => {}
        }
    }
    overlaps.sort_by(|a, b| (a.risk, &a.path).cmp(&(b.risk, &b.path)));

    let mut scripts = Vec::new();
    for overlap in overlaps.iter().filter(|o| o.path.ends_with(".DAT") && o.risk == Risk::Scripts) {
        let read = |rank: usize| -> Option<Script> {
            let node = mounted[order[rank]].resolve(&overlap.path)?;
            Script::from_bytes(node.try_data().ok()??).ok()
        };
        let Some(taken) = read(overlap.archives[0]) else { continue };
        for &other in &overlap.archives[1..] {
            let Some(replaced) = read(other) else { continue };
            let (added, removed, changed) = compare(&taken, &replaced);
            scripts.push(ScriptDiff {
                path: overlap.path.clone(),
                taken: overlap.archives[0],
                replaced: other,
                added,
                removed,
                changed,
            });
        }
    }

    let shadowed = shadowed(&game.root, &by_path);
    Ok(Report { archives: ranked, overlaps, scripts, shadowed })
}

/// Whether the archives of `ranks` hold the same bytes at `path`. Sizes are compared first, so
/// that most different files are told apart without being read.
fn identical(mounted: &[Vfs], order: &[usize], path: &str, ranks: &[usize]) -> bool {
    let nodes: Vec<_> = ranks.iter().filter_map(|&r| mounted[order[r]].resolve(path)).collect();
    if nodes.len() != ranks.len() || nodes.windows(2).any(|w| w[0].size() != w[1].size()) {
        return false;
    }
    let data: Vec<Option<&[u8]>> = nodes.iter().map(|n| n.try_data().ok().flatten()).collect();
    data.windows(2).all(|w| w[0].is_some() && w[0] == w[1])
}

/// Files under `_work` that an archive has too.
fn shadowed(root: &Path, in_archives: &HashMap<String, Vec<usize>>) -> Vec<String> {
    let Some(work) = child(root, "_work") else { return Vec::new() };
    let mut found = Vec::new();
    let mut stack = vec![(work, "_WORK".to_owned())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_uppercase();
            let path = format!("{prefix}/{name}");
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push((entry.path(), path)),
                Ok(_) if in_archives.contains_key(&path) => found.push(path),
                _ => {}
            }
        }
    }
    found.sort();
    found
}

/// What `taken` adds, lacks and changes against `replaced`, by the names of their symbols. Code is
/// compared by what it does, with the symbols it uses by name, since the same scripts compiled
/// again number them otherwise.
fn compare(taken: &Script, replaced: &Script) -> (Vec<Change>, Vec<Change>, Vec<Change>) {
    let ours = fingerprints(taken);
    let theirs = fingerprints(replaced);
    let mut added = BTreeSet::new();
    let mut changed = BTreeSet::new();
    for (name, (kind, print)) in &ours {
        match theirs.get(name) {
            None => added.insert(Change { name: name.clone(), kind }),
            Some((_, other)) if other != print => {
                changed.insert(Change { name: name.clone(), kind })
            }
            Some(_) => false,
        };
    }
    let removed: BTreeSet<Change> = (theirs.iter())
        .filter(|(name, _)| !ours.contains_key(*name))
        .map(|(name, (kind, _))| Change { name: name.clone(), kind })
        .collect();
    (added.into_iter().collect(), removed.into_iter().collect(), changed.into_iter().collect())
}

/// Each named symbol's kind and a hash of what it is: its type, values, and code.
fn fingerprints(script: &Script) -> HashMap<String, (&'static str, u64)> {
    let mut starts: Vec<(u32, u32)> = (0u32..)
        .zip(&script.symbols)
        .filter(|(_, s)| s.has_code())
        .filter_map(|(i, s)| Some((s.kind.address()?, i)))
        .collect();
    starts.sort_unstable();
    starts.dedup_by_key(|(address, _)| *address);
    let function_at: HashMap<u32, u32> = starts.iter().map(|&(a, i)| (a, i)).collect();
    let name = |index: u32| -> String {
        match script.symbol(index) {
            // Literals go by their value, since their names are numbers handed out in order.
            Some(s) if s.is_generated() => match &s.kind {
                SymbolKind::String(values) => format!("{values:?}"),
                other => format!("{other:?}"),
            },
            Some(s) => s.name.clone(),
            None => format!("#{index}"),
        }
    };

    let mut prints = HashMap::new();
    for symbol in &script.symbols {
        // Literals go with the code that uses them, and parameters and locals, named
        // `FUNCTION.NAME`, with their function.
        if symbol.is_generated() || (symbol.name.contains('.') && !symbol.is_member()) {
            continue;
        }
        let mut hasher = DefaultHasher::new();
        symbol.flags.bits().hash(&mut hasher);
        symbol.parent.map(name).hash(&mut hasher);
        let kind = match &symbol.kind {
            SymbolKind::Void => "void",
            SymbolKind::Int(values) => {
                values.hash(&mut hasher);
                if symbol.is_const() { "constant" } else { "variable" }
            }
            SymbolKind::Float(values) => {
                values.iter().map(|v| v.to_bits()).for_each(|v| v.hash(&mut hasher));
                if symbol.is_const() { "constant" } else { "variable" }
            }
            SymbolKind::String(values) => {
                values.hash(&mut hasher);
                if symbol.is_const() { "constant" } else { "variable" }
            }
            SymbolKind::Class { members, size, .. } => {
                (members, size).hash(&mut hasher);
                "class"
            }
            SymbolKind::Function { params, returns, .. } => {
                (params, format!("{returns:?}")).hash(&mut hasher);
                if symbol.is_external() { "external" } else { "function" }
            }
            SymbolKind::Prototype { .. } => "prototype",
            SymbolKind::Instance { .. } => "instance",
            SymbolKind::Member { data_type, count, offset } => {
                (format!("{data_type:?}"), count, offset).hash(&mut hasher);
                "member"
            }
        };
        if symbol.has_code()
            && let Some(start) = symbol.kind.address()
        {
            let end = starts.iter().map(|&(a, _)| a).find(|&a| a > start);
            let mut address = start;
            while end.is_none_or(|end| address < end) {
                let Ok(instruction) = script.instruction_at(address) else { break };
                hash_instruction(instruction, start, &function_at, &name, &mut hasher);
                address += instruction.size();
                if end.is_none() && matches!(instruction, Instruction::Return) {
                    break;
                }
            }
        }
        prints.insert(symbol.name.clone(), (kind, hasher.finish()));
    }
    prints
}

fn hash_instruction(
    instruction: Instruction,
    start: u32,
    function_at: &HashMap<u32, u32>,
    name: &impl Fn(u32) -> String,
    hasher: &mut DefaultHasher,
) {
    use Instruction::*;
    instruction.opcode().hash(hasher);
    match instruction {
        Call { address: target } => match function_at.get(&target) {
            Some(&function) => name(function).hash(hasher),
            None => target.hash(hasher),
        },
        CallExternal { symbol }
        | PushVar { symbol }
        | PushInstance { symbol }
        | SetInstance { symbol } => name(symbol).hash(hasher),
        PushArrayVar { symbol, index } => (name(symbol), index).hash(hasher),
        PushInt(value) => value.hash(hasher),
        // Jumps stay within the function, so they go by how far from its start they land.
        Jump { address: target } | JumpIfZero { address: target } => {
            i64::from(target).wrapping_sub(i64::from(start)).hash(hasher)
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use std::time::UNIX_EPOCH;

    use zenkit::GameVersion;
    use zenkit::daedalus::Symbol;
    use zenkit::daedalus::SymbolFlags;
    use zenkit::io::Writer;
    use zenkit::vfs::DiskOptions;
    use zenkit::vfs::Node;

    use super::*;

    const SCRIPTS: &str = "_WORK/DATA/SCRIPTS/_COMPILED/GOTHIC.DAT";

    fn archive(path: &Path, days: u64, files: &[(&str, &[u8])]) {
        let time = UNIX_EPOCH + Duration::from_secs(days * 86_400 + 1_000_000_000);
        let mut vfs = Vfs::new();
        for (file, data) in files {
            let (dir, name) = file.rsplit_once('/').unwrap();
            vfs.mkdir(dir).unwrap().insert(Node::file(name, data.to_vec(), time)).unwrap();
        }
        let mut options = DiskOptions::new(GameVersion::Gothic2);
        options.time = Some(time);
        vfs.write_disk(std::fs::File::create(path).unwrap(), &options).unwrap();
    }

    /// Scripts with a function `GREET` that prints `greeting`, and the constants in `extra`.
    fn scripts(greeting: &str, extra: &[&str]) -> Vec<u8> {
        use Instruction::*;
        let constant = |name: &str, kind: SymbolKind| {
            let mut symbol = Symbol::new(name, kind);
            symbol.flags |= SymbolFlags::CONST;
            symbol
        };
        let text = |value: &str| SymbolKind::String(vec![value.to_owned()]);
        let mut print = constant(
            "PRINT",
            SymbolKind::Function { params: 1, returns: Default::default(), address: 0 },
        );
        print.flags |= SymbolFlags::EXTERNAL;
        let mut code = Writer::new();
        for instruction in [PushVar { symbol: 4 }, CallExternal { symbol: 0 }, Return] {
            instruction.write(&mut code);
        }
        let mut symbols = vec![
            print,
            Symbol::new("PRINT.PAR0", text("")),
            constant(
                "GREET",
                SymbolKind::Function { params: 0, returns: Default::default(), address: 0 },
            ),
            constant("NAME_HERO", text("Hero")),
            constant("$10000", text(greeting)),
        ];
        symbols.extend(extra.iter().map(|name| constant(name, text("x"))));
        Script { symbols, code: code.into_inner(), ..Script::default() }.to_bytes().unwrap()
    }

    #[test]
    fn weighs_archives_as_the_engine_does() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Data/modvdf")).unwrap();
        std::fs::create_dir_all(root.join("System")).unwrap();
        std::fs::create_dir_all(root.join("_work/Data/Textures")).unwrap();
        std::fs::write(root.join("_work/Data/Textures/STONE.TEX"), b"loose").unwrap();

        let base = scripts("Hello", &["OLD_ONLY"]);
        let patched = scripts("Hi there", &["NEW_ONLY"]);
        archive(
            &root.join("Data/Base.vdf"),
            0,
            &[
                (SCRIPTS, &base),
                ("_WORK/DATA/TEXTURES/STONE.TEX", b"stone"),
                ("_WORK/DATA/TEXTURES/WOOD.TEX", b"wood"),
            ],
        );
        archive(
            &root.join("Data/Textures.vdf"),
            10,
            &[("_WORK/DATA/TEXTURES/STONE.TEX", b"better")],
        );
        archive(
            &root.join("Data/Same.vdf"),
            10,
            &[
                ("_WORK/DATA/TEXTURES/STONE.TEX", b"same day"),
                ("_WORK/DATA/TEXTURES/WOOD.TEX", b"wood"),
            ],
        );
        archive(&root.join("Data/modvdf/Quest.mod"), 5, &[(SCRIPTS, &patched)]);
        std::fs::write(root.join("System/Quest.ini"), "[FILES]\nVDF=Quest.mod\n").unwrap();

        let game = Game::open(root).unwrap();
        let report = check(&game, game.find_mod("quest")).unwrap();
        let names: Vec<String> = report.archives.iter().map(Archive::name).collect();
        assert_eq!(names, ["Same.vdf", "Textures.vdf", "Quest.mod", "Base.vdf"]);
        assert!(report.archives[2].from_mod);
        assert_eq!((report.archives[3].own, report.archives[3].lost), (0, 3));
        assert_eq!(report.archives[2].taken, 1);

        assert_eq!(report.overlaps.len(), 3);
        let scripts = &report.overlaps[0];
        assert_eq!(
            (scripts.path.as_str(), scripts.risk, scripts.tie),
            (SCRIPTS, Risk::Scripts, false)
        );
        assert_eq!(scripts.archives, [2, 3]);
        let stone = &report.overlaps[1];
        assert_eq!((stone.risk, stone.tie), (Risk::Texture, true));
        // Of two archives as old, the first mounted wins, as when the engine mounts them in turn.
        assert_eq!(stone.archives, [0, 1, 3]);
        assert!(!stone.identical);
        let wood = &report.overlaps[2];
        assert!(wood.identical && wood.path.ends_with("WOOD.TEX"));

        assert_eq!(report.scripts.len(), 1);
        let diff = &report.scripts[0];
        assert_eq!((diff.taken, diff.replaced), (2, 3));
        let names = |changes: &[Change]| changes.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&diff.added), ["NEW_ONLY"]);
        assert_eq!(names(&diff.removed), ["OLD_ONLY"]);
        assert_eq!(names(&diff.changed), ["GREET"]);
        assert_eq!(diff.changed[0].kind, "function");

        assert_eq!(report.shadowed, ["_WORK/DATA/TEXTURES/STONE.TEX"]);
    }

    #[test]
    fn sees_through_renumbered_symbols() {
        // The same scripts with a constant added before the rest: every index moves, yet only
        // the constant is new.
        let a = Script::from_bytes(&scripts("Hello", &[])).unwrap();
        let mut b = a.clone();
        let mut inserted = Symbol::new("AAA_FIRST", SymbolKind::Int(vec![1]));
        inserted.flags |= SymbolFlags::CONST;
        b.symbols.insert(0, inserted);
        let mut code = Writer::new();
        for instruction in [
            Instruction::PushVar { symbol: 5 },
            Instruction::CallExternal { symbol: 1 },
            Instruction::Return,
        ] {
            instruction.write(&mut code);
        }
        b.code = code.into_inner();
        let (added, removed, changed) = compare(&b, &a);
        assert_eq!(added, [Change { name: "AAA_FIRST".into(), kind: "constant" }]);
        assert!(removed.is_empty() && changed.is_empty(), "{removed:?} {changed:?}");
    }

    #[test]
    fn rates_files_by_kind() {
        assert_eq!(Risk::of("_WORK/DATA/SCRIPTS/_COMPILED/MENU.DAT"), Risk::Scripts);
        assert_eq!(Risk::of("_work/data/worlds/newworld.zen"), Risk::World);
        assert_eq!(Risk::of("_WORK/DATA/ANIMS/_COMPILED/HUMANS.MDH"), Risk::Model);
        assert_eq!(Risk::of("_WORK/DATA/TEXTURES/_COMPILED/STONE-C.TEX"), Risk::Texture);
        assert_eq!(Risk::of("_WORK/DATA/SOUND/SFX/HIT.WAV"), Risk::Sound);
        assert_eq!(Risk::of("README.TXT"), Risk::Other);
    }
}
