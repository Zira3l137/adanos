//! The app's own settings, kept between runs in `adanos/settings.toml` in the user's config folder.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

/// How many games the welcome screen offers to open again.
const RECENT: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: ThemeChoice,
    pub material: Material,
    /// The games opened last, latest first.
    pub recent: Vec<Recent>,
    /// The `.po` file each game's translation is kept in, by [`translation_key`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub translations: BTreeMap<String, PathBuf>,
}

/// What a translation belongs to: a game folder, and the mod it runs, if any.
pub fn translation_key(game: &Path, with_mod: Option<&str>) -> String {
    match with_mod {
        Some(id) => format!("{} | {id}", game.display()),
        None => game.display().to_string(),
    }
}

impl gpui_kit::Global for Prefs {}

/// A game opened before, with what it was opened with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    /// The mod's id, the name of its `.ini`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#mod: Option<String>,
    /// A code page chosen over the one found in the texts, by its id, like `1250`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codepage: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];
}

/// What the window shows behind its chrome. Mica needs Windows 11 22H2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Material {
    #[default]
    Solid,
    Mica,
    MicaAlt,
}

impl Material {
    pub const ALL: [Self; 3] = [Self::Solid, Self::Mica, Self::MicaAlt];
}

impl Prefs {
    /// The saved settings, or the defaults if there are none or they cannot be read.
    pub fn load() -> Self {
        let Some(path) = path() else { return Self::default() };
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|error| {
                eprintln!("adanos: ignoring {}: {error}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let path = path().ok_or_else(|| io::Error::other("there is no config folder"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_text())
    }

    /// Puts a game first among the recent ones, replacing what it was opened with before.
    pub fn remember(&mut self, game: Recent) {
        self.recent.retain(|r| r.path != game.path);
        self.recent.insert(0, game);
        self.recent.truncate(RECENT);
    }

    pub fn recent_for(&self, path: &std::path::Path) -> Option<&Recent> {
        self.recent.iter().find(|r| r.path == path)
    }

    fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    fn to_text(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("adanos").join("settings.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recent(path: &str) -> Recent {
        Recent { path: path.into(), r#mod: None, codepage: None }
    }

    #[test]
    fn round_trips() {
        let mut prefs = Prefs { theme: ThemeChoice::Dark, ..Prefs::default() };
        prefs.remember(Recent {
            path: "/games/Gothic II".into(),
            r#mod: Some("Archolos".into()),
            codepage: Some("1251".into()),
        });
        prefs.remember(recent("/games/Gothic"));
        let key = translation_key(Path::new("/games/Gothic II"), Some("Archolos"));
        prefs.translations.insert(key, "/translations/archolos-en.po".into());
        assert_eq!(Prefs::parse(&prefs.to_text()).unwrap(), prefs);
    }

    #[test]
    fn missing_and_unknown_keys_are_fine() {
        assert_eq!(Prefs::parse("").unwrap(), Prefs::default());
        let prefs = Prefs::parse("material = \"mica\"\nfont = \"big\"").unwrap();
        assert_eq!(prefs.material, Material::Mica);
        assert!(Prefs::parse("material = \"acrylic\"").is_err());
    }

    #[test]
    fn keeps_the_latest_games_first() {
        let mut prefs = Prefs::default();
        for i in 0..10 {
            prefs.remember(recent(&format!("/g{i}")));
        }
        prefs.remember(recent("/g5"));
        let paths: Vec<_> = prefs.recent.iter().map(|r| r.path.display().to_string()).collect();
        assert_eq!(paths, ["/g5", "/g9", "/g8", "/g7", "/g6", "/g4", "/g3", "/g2"]);
    }
}
