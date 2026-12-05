//! A game's folder, and its files as the engine sees them: its archives first, then the folder.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use zenkit::GameVersion;
use zenkit::vfs::Overwrite;
use zenkit::vfs::Vfs;

use crate::Error;

/// A Gothic installation: its archives, and the mods GothicStarter can start in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    pub root: PathBuf,
    /// The `.vdf` and `.mod` files in `Data`, which the engine always mounts.
    pub archives: Vec<PathBuf>,
    pub mods: Vec<Mod>,
}

/// A mod GothicStarter lists, from its `.ini` in `System`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mod {
    /// The `.ini`'s name without the extension, which identifies the mod.
    pub id: String,
    pub title: String,
    /// Its archives, found in `Data/modvdf` or `Data`.
    pub archives: Vec<PathBuf>,
    /// Archives its `.ini` names that are not there.
    pub missing: Vec<String>,
    pub ini: PathBuf,
}

impl Game {
    /// Reads what a game folder holds. It needs a `Data` folder or a `_work` folder.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, Error> {
        let root = root.into();
        let data = child(&root, "Data");
        if data.is_none() && child(&root, "_work").is_none() {
            return Err(Error::NotAGame(root));
        }

        let mut archives = Vec::new();
        if let Some(data) = &data {
            for path in read_dir(data)? {
                if has_extension(&path, &["vdf", "mod"]) && path.is_file() {
                    archives.push(path);
                }
            }
        }
        archives.sort();

        let mut mods = Vec::new();
        if let Some(system) = child(&root, "System") {
            for path in read_dir(&system)? {
                if !has_extension(&path, &["ini"]) {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else { continue };
                let text: String = bytes.iter().map(|&b| char::from(b)).collect();
                let Some(ini) = ModIni::parse(&text) else { continue };
                let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let (mut found, mut missing) = (Vec::new(), Vec::new());
                for name in ini.archives {
                    let at = data.as_ref().and_then(|data| {
                        child(data, "modvdf")
                            .and_then(|modvdf| child(&modvdf, &name))
                            .or_else(|| child(data, &name))
                    });
                    match at {
                        Some(path) => found.push(path),
                        None => missing.push(name),
                    }
                }
                let title = ini.title.unwrap_or_else(|| id.clone());
                mods.push(Mod { id, title, archives: found, missing, ini: path });
            }
        }
        mods.sort_by_key(|m| m.title.to_lowercase());
        Ok(Self { root, archives, mods })
    }

    /// Which game this is, by its program: `Gothic2.exe` is Gothic 2's.
    pub fn version(&self) -> GameVersion {
        let has = |program: &str| {
            child(&self.root, "System").and_then(|system| child(&system, program)).is_some()
        };
        if has("GothicMod.exe") && !has("Gothic2.exe") {
            GameVersion::Gothic1
        } else {
            GameVersion::Gothic2
        }
    }

    /// The folder's name, to call the game by.
    pub fn name(&self) -> String {
        self.root.file_name().unwrap_or(self.root.as_os_str()).to_string_lossy().into_owned()
    }

    pub fn find_mod(&self, id: &str) -> Option<&Mod> {
        self.mods.iter().find(|m| m.id.eq_ignore_ascii_case(id))
    }

    /// Mounts the archives, with a mod's on top if one is given, the way the engine does: a file
    /// in a newer archive wins over the same file in an older one.
    pub fn mount(&self, with: Option<&Mod>) -> Result<Files, Error> {
        let mut archives = self.archives.clone();
        if let Some(m) = with {
            archives.extend(m.archives.iter().cloned());
        }
        let mut vfs = Vfs::new();
        for archive in &archives {
            vfs.mount_disk(archive, Overwrite::Older)
                .map_err(|source| Error::Archive { path: archive.clone(), source })?;
        }
        Ok(Files { vfs, speech: speech_files(&self.root), root: self.root.clone() })
    }
}

/// A game's files: what its archives hold, and what lies in its folder.
#[derive(Debug)]
pub struct Files {
    vfs: Vfs,
    root: PathBuf,
    /// The voices in `_work/Data/Sound/Speech`, by their names in upper case.
    speech: HashMap<String, PathBuf>,
}

