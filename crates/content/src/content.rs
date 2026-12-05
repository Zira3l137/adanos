//! A game's content: every instance its scripts define, filled in by running their code, with the
//! dialogues' lines and what NPCs carry and look like.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::rc::Rc;

use zenkit::cutscene::CutsceneLibrary;
use zenkit::daedalus::DataType;
use zenkit::daedalus::Instruction;
use zenkit::daedalus::Script;
use zenkit::daedalus::SymbolKind;
use zenkit::daedalus::vm;
use zenkit::daedalus::vm::Field;
use zenkit::daedalus::vm::InstanceId;
use zenkit::daedalus::vm::Vm;

use crate::Codepage;
use crate::Error;
use crate::Files;
use crate::dialogue::Choice;
use crate::dialogue::Code;
use crate::dialogue::Line;

pub const SCRIPT_PATH: &str = "_WORK/DATA/SCRIPTS/_COMPILED/GOTHIC.DAT";
pub(crate) const LIBRARY_PATHS: [&str; 2] =
    ["_WORK/DATA/SCRIPTS/CONTENT/CUTSCENE/OU.BIN", "_WORK/DATA/SCRIPTS/CONTENT/CUTSCENE/OU.CSL"];

/// The classes the browser gives views of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Item,
    Npc,
    Dialogue,
    Other,
}

impl Kind {
    fn of_class(name: &str) -> Self {
        match name {
            "C_ITEM" => Self::Item,
            "C_NPC" => Self::Npc,
            "C_INFO" => Self::Dialogue,
            _ => Self::Other,
        }
    }
}

/// One value of a member, as the scripts left it. Text is still Latin-1: [`Content::text`]
/// decodes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f32),
    Text(String),
    /// A function, by name; `None` when the member holds none.
    Function(Option<String>),
    /// An instance, by its symbol.
    Instance(Option<u32>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    /// The name without the class's, like `NAME` for `C_ITEM.NAME`.
    pub name: String,
    pub values: Vec<Value>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Body {
    pub mesh: String,
    pub texture: i32,
    pub skin: i32,
    pub head: String,
    pub face: i32,
    pub teeth: i32,
    pub armor: Option<u32>,
}

/// What an NPC's code did through the engine: what it carries and how it looks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Npc {
    /// Item symbols and how many of each.
    pub inventory: Vec<(u32, i32)>,
    pub equipped: Vec<u32>,
    pub visual: Option<String>,
    pub body: Option<Body>,
    /// The entries of the dialogues it has.
    pub dialogues: Vec<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dialogue {
    pub npc: Option<u32>,
    pub lines: Vec<Line>,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub symbol: u32,
    /// The instance's name in the scripts, like `ITMW_1H_SWORD_01`.
    pub name: String,
    /// Its index in [`Content::classes`].
    pub class: usize,
    pub kind: Kind,
    /// What the game calls it, Latin-1: an item's or NPC's name, a dialogue's description.
    pub title: String,
    pub members: Vec<Member>,
    pub npc: Option<Npc>,
    pub dialogue: Option<Dialogue>,
    /// Why its code stopped early, if it did; what it set until then is kept.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub symbol: u32,
    pub name: String,
    pub kind: Kind,
    pub entries: Vec<usize>,
}

/// What the scripts call the engine's numbers, from their constants, like `STRENGTH` for
/// attribute 4 (`ATR_STRENGTH`). The games number talents and guilds differently, and mods add
/// their own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Names {
    pub attributes: BTreeMap<i32, String>,
    pub protections: BTreeMap<i32, String>,
    pub talents: BTreeMap<i32, String>,
    pub guilds: BTreeMap<i32, String>,
}

