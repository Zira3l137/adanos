//! What a dialogue says, read from its code without running it: each `AI_Output` call names the
//! line spoken, and each `Info_AddChoice` a choice and the function it leads to.

use std::collections::HashSet;

use zenkit::daedalus::Instruction;
use zenkit::daedalus::Script;
use zenkit::daedalus::SymbolKind;

/// Who says a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Speaker {
    /// `self`: the NPC the dialogue belongs to.
    Npc,
    /// `other`: the hero.
    Hero,
    /// Anyone else, by the instance's name.
    Other(String),
}

/// One spoken line: the name of its block in the cutscene library, which holds its text and the
/// voice file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub speaker: Speaker,
    pub block: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// As the scripts store it, in Latin-1.
    pub text: String,
    /// The function the choice runs, by name.
    pub function: String,
    pub lines: Vec<Line>,
    pub choices: Vec<Choice>,
}

/// Choices lead to functions that add more; past this depth they are cut off, which only a
/// script that adds a choice leading back to itself reaches.
const MAX_DEPTH: usize = 12;

/// Finds where each function's code ends: where the next one's begins.
pub(crate) struct Code<'a> {
    script: &'a Script,
    starts: Vec<u32>,
    ai_output: Option<u32>,
    add_choice: Option<u32>,
    npc: Option<u32>,
    hero: Option<u32>,
}

impl<'a> Code<'a> {
    pub(crate) fn new(script: &'a Script) -> Self {
        let mut starts: Vec<u32> = (script.symbols.iter())
            .filter(|s| s.has_code())
            .filter_map(|s| s.kind.address())
            .collect();
        starts.sort_unstable();
        starts.dedup();
        Self {
            script,
            starts,
            ai_output: script.index_of("AI_OUTPUT"),
            add_choice: script.index_of("INFO_ADDCHOICE"),
            npc: script.index_of("SELF"),
            hero: script.index_of("OTHER"),
        }
    }

    /// The instructions of the function, prototype or instance starting at `address`.
    fn body(&self, address: u32) -> Vec<Instruction> {
        let next = self.starts.partition_point(|&a| a <= address);
        let end = self.starts.get(next).copied().unwrap_or(self.script.code.len() as u32);
        let mut out = Vec::new();
        let mut at = address;
        while at < end {
            let Ok(instruction) = self.script.instruction_at(at) else { break };
            at += instruction.size();
            out.push(instruction);
        }
        out
    }

    /// The lines a function speaks and the choices it adds, in the order of its code, whatever
    /// branch they are on.
    pub(crate) fn dialogue(&self, function: u32) -> (Vec<Line>, Vec<Choice>) {
        self.dialogue_at(function, &mut HashSet::new(), 0)
    }

    fn dialogue_at(
        &self,
        function: u32,
        seen: &mut HashSet<u32>,
        depth: usize,
    ) -> (Vec<Line>, Vec<Choice>) {
        let (mut lines, mut choices) = (Vec::new(), Vec::new());
        let Some(symbol) = self.script.symbol(function) else { return (lines, choices) };
        let Some(address) = symbol.has_code().then(|| symbol.kind.address()).flatten() else {
            return (lines, choices);
        };
        if depth > MAX_DEPTH || !seen.insert(function) {
            return (lines, choices);
        }

        let body = self.body(address);
        for (at, instruction) in body.iter().enumerate() {
            let Instruction::CallExternal { symbol: called } = *instruction else { continue };
            let args = &body[at.saturating_sub(3)..at];
            if Some(called) == self.ai_output {
                if let [speaker, _, text] = args
                    && let Some(block) = self.string_constant(text)
                {
                    lines.push(Line { speaker: self.speaker(speaker), block });
                }
            } else if Some(called) == self.add_choice
                && let [_, text, Instruction::PushInt(target)] = args
                && let Some(text) = self.string_constant(text)
                && let Some(target) = u32::try_from(*target).ok()
                && let Some(name) = self.script.symbol(target).map(|s| s.name.clone())
            {
                let (lines, nested) = self.dialogue_at(target, seen, depth + 1);
                choices.push(Choice { text, function: name, lines, choices: nested });
            }
        }
        seen.remove(&function);
        (lines, choices)
    }

    fn string_constant(&self, instruction: &Instruction) -> Option<String> {
        let (Instruction::PushVar { symbol } | Instruction::PushArrayVar { symbol, .. }) =
            *instruction
        else {
            return None;
        };
        let index = match *instruction {
            Instruction::PushArrayVar { index, .. } => usize::from(index),
            _ => 0,
        };
        match &self.script.symbol(symbol)?.kind {
            SymbolKind::String(values) => values.get(index).cloned(),
            _ => None,
        }
    }

    fn speaker(&self, instruction: &Instruction) -> Speaker {
        let symbol = match *instruction {
            Instruction::PushInstance { symbol } | Instruction::PushVar { symbol } => symbol,
            _ => return Speaker::Other("?".into()),
        };
        if Some(symbol) == self.npc {
            Speaker::Npc
        } else if Some(symbol) == self.hero {
            Speaker::Hero
        } else {
            Speaker::Other(self.script.symbol(symbol).map_or("?".into(), |s| s.name.clone()))
        }
    }
}
