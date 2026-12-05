//! Every text the player reads, taken out of the game to translate and put back: the spoken
//! lines of the cutscene library, and the strings of the scripts that end up on screen.
//!
//! A script string is text if it reaches something that shows it: an item's name, a dialogue's
//! description, `Info_AddChoice`, the quest log, `Print`. Strings are followed through
//! assignments, the parameters and return values of the scripts' own functions and
//! `ConcatStrings`, so a wrapper like Gothic 2's `B_LogEntry` passes them on. Strings that reach
//! only what takes names, like `Mdl_SetVisual` or `AI_PlayAni`, are left out; strings that reach
//! neither are kept if they read like text, since the engine reads some constants by name, like
//! the status screen's `TXT_ATTRIBUTES`.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use zenkit::GameVersion;
use zenkit::archive::Format;
use zenkit::cutscene::CutsceneLibrary;
use zenkit::daedalus::DataType;
use zenkit::daedalus::Instruction;
use zenkit::daedalus::Script;
use zenkit::daedalus::SymbolKind;

use crate::Codepage;
use crate::Error;
use crate::Files;
use crate::Game;
use crate::Mod;
use crate::SCRIPT_PATH;
use crate::content::LIBRARY_PATHS;
use crate::game::child;
use crate::po;
use crate::po::PoEntry;
use crate::po::PoError;

pub const MENU_PATH: &str = "_WORK/DATA/SCRIPTS/_COMPILED/MENU.DAT";

/// The files the texts are kept in, as the game has them.
#[derive(Debug, Clone)]
pub struct Sources {
    pub scripts: Script,
    pub menu: Option<Script>,
    pub library: Option<CutsceneLibrary>,
}

impl Sources {
    pub fn load(files: &Files) -> Result<Self, Error> {
        let data = files.read(SCRIPT_PATH)?.ok_or(Error::NoScripts)?;
        let scripts = Script::from_bytes(&data).map_err(Error::Script)?;
        let menu = match files.read(MENU_PATH)? {
            Some(data) => Some(Script::from_bytes(&data).map_err(Error::Script)?),
            None => None,
        };
        let mut library = None;
        for path in LIBRARY_PATHS {
            if let Some(data) = files.read(path)? {
                library = Some(CutsceneLibrary::from_bytes(&data).map_err(Error::Library)?);
                break;
            }
        }
        Ok(Self { scripts, menu, library })
    }

    pub fn texts(&self, codepage: Codepage) -> Vec<Text> {
        collect(&self.scripts, self.menu.as_ref(), self.library.as_ref(), codepage)
    }
}

/// What a text is, for showing and sorting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TextKind {
    /// A spoken line, from the cutscene library.
    Line,
    /// An item's or NPC's name.
    Name,
    /// An item's description or text, or a dialogue's.
    Description,
    Choice,
    Log,
    /// Shown by `Print` and its kin, or written in a document.
    Message,
    /// A menu's, from the menu scripts.
    Menu,
    Other,
}

impl TextKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Name => "Name",
            Self::Description => "Description",
            Self::Choice => "Choice",
            Self::Log => "Quest log",
            Self::Message => "Message",
            Self::Menu => "Menu",
            Self::Other => "Other",
        }
    }
}

/// Which file a text is kept in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Origin {
    Scripts,
    Menu,
    Library,
}

/// Where one copy of a text is kept: an element of a string symbol, or a library block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    Symbol { origin: Origin, symbol: u32, index: usize },
    Block(usize),
}

/// A text to translate. Copies with the same context and wording are one text: the scripts' compiler
/// makes a string for each time a function writes the same words.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// Tells texts with the same words apart: the line's block, the constant's name, or the
    /// function or instance whose code holds the string.
    pub context: String,
    /// Decoded with the game's code page.
    pub original: String,
    pub kind: TextKind,
    pub origin: Origin,
    /// Whether the scripts are seen to show it, rather than it only reading like text.
    pub sure: bool,
    /// What takes it: functions, externals and members, by name.
    pub uses: Vec<String>,
    /// A spoken line's voice file.
    pub voice: Option<String>,
    pub(crate) places: Vec<Place>,
}

/// String parameters of the engine's functions that are shown, by their position among the
/// function's string parameters. Gothic 1 and 2 differ in the others, not in these.
const SHOWN: [(&str, &[usize]); 14] = [
    ("PRINT", &[0]),
    ("PRINTSCREEN", &[0]),
    ("AI_PRINTSCREEN", &[0]),
    ("PRINTDIALOG", &[0]),
    ("PRINTMULTI", &[0, 1, 2, 3, 4]),
    // The chapter's title and subtitle; then its picture and sound.
    ("INTRODUCECHAPTER", &[0, 1]),
    // The answers' texts.
    ("AI_ASKTEXT", &[0, 1]),
    ("LOG_CREATETOPIC", &[0]),
    ("LOG_ADDENTRY", &[0, 1]),
    ("LOG_SETTOPICSTATUS", &[0]),
    ("MIS_ADDMISSIONENTRY", &[0]),
    ("INFO_ADDCHOICE", &[0]),
    ("DOC_PRINTLINE", &[0]),
    ("DOC_PRINTLINES", &[0]),
];

/// Constants the engine reads by name that hold names, not text, though they read like words.
const ENGINE_NAMES: [&str; 2] = ["SPELLFXINSTANCENAMES", "SPELLFXANILETTERS"];

/// Functions whose strings say nothing of where they go: comparing a name does not make it one.
const NEUTRAL: [&str; 1] = ["HLP_STRCMP"];

/// Class members that hold shown text.
const SHOWN_MEMBERS: [&str; 6] = [
    "C_ITEM.NAME",
    "C_ITEM.DESCRIPTION",
    "C_ITEM.TEXT",
    "C_NPC.NAME",
    "C_INFO.DESCRIPTION",
    "C_MENU_ITEM.TEXT",
];