impl Names {
    fn of(script: &Script) -> Self {
        let mut names = Self::default();
        for symbol in &script.symbols {
            let SymbolKind::Int(values) = &symbol.kind else { continue };
            let [value] = values[..] else { continue };
            if !symbol.is_const() {
                continue;
            }
            let groups = [
                ("ATR_", &mut names.attributes, 8),
                ("PROT_", &mut names.protections, 8),
                ("NPC_TALENT_", &mut names.talents, 64),
                ("GIL_", &mut names.guilds, 256),
            ];
            for (prefix, group, limit) in groups {
                let Some(name) = symbol.name.strip_prefix(prefix) else { continue };
                // Bounds and separators share the prefix, like ATR_INDEX_MAX and
                // GIL_SEPERATOR_HUM; for numbers with two names, like GIL_HUMAN and GIL_PAL, the
                // later one is the one the scripts use.
                let bound = name == "MAX" || name.ends_with("INDEX_MAX") || name == "UNKNOWN";
                if !bound && !name.contains("SEPERATOR") && (0..limit).contains(&value) {
                    group.insert(value, name.to_owned());
                }
            }
        }
        names
    }

    /// A constant's name as a person writes it: `HITPOINTS_MAX` as `Hitpoints max`.
    pub fn pretty(name: &str) -> String {
        let mut out = String::with_capacity(name.len());
        for (i, c) in name.chars().enumerate() {
            match c {
                '_' => out.push(' '),
                c if i == 0 => out.push(c.to_ascii_uppercase()),
                c => out.push(c.to_ascii_lowercase()),
            }
        }
        out
    }
}

/// A spoken line's text and voice file, from the cutscene library.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub text: String,
    pub voice: String,
}

#[derive(Debug)]
pub struct Content {
    pub classes: Vec<Class>,
    pub entries: Vec<Entry>,
    /// The code page found in the texts, which [`codepage`](Self::codepage) starts as.
    pub detected: Codepage,
    pub codepage: Codepage,
    /// Whether the scripts came from an archive rather than the game's folder.
    pub scripts_in_archive: bool,
    pub has_library: bool,
    pub names: Names,
    by_symbol: HashMap<u32, usize>,
    by_name: HashMap<String, usize>,
    library: HashMap<String, Said>,
}

/// What the recording externals collect, by instance.
#[derive(Default)]
struct Recorded {
    npcs: HashMap<InstanceId, Npc>,
}

impl Content {
    /// Reads the game's scripts and cutscene library and runs the code of every instance.
    /// `codepage` overrides the one found in the texts.
    pub fn load(files: &Files, codepage: Option<Codepage>) -> Result<Self, Error> {
        let data = files.read(SCRIPT_PATH)?.ok_or(Error::NoScripts)?;
        let script = Script::from_bytes(&data).map_err(Error::Script)?;
        drop(data);
        let scripts_in_archive = files.in_archive(SCRIPT_PATH);

        let mut library = HashMap::new();
        for path in LIBRARY_PATHS {
            let Some(bytes) = files.read(path)? else { continue };
            let lib = CutsceneLibrary::from_bytes(&bytes).map_err(Error::Library)?;
            for block in lib.blocks {
                let said = Said { text: block.message.text, voice: block.message.name };
                library.insert(block.name.to_ascii_uppercase(), said);
            }
            break;
        }

        // Declarations without a body, like Gothic 1's `instance self(C_NPC);`, are variables in
        // all but name: their code is a lone return.
        let instances: Vec<u32> = (script.symbols.iter().zip(0u32..))
            .filter(|(s, _)| matches!(s.kind, SymbolKind::Instance { .. }) && s.has_code())
            .filter(|(s, _)| {
                let address = s.kind.address().unwrap_or_default();
                !matches!(script.instruction_at(address), Ok(Instruction::Return))
            })
            .map(|(_, i)| i)
            .collect();

        let names = Names::of(&script);
        let mut vm = Vm::new(script);
        vm.options.allow_null_instance_access = true;
        vm.set_error_handler(vm::lenient);
        vm.set_default_external(|_, _| Ok(()));
        let recorded = Rc::new(RefCell::new(Recorded::default()));
        record_externals(&mut vm, &recorded);

        let mut errors = HashMap::new();
        for &symbol in &instances {
            if let Err(error) = vm.init_instance(symbol) {
                errors.insert(symbol, error.to_string());
            }
        }

        let recorded = std::mem::take(&mut recorded.borrow_mut().npcs);
        let mut content = Self::collect(&vm, &instances, errors, recorded);
        content.library = library;
        content.names = names;
        content.has_library = !content.library.is_empty();
        content.scripts_in_archive = scripts_in_archive;
        content.detected = Codepage::detect(
            (content.entries.iter().map(|e| e.title.as_str()))
                .chain(content.library.values().map(|s| s.text.as_str())),
        );
        content.codepage = codepage.unwrap_or(content.detected);
        Ok(content)
    }

