//! Gettext `.po` files, as far as translations of a game need them: one form per text, with
//! contexts, comments, the `fuzzy` flag and obsolete entries. Plural forms are read as their first
//! form; references and previous strings are not kept.

use std::fmt::Write as _;

/// One entry: what is translated, and its translation, empty if there is none yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PoEntry {
    /// The translator's own comments (`# `), one per line.
    pub comments: Vec<String>,
    /// Comments for the translator (`#.`), one per line.
    pub notes: Vec<String>,
    pub fuzzy: bool,
    /// An entry kept for a text that is gone (`#~`), so that its translation is not lost.
    pub obsolete: bool,
    pub context: Option<String>,
    pub id: String,
    pub translation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct PoError {
    pub line: usize,
    pub message: String,
}

/// Writes entries, the first being the header if its `id` is empty.
pub fn write(entries: &[PoEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        for comment in &entry.comments {
            for line in comment.lines() {
                let _ = writeln!(out, "# {line}");
            }
        }
        for note in &entry.notes {
            for line in note.lines() {
                let _ = writeln!(out, "#. {line}");
            }
        }
        if entry.fuzzy {
            out.push_str("#, fuzzy\n");
        }
        let prefix = if entry.obsolete { "#~ " } else { "" };
        let mut field = |keyword: &str, text: String| {
            for (i, line) in text.lines().enumerate() {
                let keyword = if i == 0 { keyword } else { "" };
                let gap = if i == 0 { " " } else { "" };
                let _ = writeln!(out, "{prefix}{keyword}{gap}{line}");
            }
        };
        if let Some(context) = &entry.context {
            field("msgctxt", quote(context));
        }
        field("msgid", lines(&entry.id));
        field("msgstr", lines(&entry.translation));
        out.push('\n');
    }
    out
}

/// Reads a file's entries, the header among them. Obsolete entries (`#~`) are left out.
pub fn parse(text: &str) -> Result<Vec<PoEntry>, PoError> {
    #[derive(PartialEq)]
    enum Field {
        None,
        Context,
        Id,
        Plural,
        Translation,
        /// A plural form after the first, which is skipped.
        OtherForm,
    }

    let mut entries = Vec::new();
    let mut entry = PoEntry::default();
    let mut field = Field::None;
    let mut started = false;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);

    for (number, line) in (1..).zip(text.lines()) {
        let mut line = line.trim();
        let fail = |message: &str| PoError { line: number, message: message.to_owned() };
        let obsolete = line.starts_with("#~");
        if obsolete {
            line = line[2..].trim_start();
            // `#~|` holds the previous wording of an obsolete entry, which is not kept.
            if line.starts_with('|') {
                continue;
            }
        }
        if line.is_empty() {
            continue;
        }
        // A comment or a new keyword after a translation starts the next entry.
        let starts_entry =
            line.starts_with('#') || line.starts_with("msgctxt") || line.starts_with("msgid ");
        if starts_entry && matches!(field, Field::Translation | Field::OtherForm) {
            entries.push(std::mem::take(&mut entry));
            field = Field::None;
            started = false;
        }
        if obsolete {
            entry.obsolete = true;
        }
        if let Some(comment) = line.strip_prefix('#') {
            if let Some(note) = comment.strip_prefix('.') {
                entry.notes.push(note.trim().to_owned());
            } else if let Some(flags) = comment.strip_prefix(',') {
                entry.fuzzy |= flags.split(',').any(|f| f.trim() == "fuzzy");
            } else if comment.is_empty() || comment.starts_with(' ') {
                entry.comments.push(comment.trim().to_owned());
            }
            continue;
        }
        let (keyword, rest) = match line.find('"') {
            Some(at) => (line[..at].trim(), &line[at..]),
            None => return Err(fail("expected a quoted string")),
        };
        let value = unquote(rest).ok_or_else(|| fail("the string is not closed"))?;
        match keyword {
            "" => match field {
                Field::Context => entry.context.get_or_insert_default().push_str(&value),
                Field::Id => entry.id.push_str(&value),
                Field::Translation => entry.translation.push_str(&value),
                Field::Plural | Field::OtherForm => {}
                Field::None => return Err(fail("a string outside an entry")),
            },
            "msgctxt" => {
                entry.context = Some(value);
                field = Field::Context;
            }
            "msgid" => {
                entry.id = value;
                field = Field::Id;
                started = true;
            }
            "msgid_plural" => field = Field::Plural,
            "msgstr" | "msgstr[0]" if started => {
                entry.translation = value;
                field = Field::Translation;
            }
            k if k.starts_with("msgstr[") && started => field = Field::OtherForm,
            _ => return Err(fail(&format!("unexpected `{keyword}`"))),
        }
    }
    if started {
        entries.push(entry);
    }
    Ok(entries)
}