/// Takes the texts out of the scripts, the menu scripts and the cutscene library, in the order
/// the scripts use them: a dialogue's description, lines and choices come together.
pub fn collect(
    scripts: &Script,
    menu: Option<&Script>,
    library: Option<&CutsceneLibrary>,
    codepage: Codepage,
) -> Vec<Text> {
    let mut texts = Texts::default();
    let flow = Flow::new(scripts);
    flow.texts(Origin::Scripts, codepage, &mut texts);
    if let Some(library) = library {
        let first_use = flow.voice_uses();
        for (index, block) in library.blocks.iter().enumerate() {
            let order = first_use.get(&block.name.to_ascii_uppercase()).copied();
            let at = texts.texts.len();
            texts.add(
                TextKey {
                    context: block.name.clone(),
                    original: codepage.decode(&block.message.text),
                },
                TextKind::Line,
                Origin::Library,
                true,
                &[],
                Place::Block(index),
                order.map_or((1, index as u64), |o| (0, u64::from(o))),
            );
            if let Some((text, _)) = texts.texts.get_mut(at) {
                text.voice = Some(block.message.name.clone());
            }
        }
    }
    if let Some(menu) = menu {
        Flow::new(menu).texts(Origin::Menu, codepage, &mut texts);
    }
    texts.finish()
}

#[derive(PartialEq, Eq, Hash)]
struct TextKey {
    context: String,
    original: String,
}

#[derive(Default)]
struct Texts {
    found: HashMap<TextKey, usize>,
    texts: Vec<(Text, (u8, u64))>,
}

impl Texts {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        key: TextKey,
        kind: TextKind,
        origin: Origin,
        sure: bool,
        uses: &[String],
        place: Place,
        order: (u8, u64),
    ) {
        if key.original.trim().is_empty() {
            return;
        }
        let at = *self.found.entry(key).or_insert_with_key(|key| {
            let text = Text {
                context: key.context.clone(),
                original: key.original.clone(),
                kind,
                origin,
                sure,
                uses: Vec::new(),
                voice: None,
                places: Vec::new(),
            };
            self.texts.push((text, order));
            self.texts.len() - 1
        });
        let (text, first) = &mut self.texts[at];
        text.places.push(place);
        text.sure |= sure;
        text.kind = text.kind.min(kind);
        *first = (*first).min(order);
        for used in uses {
            if !text.uses.contains(used) {
                text.uses.push(used.clone());
            }
        }
    }

    fn finish(mut self) -> Vec<Text> {
        // Menus come after the game's own texts, whatever their addresses.
        self.texts.sort_by_key(|(text, order)| (text.origin == Origin::Menu, *order));
        self.texts.into_iter().map(|(text, _)| text).collect()
    }
}

/// Where the scripts' strings go: which symbols each one's value is passed on to, and which
/// symbols show what reaches them.
struct Flow<'a> {
    script: &'a Script,
    /// From a symbol to the symbols its string is passed on to, in order, so that what a string
    /// is called does not change from run to run.
    passes: HashMap<u32, BTreeSet<u32>>,
    /// The function or instance whose code first pushes each string symbol, and where.
    first_push: HashMap<u32, (u32, u32)>,
    /// What takes each string symbol directly, by name.
    taken_by: HashMap<u32, HashSet<u32>>,
    shown: HashSet<u32>,
    names: HashSet<u32>,
    /// The functions and instances that push each string symbol, with where they first do, in
    /// the code's order.
    pushed_in: HashMap<u32, Vec<(u32, u32)>>,
}

impl<'a> Flow<'a> {
    fn new(script: &'a Script) -> Self {
        let mut flow = Self {
            script,
            passes: HashMap::new(),
            first_push: HashMap::new(),
            taken_by: HashMap::new(),
            shown: HashSet::new(),
            names: HashSet::new(),
            pushed_in: HashMap::new(),
        };
        flow.find_sinks();
        flow.follow_code();
        flow
    }