impl Files {
    /// The file at a game path like `_WORK/DATA/SCRIPTS/_COMPILED/GOTHIC.DAT`, from the archives
    /// or else from the folder, ignoring case. Empty files in the folder are left out: mods ship
    /// such stand-ins next to the archives that hold the real ones.
    pub fn read(&self, path: &str) -> Result<Option<Cow<'_, [u8]>>, Error> {
        if let Some(node) = self.vfs.resolve(path) {
            let data =
                node.try_data().map_err(|source| Error::Read { path: path.into(), source })?;
            if let Some(data) = data {
                return Ok(Some(Cow::Borrowed(data)));
            }
        }
        let mut on_disk = Some(self.root.clone());
        for part in path.split('/').filter(|p| !p.is_empty()) {
            on_disk = on_disk.and_then(|dir| child(&dir, part));
        }
        match on_disk {
            Some(file) if file.is_file() => {
                let data =
                    std::fs::read(&file).map_err(|source| Error::Io { path: file, source })?;
                Ok((!data.is_empty()).then_some(Cow::Owned(data)))
            }
            _ => Ok(None),
        }
    }

    /// A spoken line's sound file, like `DIA_XARDAS_HELLO_14_00.WAV`. The engine finds sounds by
    /// their name alone, wherever they lie in the archives, and then in `_work/Data/Sound/Speech`.
    pub fn voice(&self, name: &str) -> Result<Option<Cow<'_, [u8]>>, Error> {
        if let Some(node) = self.vfs.find(name).filter(|node| node.is_file()) {
            let data =
                node.try_data().map_err(|source| Error::Read { path: name.into(), source })?;
            if let Some(data) = data {
                return Ok(Some(Cow::Borrowed(data)));
            }
        }
        match self.speech.get(&name.to_ascii_uppercase()) {
            Some(file) => {
                let data = std::fs::read(file)
                    .map_err(|source| Error::Io { path: file.clone(), source })?;
                Ok((!data.is_empty()).then_some(Cow::Owned(data)))
            }
            None => Ok(None),
        }
    }

    pub fn has_voice(&self, name: &str) -> bool {
        self.vfs.find(name).is_some_and(|node| node.is_file())
            || self.speech.contains_key(&name.to_ascii_uppercase())
    }

    /// Whether the file comes from an archive rather than the folder.
    pub fn in_archive(&self, path: &str) -> bool {
        self.vfs.resolve(path).is_some_and(|node| node.is_file())
    }
}

fn speech_files(root: &Path) -> HashMap<String, PathBuf> {
    let mut dir = Some(root.to_owned());
    for part in ["_work", "Data", "Sound", "Speech"] {
        dir = dir.and_then(|d| child(&d, part));
    }
    let Some(entries) = dir.and_then(|d| std::fs::read_dir(d).ok()) else { return HashMap::new() };
    (entries.flatten())
        .filter(|entry| entry.path().is_file())
        .map(|entry| (entry.file_name().to_string_lossy().to_ascii_uppercase(), entry.path()))
        .collect()
}

/// What GothicStarter reads from a mod's `.ini`: `Title=` in `[INFO]`, and the archives,
/// separated by spaces, in `VDF=` in `[FILES]`. Files without archives are not mods.
struct ModIni {
    title: Option<String>,
    archives: Vec<String>,
}

impl ModIni {
    fn parse(text: &str) -> Option<Self> {
        let mut section = String::new();
        let (mut title, mut archives) = (None, Vec::new());
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_ascii_uppercase();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim());
            match section.as_str() {
                "INFO" if key.eq_ignore_ascii_case("Title") && !value.is_empty() => {
                    title = Some(value.to_owned());
                }
                "FILES" if key.eq_ignore_ascii_case("VDF") => {
                    archives.extend(value.split_whitespace().map(str::to_owned));
                }
                _ => {}
            }
        }
        (!archives.is_empty()).then_some(Self { title, archives })
    }
}

/// The entry of `dir` named `name`, ignoring case, as Windows does.
pub(crate) fn child(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path()).find(|path| {
        path.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
    })
}