/// A string as editors write it: text of several lines, like the header, one line to a string.
fn lines(text: &str) -> String {
    let parts: Vec<&str> = text.split_inclusive('\n').collect();
    if parts.len() < 2 {
        return quote(text);
    }
    let mut out = String::from("\"\"");
    for part in parts {
        out.push('\n');
        out.push_str(&quote(part));
    }
    out
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of a quoted string, which must be all that is left of the line.
fn unquote(quoted: &str) -> Option<String> {
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            return None;
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_back() {
        let entries = vec![
            PoEntry {
                id: String::new(),
                translation: "Content-Type: text/plain; charset=UTF-8\n".into(),
                ..PoEntry::default()
            },
            PoEntry {
                notes: vec!["Choice".into(), "Info_AddChoice".into()],
                context: Some("DIA_XARDAS_HELLO_INFO".into()),
                id: "Say \"hello\"\\\n\tand go".into(),
                translation: "Скажи «привет»".into(),
                ..PoEntry::default()
            },
            PoEntry {
                comments: vec!["Kept short: the font is wide".into()],
                fuzzy: true,
                id: "Truhe".into(),
                ..PoEntry::default()
            },
            PoEntry {
                obsolete: true,
                context: Some("GONE".into()),
                id: "Alt\nzwei Zeilen".into(),
                translation: "Старый".into(),
                ..PoEntry::default()
            },
        ];
        assert_eq!(parse(&write(&entries)).unwrap(), entries);
    }

    #[test]
    fn reads_what_editors_write() {
        let text = "\u{feff}# Translator's comment\n\
            msgid \"\"\n\
            msgstr \"\"\n\
            \"Language: ru\\n\"\n\
            \n\
            #: somewhere\n\
            #, fuzzy, c-format\n\
            msgctxt \"A\"\n\
            msgid \"\"\n\
            \"long \"\n\
            \"text\"\n\
            msgstr \"длинный \"\n\
            \"текст\"\n\
            msgid \"one\"\n\
            msgid_plural \"many\"\n\
            msgstr[0] \"один\"\n\
            msgstr[1] \"много\"\n\
            #~| msgid \"older\"\n\
            #~ msgid \"gone\"\n\
            #~ msgstr \"нет\"\n";
        let entries = parse(text).unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].comments, ["Translator's comment"]);
        assert!(entries[3].obsolete && entries[3].id == "gone" && entries[3].translation == "нет");
        assert_eq!(entries[0].translation, "Language: ru\n");
        assert_eq!(entries[1].context.as_deref(), Some("A"));
        assert_eq!(
            (entries[1].id.as_str(), entries[1].translation.as_str()),
            ("long text", "длинный текст")
        );
        assert!(entries[1].fuzzy);
        assert_eq!((entries[2].id.as_str(), entries[2].translation.as_str()), ("one", "один"));
        assert!(!entries[2].fuzzy);
    }

    #[test]
    fn says_where_it_fails() {
        assert_eq!(parse("msgid \"a\"\nmsgstr \"b").unwrap_err().line, 2);
        assert_eq!(parse("msgid a").unwrap_err().line, 1);
        assert_eq!(parse("\"stray\"").unwrap_err().line, 1);
    }
}