    fn collect(
        vm: &Vm,
        instances: &[u32],
        mut errors: HashMap<u32, String>,
        mut recorded: HashMap<InstanceId, Npc>,
    ) -> Self {
        let script = vm.script();
        let code = Code::new(script);
        let mut classes: Vec<Class> = Vec::new();
        let mut class_index = HashMap::new();
        let mut entries = Vec::with_capacity(instances.len());
        // Finding a class's members looks through every symbol, so each class's are found once.
        let mut members_of: HashMap<u32, Vec<(String, vm::Member)>> = HashMap::new();

        for &symbol in instances {
            let Ok(Some(id)) = vm.instance_of(symbol) else { continue };
            let Some(instance) = vm.instance(id) else { continue };
            let class_symbol = instance.class();
            let class = *class_index.entry(class_symbol).or_insert_with(|| {
                let name = script.symbols[class_symbol as usize].name.clone();
                classes.push(Class {
                    symbol: class_symbol,
                    kind: Kind::of_class(&name),
                    name,
                    entries: Vec::new(),
                });
                classes.len() - 1
            });
            let kind = classes[class].kind;
            let class_name = classes[class].name.clone();

            let class_members = members_of.entry(class_symbol).or_insert_with(|| {
                (script.members(class_symbol))
                    .filter_map(|m| {
                        let full = &script.symbols[m as usize].name;
                        let short = full.rsplit_once('.').map_or(full.as_str(), |(_, n)| n);
                        Some((short.to_owned(), vm.member(full).ok()?))
                    })
                    .collect()
            });
            let mut members = Vec::with_capacity(class_members.len());
            for (short, member) in class_members.iter() {
                let values = (0..member.count())
                    .filter_map(|i| instance.field(*member, i).ok())
                    .map(|field| value(vm, field, member.data_type(), &class_name, short))
                    .collect();
                members.push(Member { name: short.clone(), values });
            }

            let text = |name: &str| match members.iter().find(|m| m.name == name) {
                Some(Member { values, .. }) => match values.first() {
                    Some(Value::Text(text)) => text.clone(),
                    _ => String::new(),
                },
                None => String::new(),
            };
            let title = if kind == Kind::Dialogue { text("DESCRIPTION") } else { text("NAME") };

            let npc = (kind == Kind::Npc).then(|| recorded.remove(&id).unwrap_or_default());
            let dialogue = (kind == Kind::Dialogue).then(|| {
                let function = |name: &str| match members.iter().find(|m| m.name == name) {
                    Some(Member { values, .. }) => match values.first() {
                        Some(Value::Function(Some(f))) => script.index_of(f),
                        _ => None,
                    },
                    None => None,
                };
                let npc = match members.iter().find(|m| m.name == "NPC") {
                    Some(Member { values, .. }) => match values.first() {
                        Some(Value::Instance(npc)) => *npc,
                        _ => None,
                    },
                    None => None,
                };
                let (lines, choices) =
                    function("INFORMATION").map(|f| code.dialogue(f)).unwrap_or_default();
                Dialogue { npc, lines, choices }
            });

            classes[class].entries.push(entries.len());
            entries.push(Entry {
                symbol,
                name: script.symbols[symbol as usize].name.clone(),
                class,
                kind,
                title,
                members,
                npc,
                dialogue,
                error: errors.remove(&symbol),
            });
        }

        let by_symbol: HashMap<u32, usize> =
            entries.iter().enumerate().map(|(i, e)| (e.symbol, i)).collect();
        let by_name = entries.iter().enumerate().map(|(i, e)| (e.name.clone(), i)).collect();
        let owners: Vec<(usize, usize)> = (entries.iter().enumerate())
            .filter_map(|(i, e)| {
                let npc = e.dialogue.as_ref()?.npc?;
                Some((*by_symbol.get(&npc)?, i))
            })
            .collect();
        for (npc, dialogue) in owners {
            if let Some(npc) = entries[npc].npc.as_mut() {
                npc.dialogues.push(dialogue);
            }
        }

        // Classes in the order of their symbols, which is the order the scripts declare them.
        let mut order: Vec<usize> = (0..classes.len()).collect();
        order.sort_by_key(|&i| classes[i].symbol);
        let mut remap = vec![0; classes.len()];
        for (new, &old) in order.iter().enumerate() {
            remap[old] = new;
        }
        for entry in &mut entries {
            entry.class = remap[entry.class];
        }
        let mut sorted: Vec<Option<Class>> = classes.into_iter().map(Some).collect();
        let classes = order.iter().map(|&i| sorted[i].take().expect("each class once")).collect();

        Self {
            classes,
            entries,
            detected: Codepage::Western,
            codepage: Codepage::Western,
            scripts_in_archive: false,
            has_library: false,
            names: Names::default(),
            by_symbol,
            by_name,
            library: HashMap::new(),
        }
    }