    fn find_sinks(&mut self) {
        let symbols = &self.script.symbols;
        for (index, symbol) in (0u32..).zip(symbols) {
            match &symbol.kind {
                SymbolKind::Member { data_type: DataType::String, .. } => {
                    if SHOWN_MEMBERS.contains(&symbol.name.as_str()) {
                        self.shown.insert(index);
                    } else {
                        self.names.insert(index);
                    }
                }
                SymbolKind::Function { .. } if symbol.is_external() => {
                    if NEUTRAL.contains(&symbol.name.as_str()) {
                        continue;
                    }
                    let shown = (SHOWN.iter())
                        .find(|(name, _)| *name == symbol.name)
                        .map_or(&[][..], |(_, shown)| *shown);
                    let strings = (index + 1..)
                        .zip(self.script.parameters(index))
                        .filter(|(_, p)| p.data_type() == DataType::String);
                    for (ordinal, (param, _)) in strings.enumerate() {
                        if shown.contains(&ordinal) {
                            self.shown.insert(param);
                        } else {
                            self.names.insert(param);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn is_string(&self, symbol: u32) -> bool {
        self.script.symbol(symbol).is_some_and(|s| s.data_type() == DataType::String)
    }

    fn pass(&mut self, from: &[u32], to: u32) {
        for &from in from {
            self.passes.entry(from).or_default().insert(to);
            self.taken_by.entry(from).or_default().insert(to);
        }
    }

    /// Runs through the code once, keeping for each value on the stack the string symbols it
    /// came from. Statements leave the stack empty, so branches need no care.
    fn follow_code(&mut self) {
        let script = self.script;
        let mut starts: HashMap<u32, u32> = HashMap::new();
        for (index, symbol) in (0u32..).zip(&script.symbols) {
            if symbol.has_code()
                && let Some(address) = symbol.kind.address()
            {
                starts.entry(address).or_insert(index);
            }
        }
        let concat = script.index_of("CONCATSTRINGS");

        let mut current: Option<u32> = None;
        let mut stack: Vec<Vec<u32>> = Vec::new();
        for item in script.instructions() {
            let Ok((address, instruction)) = item else { break };
            if let Some(&symbol) = starts.get(&address) {
                current = Some(symbol);
                stack.clear();
            }
            match instruction {
                Instruction::PushVar { symbol } | Instruction::PushArrayVar { symbol, .. } => {
                    if self.is_string(symbol) {
                        if let Some(owner) = current {
                            self.first_push.entry(symbol).or_insert((owner, address));
                            let pushes = self.pushed_in.entry(symbol).or_default();
                            if !pushes.iter().any(|&(o, _)| o == owner) {
                                pushes.push((owner, address));
                            }
                        }
                        stack.push(vec![symbol]);
                    } else {
                        stack.push(Vec::new());
                    }
                }
                Instruction::PushInt(_) | Instruction::PushInstance { .. } => {
                    stack.push(Vec::new())
                }
                Instruction::AssignString | Instruction::AssignStringRef => {
                    let target = pop(&mut stack);
                    let value = pop(&mut stack);
                    for target in target {
                        self.pass(&value, target);
                    }
                }
                Instruction::AssignInt
                | Instruction::AssignAdd
                | Instruction::AssignSubtract
                | Instruction::AssignMultiply
                | Instruction::AssignDivide
                | Instruction::AssignFunction
                | Instruction::AssignFloat
                | Instruction::AssignInstance => {
                    pop(&mut stack);
                    pop(&mut stack);
                }
                Instruction::Plus
                | Instruction::Negate
                | Instruction::Not
                | Instruction::Complement => {
                    pop(&mut stack);
                    stack.push(Vec::new());
                }
                Instruction::JumpIfZero { .. } => {
                    pop(&mut stack);
                }
                Instruction::Return => {
                    let returns_string = current.and_then(|f| script.symbol(f)).is_some_and(|f| {
                        matches!(f.kind, SymbolKind::Function { returns: DataType::String, .. })
                    });
                    if returns_string && let Some(function) = current {
                        let value = pop(&mut stack);
                        self.pass(&value, function);
                    }
                    stack.clear();
                }
                Instruction::Call { address } => {
                    let Some(&function) = starts.get(&address) else {
                        stack.clear();
                        continue;
                    };
                    self.call(function, &mut stack, None);
                }
                Instruction::CallExternal { symbol } => {
                    self.call(symbol, &mut stack, concat);
                }
                Instruction::Jump { .. } | Instruction::SetInstance { .. } | Instruction::Nop => {}
                _ => {
                    // The binary operators take two values and give one.
                    pop(&mut stack);
                    pop(&mut stack);
                    stack.push(Vec::new());
                }
            }
        }
    }

    fn call(&mut self, function: u32, stack: &mut Vec<Vec<u32>>, concat: Option<u32>) {
        let script = self.script;
        let params = script.parameters(function);
        let mut args: Vec<Vec<u32>> =
            (0..params.len()).map(|_| stack.pop().unwrap_or_default()).collect();
        args.reverse();
        let returns = match script.symbol(function).map(|s| &s.kind) {
            Some(SymbolKind::Function { returns, .. }) => *returns,
            _ => DataType::Void,
        };
        if Some(function) == concat {
            stack.push(args.concat());
            return;
        }
        for ((param, symbol), value) in (function + 1..).zip(params).zip(&args) {
            if symbol.data_type() == DataType::String {
                self.pass(value, param);
            }
        }
        match returns {
            DataType::Void => {}
            DataType::String => stack.push(vec![function]),
            _ => stack.push(Vec::new()),
        }
    }

    /// The symbols whose strings reach one of `sinks`.
    fn reaching(&self, sinks: &HashSet<u32>) -> HashSet<u32> {
        let mut back: HashMap<u32, Vec<u32>> = HashMap::new();
        for (&from, to) in &self.passes {
            for &to in to {
                back.entry(to).or_default().push(from);
            }
        }
        let mut reached: HashSet<u32> = sinks.clone();
        let mut queue: VecDeque<u32> = sinks.iter().copied().collect();
        while let Some(symbol) = queue.pop_front() {
            for &from in back.get(&symbol).map_or(&[][..], Vec::as_slice) {
                if reached.insert(from) {
                    queue.push_back(from);
                }
            }
        }
        reached
    }

    /// Where each voice the scripts name is first named, from `AI_Output` and the like: the
    /// cutscene library's blocks are named for their voice files' stems.
    fn voice_uses(&self) -> HashMap<String, u32> {
        let mut uses = HashMap::new();
        for (&symbol, &(_, address)) in &self.first_push {
            let Some(s) = self.script.symbol(symbol) else { continue };
            if let SymbolKind::String(values) = &s.kind
                && let [value] = &values[..]
            {
                let entry = uses.entry(value.to_ascii_uppercase()).or_insert(address);
                *entry = (*entry).min(address);
            }
        }
        uses
    }

    fn texts(&self, origin: Origin, codepage: Codepage, texts: &mut Texts) {
        let shown = self.reaching(&self.shown);
        let names = self.reaching(&self.names);
        let script = self.script;
        for (index, symbol) in (0u32..).zip(&script.symbols) {
            let SymbolKind::String(values) = &symbol.kind else { continue };
            if !symbol.is_const() {
                continue;
            }
            if ENGINE_NAMES.contains(&symbol.name.as_str()) {
                continue;
            }
            let sure = shown.contains(&index);
            let kind = if origin == Origin::Menu { TextKind::Menu } else { self.kind(index) };
            let mut uses: Vec<String> = (self.taken_by.get(&index).into_iter().flatten())
                .filter_map(|&t| script.symbol(t))
                .map(|t| match t.is_member() {
                    true => t.name.clone(),
                    // A parameter, named `FUNCTION.PARAMETER`, goes by its function.
                    false => t.name.split('.').next().unwrap_or(&t.name).to_owned(),
                })
                .collect();
            uses.sort();
            uses.dedup();
            let order = self
                .first_push
                .get(&index)
                .map_or((2, u64::from(index)), |&(_, a)| (0, u64::from(a)));
            for (element, value) in values.iter().enumerate() {
                if !sure && (names.contains(&index) || !reads_like_text(value)) {
                    continue;
                }
                // A lone word the code writes but never shows is a name more often than not, like
                // Ikarus's `"VirtualProtect"`; the engine's own, like `MOBNAME_CHEST`, are
                // constants.
                if !sure && symbol.is_generated() && value.is_ascii() && !value.trim().contains(' ')
                {
                    continue;
                }
                let original = codepage.decode(value);
                let place = Place::Symbol { origin, symbol: index, index: element };
                if symbol.is_generated() {
                    // A literal: one per place it is written, so it goes by where that is.
                    for &(owner, address) in self.pushed_in.get(&index).into_iter().flatten() {
                        let context = prefixed(origin, &script.symbols[owner as usize].name);
                        let key = TextKey { context, original: original.clone() };
                        texts.add(key, kind, origin, sure, &uses, place, (0, u64::from(address)));
                    }
                } else {
                    let name = if values.len() > 1 {
                        format!("{}[{element}]", symbol.name)
                    } else {
                        symbol.name.clone()
                    };
                    let key = TextKey { context: prefixed(origin, &name), original };
                    texts.add(key, kind, origin, sure, &uses, place, order);
                }
            }
        }
    }

    fn kind(&self, symbol: u32) -> TextKind {
        // The first shown thing the string reaches says what it is.
        let mut seen = HashSet::from([symbol]);
        let mut queue = VecDeque::from([symbol]);
        while let Some(s) = queue.pop_front() {
            if self.shown.contains(&s) {
                let name = &self.script.symbols[s as usize].name;
                let owner = name.split('.').next().unwrap_or(name);
                return match owner {
                    _ if name.ends_with(".NAME") => TextKind::Name,
                    _ if name.starts_with("C_") => TextKind::Description,
                    "INFO_ADDCHOICE" => TextKind::Choice,
                    o if o.starts_with("LOG_") => TextKind::Log,
                    _ => TextKind::Message,
                };
            }
            for &next in self.passes.get(&s).into_iter().flatten() {
                if seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        TextKind::Other
    }
}

fn pop(stack: &mut Vec<Vec<u32>>) -> Vec<u32> {
    stack.pop().unwrap_or_default()
}

fn prefixed(origin: Origin, name: &str) -> String {
    match origin {
        Origin::Menu => format!("MENU:{name}"),
        _ => name.to_owned(),
    }
}

/// Whether a string reads like words rather than a name the engine looks up, like
/// `HUM_BODY_NAKED0`, `T_STAND_2_SIT` or `Humans_Mage.mds`.
pub(crate) fn reads_like_text(value: &str) -> bool {
    let value = value.trim();
    if !value.chars().any(char::is_alphabetic) {
        return false;
    }
    if value.contains(' ') || !value.is_ascii() {
        return true;
    }
    // Upper case alone, like `CHESTSMALL` or `BENCH,CHAIR`, is how the scripts write names.
    if !value.chars().any(|c| c.is_ascii_lowercase()) {
        return false;
    }
    let has_extension = value.rsplit_once('.').is_some_and(|(_, ext)| {
        (2..=4).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
    });
    !value.contains('_') && !has_extension
}

#[cfg(test)]
mod tests {
    use zenkit::cutscene::ConversationMessage;
    use zenkit::cutscene::CutsceneBlock;
    use zenkit::daedalus::Symbol;
    use zenkit::daedalus::SymbolFlags;
    use zenkit::io::Writer;

    use super::*;

    const PRINT: u32 = 0;
    const SET_VISUAL: u32 = 2;
    const NAME: u32 = 5;
    const VISUAL: u32 = 6;
    const NAME_SWORD: u32 = 7;
    const SAY: u32 = 8;
    const HELLO: u32 = 11;
    const MODEL: u32 = 12;
    const DANCE: u32 = 14;
    const ADD_CHOICE: u32 = 16;

    /// Scripts in which `Startup` says "Hallo Welt" through `B_Say`, which prints it, an item is
    /// named, given a visual and danced at, and a constant no code uses reads like a word.
    fn sample() -> Sources {
        use Instruction::*;

        let constant = |name: &str, kind: SymbolKind, flags: SymbolFlags| {
            let mut symbol = Symbol::new(name, kind);
            symbol.flags |= flags;
            symbol
        };
        let text = |value: &str| SymbolKind::String(vec![value.to_owned()]);
        let function = |params, returns, address| SymbolKind::Function { params, returns, address };
        let member = SymbolKind::Member { data_type: DataType::String, count: 1, offset: 0 };
        let external = SymbolFlags::CONST | SymbolFlags::EXTERNAL;
        let (none, c) = (SymbolFlags::empty(), SymbolFlags::CONST);

        let say = [
            PushVar { symbol: SAY + 1 },
            AssignString,
            PushVar { symbol: SAY + 1 },
            CallExternal { symbol: PRINT },
            Return,
        ];
        let startup = [PushVar { symbol: HELLO }, Call { address: 0 }, Return];
        let item = [
            PushVar { symbol: NAME_SWORD },
            PushVar { symbol: NAME },
            AssignString,
            PushVar { symbol: MODEL },
            PushVar { symbol: VISUAL },
            AssignString,
            PushVar { symbol: DANCE },
            CallExternal { symbol: SET_VISUAL },
            PushInt(0),
            PushVar { symbol: HELLO },
            PushInt(0),
            CallExternal { symbol: ADD_CHOICE },
            Return,
        ];
        let mut code = Writer::new();
        let mut starts = Vec::new();
        for body in [&say[..], &startup, &item] {
            starts.push(code.position() as u32);
            for instruction in body {
                instruction.write(&mut code);
            }
        }

        let symbols = vec![
            constant("PRINT", function(1, DataType::Void, 0), external),
            Symbol::new("PRINT.PAR0", text("")),
            constant("MDL_SETVISUAL", function(1, DataType::Void, 0), external),
            Symbol::new("MDL_SETVISUAL.PAR0", text("")),
            constant("C_ITEM", SymbolKind::Class { members: 2, size: 8, offset: 0 }, none),
            Symbol::new("C_ITEM.NAME", member.clone()),
            Symbol::new("C_ITEM.VISUAL", member),
            constant("NAME_SWORD", text("Schwert"), c),
            constant("B_SAY", function(1, DataType::Void, starts[0]), c),
            Symbol::new("B_SAY.TEXT", text("")),
            constant("STARTUP", function(0, DataType::Void, starts[1]), c),
            constant("$10000", text("Hallo Welt"), c),
            constant("$10001", text("ItMw_Sword.3ds"), c),
            constant("TXT_UNUSED", text("Truhe"), c),
            constant("ANI_DANCE", text("T_Dance"), c),
            constant("ITMW_SWORD", SymbolKind::Instance { address: starts[2], count: 0 }, c),
            constant("INFO_ADDCHOICE", function(3, DataType::Void, 0), external),
            Symbol::new("INFO_ADDCHOICE.PAR0", SymbolKind::Int(vec![0])),
            Symbol::new("INFO_ADDCHOICE.PAR1", text("")),
            Symbol::new("INFO_ADDCHOICE.PAR2", SymbolKind::Int(vec![0])),
        ];
        let scripts = Script { symbols, code: code.into_inner(), ..Script::default() };
        let block = |name: &str, text: &str| CutsceneBlock {
            name: name.into(),
            message: ConversationMessage {
                name: format!("{name}.WAV"),
                text: text.into(),
                ..ConversationMessage::default()
            },
        };
        let library = CutsceneLibrary { blocks: vec![block("DIA_HELLO_15_00", "Hallo!")] };
        Sources { scripts, menu: None, library: Some(library) }
    }

    fn find<'a>(texts: &'a [Text], original: &str) -> Option<&'a Text> {
        texts.iter().find(|t| t.original == original)
    }

    #[test]
    fn finds_the_shown_texts() {
        let texts = sample().texts(Codepage::Western);
        let originals: Vec<&str> = texts.iter().map(|t| t.original.as_str()).collect();
        assert_eq!(originals.len(), 5, "{originals:?}");

        let name = find(&texts, "Schwert").unwrap();
        assert_eq!(
            (name.kind, name.sure, name.context.as_str()),
            (TextKind::Name, true, "NAME_SWORD")
        );
        assert_eq!(name.uses, ["C_ITEM.NAME"]);

        // A literal pushed in two places is a text for each, since each may need its own words.
        let said: Vec<&str> = (texts.iter())
            .filter(|t| t.original == "Hallo Welt" && t.sure)
            .map(|t| t.context.as_str())
            .collect();
        assert_eq!(said, ["STARTUP", "ITMW_SWORD"]);

        let unused = find(&texts, "Truhe").unwrap();
        assert_eq!((unused.kind, unused.sure), (TextKind::Other, false));
        assert_eq!(find(&texts, "Hallo!").unwrap().kind, TextKind::Line);
        assert!(find(&texts, "ItMw_Sword.3ds").is_none() && find(&texts, "T_Dance").is_none());
    }

    #[test]
    fn translates_and_installs() {
        let sources = sample();
        let texts = sources.texts(Codepage::Western);
        let po = to_po(&texts, &Translations::default(), "Sample", Codepage::Western)
            .replace("msgid \"Schwert\"\nmsgstr \"\"", "msgid \"Schwert\"\nmsgstr \"Меч\"")
            .replace("msgid \"Hallo!\"\nmsgstr \"\"", "msgid \"Hallo!\"\nmsgstr \"Привет!\"")
            .replace("msgid \"Truhe\"\nmsgstr \"\"", "msgid \"Truhe\"\nmsgstr \"Sunduk\"");
        let translations = Translations::from_po(&po).unwrap();
        assert_eq!(translations.len(), 3);
        assert_eq!(translations.unmatched(&texts), 0);

        let done = translate(&sources, &texts, &translations, Codepage::Cyrillic).unwrap();
        assert_eq!(done.texts, 3);
        let paths: Vec<&str> = done.files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, [SCRIPT_PATH, LIBRARY_PATHS[0], LIBRARY_PATHS[1]]);
        // Western has no Cyrillic letters, so writing with it leaves those two out.
        let western = translate(&sources, &texts, &translations, Codepage::Western).unwrap();
        assert_eq!((western.texts, western.unwritable.len()), (1, 2));

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Data")).unwrap();
        let game = Game::open(dir.path()).unwrap();
        let install = Install::new(&game, None, "Russian");
        assert_eq!(install.archive, dir.path().join("Data").join("Russian.vdf"));
        install.write(&done.files, GameVersion::Gothic2).unwrap();

        let files = Game::open(dir.path()).unwrap().mount(None).unwrap();
        let translated = Sources::load(&files).unwrap();
        let again = translated.texts(Codepage::Cyrillic);
        assert!(find(&again, "Меч").is_some_and(|t| t.context == "NAME_SWORD"));
        assert!(find(&again, "Привет!").is_some());
        assert!(find(&again, "Sunduk").is_some());
        assert!(find(&again, "Hallo Welt").is_some());
    }

    #[test]
    fn keeps_what_the_translator_did() {
        let texts = sample().texts(Codepage::Western);
        let po = "# A note of mine\nmsgctxt \"NAME_SWORD\"\nmsgid \"Schwert\"\nmsgstr \"Sword\"\n\n\
                  msgctxt \"OLD\"\nmsgid \"Gone\"\nmsgstr \"Away\"\n";
        let mut translations = Translations::from_po(po).unwrap();
        let sword = find(&texts, "Schwert").unwrap();
        let chest = find(&texts, "Truhe").unwrap();
        translations.set(chest, "Chest");
        translations.set_fuzzy(chest, true);
        assert_eq!(translations.get(chest), None);
        assert_eq!(translations.entry(chest).map(|t| t.text.as_str()), Some("Chest"));
        assert_eq!(translations.unmatched(&texts), 1);

        let again =
            Translations::from_po(&to_po(&texts, &translations, "Sample", Codepage::Western))
                .unwrap();
        assert_eq!(again.entry(sword).unwrap().comments, ["A note of mine"]);
        assert!(again.entry(chest).unwrap().fuzzy);
        assert_eq!(again.unmatched(&texts), 1);
        assert_eq!(again.len(), 2);

        translations.set(chest, "Kiste");
        assert_eq!(translations.get(chest), Some("Kiste"));
        translations.set(chest, "");
        assert!(translations.entry(chest).is_none());
    }

    #[test]
    fn installs_a_mods_translation_through_its_ini() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Data/modvdf")).unwrap();
        std::fs::create_dir_all(root.join("System")).unwrap();
        std::fs::write(root.join("Data/modvdf/Big.mod"), b"").unwrap();
        let ini = root.join("System/Big.ini");
        std::fs::write(&ini, "[INFO]\r\nTitle=Big\r\n[FILES]\r\nVDF=Big.mod\r\n").unwrap();

        let game = Game::open(root).unwrap();
        let install = Install::new(&game, game.find_mod("big"), "Big_RU");
        let files = vec![("_WORK/DATA/README.TXT".to_owned(), b"hi".to_vec())];
        install.write(&files, GameVersion::Gothic2).unwrap();
        install.write(&files, GameVersion::Gothic2).unwrap();
        assert!(root.join("Data/modvdf/Big_RU.mod").is_file());
        let text = std::fs::read_to_string(&ini).unwrap();
        assert_eq!(text, "[INFO]\r\nTitle=Big\r\n[FILES]\r\nVDF=Big.mod  Big_RU.mod\r\n");
        assert!(
            std::fs::read_to_string(ini.with_extension("ini.bak"))
                .unwrap()
                .ends_with("VDF=Big.mod\r\n")
        );
        assert_eq!(Game::open(root).unwrap().find_mod("big").unwrap().archives.len(), 2);
    }

    #[test]
    fn names_the_archive_in_the_ini() {
        let ini = "[INFO]\r\nTitle=Mod\r\n[FILES]\r\nVDF=Mod.mod  Mod_Tex.mod\r\n";
        assert_eq!(
            name_archive(ini, "Russian.mod").as_deref(),
            Some("[INFO]\r\nTitle=Mod\r\n[FILES]\r\nVDF=Mod.mod  Mod_Tex.mod  Russian.mod\r\n")
        );
        assert_eq!(name_archive(ini, "MOD_TEX.MOD"), None);
    }

    #[test]
    fn tells_words_from_names() {
        for text in
            ["Truhe", "Schwert", "Ende", "Огонь", "Hello there.", "Sword of 1000 truths", "НАЗАД"]
        {
            assert!(reads_like_text(text), "{text}");
        }
        for name in [
            "HUM_BODY_NAKED0",
            "T_STAND_2_SIT",
            "Humans_Mage.mds",
            "ItMw_1H.3ds",
            "42",
            "",
            "CHESTSMALL",
        ] {
            assert!(!reads_like_text(name), "{name}");
        }
    }
}

/// A text's translation, as a `.po` file keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Translation {
    pub text: String,
    /// Marked for review: gettext leaves such a translation out, and so does writing one.
    pub fuzzy: bool,
    /// The translator's own comments.
    pub comments: Vec<String>,
}

impl Translation {
    /// Whether it goes into the game: there is one, and it is not marked for review.
    pub fn is_done(&self) -> bool {
        !self.text.is_empty() && !self.fuzzy
    }
}

/// Translations by context and original text, as a `.po` file pairs them. Translations of texts
/// the game does not have are kept too, so that saving the file does not lose them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Translations {
    /// By context, then by original text, to look up without copying either.
    by_text: HashMap<String, HashMap<String, Translation>>,
    /// The file's header, kept as it was read.
    header: Option<String>,
}

impl Translations {
    pub fn from_po(text: &str) -> Result<Self, PoError> {
        let mut translations = Self::default();
        for entry in po::parse(text)? {
            if entry.id.is_empty() {
                if !entry.obsolete && translations.header.is_none() {
                    translations.header = Some(entry.translation);
                }
                continue;
            }
            if entry.translation.is_empty() && entry.comments.is_empty() {
                continue;
            }
            let translation = Translation {
                text: entry.translation,
                fuzzy: entry.fuzzy,
                comments: entry.comments,
            };
            let context =
                translations.by_text.entry(entry.context.unwrap_or_default()).or_default();
            context.insert(entry.id, translation);
        }
        Ok(translations)
    }

    /// The translation to write into the game, if it is done.
    pub fn get(&self, text: &Text) -> Option<&str> {
        self.entry(text).filter(|t| t.is_done()).map(|t| t.text.as_str())
    }

    pub fn entry(&self, text: &Text) -> Option<&Translation> {
        self.by_text.get(&text.context)?.get(&text.original)
    }

    /// Sets a text's translation, or takes it away if it is empty and has no comments. A
    /// translation set here is no longer marked for review.
    pub fn set(&mut self, text: &Text, translation: &str) {
        let context = self.by_text.entry(text.context.clone()).or_default();
        let entry = context.entry(text.original.clone()).or_default();
        entry.text = translation.to_owned();
        entry.fuzzy = false;
        if entry.text.is_empty() && entry.comments.is_empty() {
            context.remove(&text.original);
        }
    }

    pub fn set_fuzzy(&mut self, text: &Text, fuzzy: bool) {
        if let Some(entry) = (self.by_text.get_mut(&text.context))
            .and_then(|context| context.get_mut(&text.original))
        {
            entry.fuzzy = fuzzy;
        }
    }

    /// How many translations are done, of texts the game has or not.
    pub fn len(&self) -> usize {
        self.by_text.values().flat_map(HashMap::values).filter(|t| t.is_done()).count()
    }

    pub fn is_empty(&self) -> bool {
        !self.by_text.values().flat_map(HashMap::values).any(Translation::is_done)
    }

    /// Translations of texts the game does not have, as when a mod changed a line since.
    pub fn unmatched(&self, texts: &[Text]) -> usize {
        let known = known(texts);
        self.orphans(&known).count()
    }

    fn orphans<'a>(
        &'a self,
        known: &'a HashSet<(&str, &str)>,
    ) -> impl Iterator<Item = (&'a str, &'a str, &'a Translation)> + 'a {
        (self.by_text.iter())
            .flat_map(|(c, originals)| {
                originals.iter().map(move |(o, t)| (c.as_str(), o.as_str(), t))
            })
            .filter(|(c, o, t)| !t.text.is_empty() && !known.contains(&(*c, *o)))
    }
}

fn known(texts: &[Text]) -> HashSet<(&str, &str)> {
    texts.iter().map(|t| (t.context.as_str(), t.original.as_str())).collect()
}

/// A `.po` file of the texts with their translations. Translations of texts the game does not
/// have follow as obsolete entries, as gettext keeps them.
pub fn to_po(
    texts: &[Text],
    translations: &Translations,
    game: &str,
    codepage: Codepage,
) -> String {
    let header = translations.header.clone().unwrap_or_else(|| {
        format!(
            "Project-Id-Version: {game}\n\
             Content-Type: text/plain; charset=UTF-8\n\
             Content-Transfer-Encoding: 8bit\n\
             X-Generator: Adanos\n\
             X-Adanos-Codepage: {}\n",
            codepage.id(),
        )
    });
    let mut entries = vec![PoEntry { translation: header, ..PoEntry::default() }];
    for text in texts {
        let mut notes = vec![text.kind.label().to_owned()];
        if !text.uses.is_empty() {
            notes[0] = format!("{} · {}", text.kind.label(), text.uses.join(", "));
        }
        if !text.sure {
            notes.push("Adanos is not sure the game shows this. Leave it empty to keep it.".into());
        }
        let translation = translations.entry(text).cloned().unwrap_or_default();
        entries.push(PoEntry {
            comments: translation.comments,
            notes,
            fuzzy: translation.fuzzy,
            obsolete: false,
            context: Some(text.context.clone()),
            id: text.original.clone(),
            translation: translation.text,
        });
    }
    let known = known(texts);
    let mut orphans: Vec<_> = translations.orphans(&known).collect();
    orphans.sort_by_key(|(c, o, _)| (*c, *o));
    for (context, original, translation) in orphans {
        entries.push(PoEntry {
            comments: translation.comments.clone(),
            fuzzy: translation.fuzzy,
            obsolete: true,
            context: Some(context.to_owned()),
            id: original.to_owned(),
            translation: translation.text.clone(),
            ..PoEntry::default()
        });
    }
    po::write(&entries)
}

/// What writing a translation did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Translated {
    /// The archive's files, by their paths in it.
    pub files: Vec<(String, Vec<u8>)>,
    /// How many texts were translated.
    pub texts: usize,
    /// Texts whose translations have letters the code page has no byte for, by context. They are
    /// left as they were.
    pub unwritable: Vec<String>,
}

/// Puts the translations into copies of the files, encoded with `codepage`, the one the
/// translation's fonts are made for. Only files with a translated text are given.
pub fn translate(
    sources: &Sources,
    texts: &[Text],
    translations: &Translations,
    codepage: Codepage,
) -> Result<Translated, Error> {
    let mut scripts = sources.scripts.clone();
    let mut menu = sources.menu.clone();
    let mut library = sources.library.clone();
    let (mut changed, mut done) = (HashSet::new(), Translated::default());
    for text in texts {
        let Some(translation) = translations.get(text) else { continue };
        let Some(encoded) = codepage.encode(translation) else {
            done.unwritable.push(text.context.clone());
            continue;
        };
        done.texts += 1;
        for place in &text.places {
            match *place {
                Place::Symbol { origin, symbol, index } => {
                    let script = match origin {
                        Origin::Menu => menu.as_mut(),
                        _ => Some(&mut scripts),
                    };
                    let value =
                        script.and_then(|s| s.symbols.get_mut(symbol as usize)).and_then(|s| {
                            match &mut s.kind {
                                SymbolKind::String(values) => values.get_mut(index),
                                _ => None,
                            }
                        });
                    if let Some(value) = value {
                        value.clone_from(&encoded);
                        changed.insert(origin);
                    }
                }
                Place::Block(index) => {
                    if let Some(block) = library.as_mut().and_then(|l| l.blocks.get_mut(index)) {
                        block.message.text.clone_from(&encoded);
                        changed.insert(Origin::Library);
                    }
                }
            }
        }
    }

    let encode = |what: &'static str| move |source| Error::Encode { what, source };
    if changed.contains(&Origin::Scripts) {
        let data = scripts.to_bytes().map_err(encode("the scripts"))?;
        done.files.push((SCRIPT_PATH.to_owned(), data));
    }
    if let Some(menu) = menu.filter(|_| changed.contains(&Origin::Menu)) {
        done.files.push((MENU_PATH.to_owned(), menu.to_bytes().map_err(encode("the menus"))?));
    }
    if let Some(library) = library.filter(|_| changed.contains(&Origin::Library)) {
        // The engine reads whichever of the two it finds, so both are given.
        let [binary, ascii] = LIBRARY_PATHS;
        let lines = encode("the spoken lines");
        done.files.push((binary.to_owned(), library.to_bytes(Format::Binsafe).map_err(lines)?));
        let lines = encode("the spoken lines");
        done.files.push((ascii.to_owned(), library.to_bytes(Format::Ascii).map_err(lines)?));
    }
    Ok(done)
}

/// Where a translation's archive goes. The engine loads every `.vdf` in `Data` for the game and
/// for every mod, and a mod's `.mod` archives from `Data/modvdf` only for that mod, if its
/// `.ini` names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub archive: PathBuf,
    /// The mod's `.ini`, which has to name the archive.
    pub ini: Option<PathBuf>,
}