fn read_dir(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let entries =
        std::fs::read_dir(dir).map_err(|source| Error::Io { path: dir.into(), source })?;
    Ok(entries.flatten().map(|entry| entry.path()).collect())
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension().is_some_and(|ext| {
        extensions.iter().any(|wanted| ext.to_string_lossy().eq_ignore_ascii_case(wanted))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn reads_mod_inis() {
        let ini = ModIni::parse(
            "[INFO]\r\nTitle= The Returning \r\nAuthors=x\r\n[FILES]\r\nVDF=a.mod  B.MOD\r\n",
        )
        .unwrap();
        assert_eq!(ini.title.as_deref(), Some("The Returning"));
        assert_eq!(ini.archives, ["a.mod", "B.MOD"]);
        assert!(ModIni::parse("[SETTINGS]\nVDF=a.mod\n[FILES]\nGame=x\n").is_none());
    }

    #[test]
    fn finds_voices_by_name() {
        use zenkit::vfs::DiskOptions;
        use zenkit::vfs::Node;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut vfs = Vfs::new();
        let speech = vfs.mkdir("_WORK/DATA/SOUND/SPEECH/ADDON").unwrap();
        speech
            .insert(Node::file("A.WAV", b"in an archive".to_vec(), std::time::UNIX_EPOCH))
            .unwrap();
        std::fs::create_dir_all(root.join("Data")).unwrap();
        let archive = std::fs::File::create(root.join("Data/Speech.vdf")).unwrap();
        vfs.write_disk(archive, &DiskOptions::new(zenkit::GameVersion::Gothic2)).unwrap();
        write(&root.join("_work/data/sound/speech/b.wav"), b"in the folder");

        let files = Game::open(root).unwrap().mount(None).unwrap();
        assert_eq!(files.voice("a.wav").unwrap().as_deref(), Some(&b"in an archive"[..]));
        assert_eq!(files.voice("B.WAV").unwrap().as_deref(), Some(&b"in the folder"[..]));
        assert!(files.has_voice("A.WAV") && files.has_voice("b.wav"));
        assert!(!files.has_voice("C.WAV"));
        assert_eq!(files.voice("C.WAV").unwrap(), None);
    }

    #[test]
    fn files_cross_threads() {
        // Adanos mounts a game on a background thread and hands the files to the window.
        fn send<T: Send>() {}
        fn sync<T: Sync>() {}
        send::<Files>();
        // The window shares them with the background threads that read texts and voices.
        sync::<Files>();
        send::<crate::Content>();
        send::<crate::save::Save>();
        send::<crate::voice::Sound>();
    }

    #[test]
    fn finds_archives_mods_and_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(&root.join("Data/Textures.VDF"), b"");
        write(&root.join("Data/modvdf/Big.mod"), b"");
        write(&root.join("Data/readme.txt"), b"");
        write(
            &root.join("System/BigMod.INI"),
            b"[INFO]\nTitle=Big\n[FILES]\nVDF=big.MOD gone.mod\n",
        );
        write(&root.join("System/Gothic.ini"), b"[GAME]\nx=1\n");
        write(&root.join("_Work/Data/Scripts/_compiled/GOTHIC.DAT"), b"dat");
        write(&root.join("_Work/Data/Scripts/_compiled/MENU.DAT"), b"");

        let game = Game::open(root).unwrap();
        assert_eq!(game.archives.len(), 1);
        assert_eq!(game.mods.len(), 1);
        let big = game.find_mod("bigmod").unwrap();
        assert_eq!(big.title, "Big");
        assert_eq!(big.archives.len(), 1);
        assert_eq!(big.missing, ["gone.mod"]);

        let files = Files { vfs: Vfs::new(), speech: speech_files(root), root: root.to_path_buf() };
        let dat = files.read("_WORK/DATA/SCRIPTS/_COMPILED/GOTHIC.DAT").unwrap();
        assert_eq!(dat.as_deref(), Some(&b"dat"[..]));
        assert!(files.read("_WORK/DATA/SCRIPTS/_COMPILED/MENU.DAT").unwrap().is_none());
        assert!(files.read("_WORK/NOPE.DAT").unwrap().is_none());
    }

    #[test]
    fn refuses_other_folders() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(Game::open(dir.path()), Err(Error::NotAGame(_))));
    }
}