    pub fn entry(&self, index: usize) -> &Entry {
        &self.entries[index]
    }

    /// The entry of an instance symbol, if its code ran.
    pub fn by_symbol(&self, symbol: u32) -> Option<usize> {
        self.by_symbol.get(&symbol).copied()
    }

    pub fn by_name(&self, name: &str) -> Option<usize> {
        self.by_name.get(&name.to_ascii_uppercase()).copied()
    }

    pub fn class_of_kind(&self, kind: Kind) -> Option<&Class> {
        self.classes.iter().find(|c| c.kind == kind)
    }

    /// Text as the game shows it, decoded in the current code page.
    pub fn text(&self, latin1: &str) -> String {
        self.codepage.decode(latin1)
    }

    /// The text and voice file of a spoken line.
    pub fn said(&self, line: &Line) -> Option<&Said> {
        self.library.get(&line.block.to_ascii_uppercase())
    }

    /// What to call an entry: its title, or its name in the scripts if it has none.
    pub fn label(&self, index: usize) -> String {
        let entry = &self.entries[index];
        if entry.title.trim().is_empty() { entry.name.clone() } else { self.text(&entry.title) }
    }

    /// The entries of a class whose name or title holds `query`, ignoring case.
    pub fn search(&self, class: usize, query: &str) -> Vec<usize> {
        let entries = &self.classes[class].entries;
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return entries.clone();
        }
        (entries.iter().copied())
            .filter(|&i| {
                let entry = &self.entries[i];
                entry.name.to_lowercase().contains(&query)
                    || self.text(&entry.title).to_lowercase().contains(&query)
            })
            .collect()
    }
}

fn value(vm: &Vm, field: &Field, data_type: DataType, class: &str, member: &str) -> Value {
    match field {
        // A dialogue names its NPC by the instance's symbol, as an int.
        Field::Int(v) if class == "C_INFO" && member == "NPC" => {
            Value::Instance(u32::try_from(*v).ok().filter(|&s| s != 0))
        }
        Field::Int(v) if data_type == DataType::Function => {
            let name = vm.resolve_function(*v).and_then(|f| vm.symbol(f)).map(|s| s.name.clone());
            Value::Function(name)
        }
        Field::Int(v) => Value::Int(*v),
        Field::Float(v) => Value::Float(*v),
        Field::String(v) => Value::Text(v.clone()),
        Field::Instance(id) => {
            Value::Instance(id.and_then(|id| vm.instance(id)).and_then(|i| i.symbol()))
        }
    }
}