impl Install {
    /// `name` without extension, like `Russian`.
    pub fn new(game: &Game, with_mod: Option<&Mod>, name: &str) -> Self {
        let data = child(&game.root, "Data").unwrap_or_else(|| game.root.join("Data"));
        match with_mod {
            Some(m) => {
                let modvdf = child(&data, "modvdf").unwrap_or_else(|| data.join("ModVDF"));
                Self { archive: modvdf.join(format!("{name}.mod")), ini: Some(m.ini.clone()) }
            }
            None => Self { archive: data.join(format!("{name}.vdf")), ini: None },
        }
    }

    /// Writes the archive, replacing one of the same name, and names it in the mod's `.ini`,
    /// keeping the `.ini` as it was beside it with `.bak` added the first time.
    pub fn write(&self, files: &[(String, Vec<u8>)], game: GameVersion) -> Result<(), Error> {
        use zenkit::vfs::DiskOptions;
        use zenkit::vfs::Node;
        use zenkit::vfs::Vfs;

        let mut vfs = Vfs::new();
        let now = SystemTime::now();
        for (path, data) in files {
            let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
            let node = Node::file(name, data.clone(), now);
            let dir =
                vfs.mkdir(dir).map_err(|source| Error::Encode { what: "the archive", source })?;
            dir.insert(node).map_err(|source| Error::Encode { what: "the archive", source })?;
        }
        let io = |path: &Path| {
            let path = path.to_owned();
            move |source| Error::Write { path, source }
        };
        if let Some(dir) = self.archive.parent() {
            std::fs::create_dir_all(dir).map_err(io(dir))?;
        }
        let mut options = DiskOptions::new(game);
        options.comment = "A translation made with Adanos".into();
        // Written beside the old one first, so a failure leaves it as it was.
        let staging = self.archive.with_extension("adanos-new");
        let file = std::fs::File::create(&staging).map_err(io(&staging))?;
        if let Err(source) = vfs.write_disk(file, &options) {
            let _ = std::fs::remove_file(&staging);
            return Err(Error::Encode { what: "the archive", source });
        }
        std::fs::rename(&staging, &self.archive).map_err(io(&self.archive))?;

        if let Some(ini) = &self.ini {
            let name = self.archive.file_name().unwrap_or_default().to_string_lossy();
            let bytes =
                std::fs::read(ini).map_err(|source| Error::Io { path: ini.clone(), source })?;
            let text: String = bytes.iter().map(|&b| char::from(b)).collect();
            if let Some(text) = name_archive(&text, &name) {
                let backup = ini.with_extension("ini.bak");
                if !backup.exists() {
                    std::fs::copy(ini, &backup).map_err(io(&backup))?;
                }
                let bytes: Vec<u8> =
                    text.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
                std::fs::write(ini, bytes).map_err(io(ini))?;
            }
        }
        Ok(())
    }
}

/// The `.ini` with `archive` added to `VDF=` in `[FILES]`, or `None` if it is there already.
/// GothicStarter separates the archives with two spaces.
fn name_archive(ini: &str, archive: &str) -> Option<String> {
    let mut section = String::new();
    let mut out = String::with_capacity(ini.len() + archive.len() + 2);
    let mut added = false;
    for line in ini.split_inclusive('\n') {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_ascii_uppercase();
        } else if section == "FILES"
            && !added
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim().eq_ignore_ascii_case("VDF")
        {
            if value.split_whitespace().any(|a| a.eq_ignore_ascii_case(archive)) {
                return None;
            }
            let ending = &line[line.trim_end().len()..];
            let value = value.trim();
            let joined =
                if value.is_empty() { archive.to_owned() } else { format!("{value}  {archive}") };
            out.push_str(&format!("{}={joined}{ending}", key.trim_end()));
            added = true;
            continue;
        }
        out.push_str(line);
    }
    added.then_some(out)
}
