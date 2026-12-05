//! What Adanos reads from a Gothic game, kept apart from its window so that it can be tested and
//! used without one: the game's folder and archives, its scripts run to fill every instance in,
//! the text of every spoken line, and the game's saves.

mod codepage;
pub mod conflicts;
mod content;
mod dialogue;
mod game;
pub mod po;
pub mod save;
pub mod translation;
pub mod voice;

use std::path::PathBuf;

pub use codepage::Codepage;
pub use content::Body;
pub use content::Class;
pub use content::Content;
pub use content::Dialogue;
pub use content::Entry;
pub use content::Kind;
pub use content::Member;
pub use content::Names;
pub use content::Npc;
pub use content::SCRIPT_PATH;
pub use content::Said;
pub use content::Value;
pub use dialogue::Choice;
pub use dialogue::Line;
pub use dialogue::Speaker;
pub use game::Files;
pub use game::Game;
pub use game::Mod;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{} is not a Gothic folder: it has neither Data nor _work", .0.display())]
    NotAGame(PathBuf),
    #[error("cannot read {}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot open the archive {}", path.display())]
    Archive {
        path: PathBuf,
        #[source]
        source: zenkit::Error,
    },
    #[error("cannot read {path} from the archives")]
    Read {
        path: String,
        #[source]
        source: zenkit::Error,
    },
    #[error("the game has no compiled scripts ({SCRIPT_PATH})")]
    NoScripts,
    #[error("cannot read the scripts")]
    Script(#[source] zenkit::Error),
    #[error("cannot read the cutscene library")]
    Library(#[source] zenkit::Error),
    #[error("cannot open the save {}", path.display())]
    Save {
        path: PathBuf,
        #[source]
        source: zenkit::Error,
    },
    #[error("cannot write the save {}", path.display())]
    WriteSave {
        path: PathBuf,
        #[source]
        source: zenkit::Error,
    },
    #[error("cannot write {what}")]
    Encode {
        what: &'static str,
        #[source]
        source: zenkit::Error,
    },
    #[error("cannot write {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl Error {
    /// The error with every cause after it, like `cannot read the scripts: the data ends early`.
    pub fn report(&self) -> String {
        let mut report = self.to_string();
        let mut source = std::error::Error::source(self);
        while let Some(cause) = source {
            report.push_str(": ");
            report.push_str(&cause.to_string());
            source = cause.source();
        }
        report
    }
}