/// Externals that keep what NPCs' code gives them and dresses them in. The engine's are not
/// there, so everything else the code asks of it does nothing.
fn record_externals(vm: &mut Vm, recorded: &Rc<RefCell<Recorded>>) {
    fn npc(r: &mut Recorded, id: Option<InstanceId>) -> Option<&mut Npc> {
        Some(r.npcs.entry(id?).or_default())
    }
    let item = |v: i32| u32::try_from(v).ok();

    let r = recorded.clone();
    let _ = vm.register_external(
        "CREATEINVITEMS",
        move |_: &mut Vm, who: Option<InstanceId>, what: i32, count: i32| {
            if let (Some(npc), Some(what)) = (npc(&mut r.borrow_mut(), who), item(what)) {
                add_item(npc, what, count);
            }
        },
    );
    let r = recorded.clone();
    let _ = vm.register_external(
        "CREATEINVITEM",
        move |_: &mut Vm, who: Option<InstanceId>, what: i32| {
            if let (Some(npc), Some(what)) = (npc(&mut r.borrow_mut(), who), item(what)) {
                add_item(npc, what, 1);
            }
        },
    );
    let r = recorded.clone();
    let _ =
        vm.register_external("EQUIPITEM", move |_: &mut Vm, who: Option<InstanceId>, what: i32| {
            if let (Some(npc), Some(what)) = (npc(&mut r.borrow_mut(), who), item(what)) {
                if !npc.equipped.contains(&what) {
                    npc.equipped.push(what);
                }
                if !npc.inventory.iter().any(|&(i, _)| i == what) {
                    npc.inventory.push((what, 1));
                }
            }
        });
    let r = recorded.clone();
    let _ = vm.register_external(
        "MDL_SETVISUAL",
        move |_: &mut Vm, who: Option<InstanceId>, visual: String| {
            if let Some(npc) = npc(&mut r.borrow_mut(), who) {
                npc.visual = Some(visual);
            }
        },
    );
    let r = recorded.clone();
    let _ = vm.register_external(
        "MDL_SETVISUALBODY",
        move |_: &mut Vm,
              who: Option<InstanceId>,
              mesh: String,
              texture: i32,
              skin: i32,
              head: String,
              face: i32,
              teeth: i32,
              armor: i32| {
            if let Some(npc) = npc(&mut r.borrow_mut(), who) {
                let armor = u32::try_from(armor).ok().filter(|&a| a != 0);
                npc.body = Some(Body { mesh, texture, skin, head, face, teeth, armor });
            }
        },
    );
}

fn add_item(npc: &mut Npc, item: u32, count: i32) {
    match npc.inventory.iter_mut().find(|(i, _)| *i == item) {
        Some((_, n)) => *n += count,
        None => npc.inventory.push((item, count)),
    }
}

#[cfg(test)]
mod tests {
    use zenkit::daedalus::Symbol;
    use zenkit::daedalus::SymbolFlags;

    use super::*;

    fn constant(name: &str, value: i32) -> Symbol {
        let mut symbol = Symbol::new(name, SymbolKind::Int(vec![value]));
        symbol.flags = SymbolFlags::CONST;
        symbol
    }

    #[test]
    fn names_numbers_from_constants() {
        let symbols = vec![
            constant("ATR_HITPOINTS_MAX", 1),
            constant("ATR_INDEX_MAX", 8),
            constant("GIL_HUMAN", 1),
            constant("GIL_PAL", 1),
            constant("GIL_SEPERATOR_HUM", 16),
            constant("GIL_MAX", 66),
            constant("NPC_TALENT_UNKNOWN", 0),
            constant("NPC_TALENT_SMITH", 13),
            constant("PROT_FIRE", 3),
            constant("PROT_TOO_HIGH", 9),
            Symbol::new("ATR_NOT_CONSTANT", SymbolKind::Int(vec![2])),
        ];
        let names = Names::of(&Script { symbols, ..Script::default() });
        let pairs = |map: &BTreeMap<i32, String>| -> Vec<(i32, String)> {
            map.iter().map(|(k, v)| (*k, v.clone())).collect()
        };
        assert_eq!(pairs(&names.attributes), [(1, "HITPOINTS_MAX".to_owned())]);
        assert_eq!(pairs(&names.guilds), [(1, "PAL".to_owned())]);
        assert_eq!(pairs(&names.talents), [(13, "SMITH".to_owned())]);
        assert_eq!(pairs(&names.protections), [(3, "FIRE".to_owned())]);
        assert_eq!(Names::pretty("HITPOINTS_MAX"), "Hitpoints max");
    }
}
