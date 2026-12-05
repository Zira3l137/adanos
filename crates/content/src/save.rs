//! Save games: finding a game's, and changing what the hero is and has, what the scripts' variables
//! hold, which dialogues were told and how the quests stand.

use std::path::Path;
use std::path::PathBuf;

pub use zenkit::GameVersion;
pub use zenkit::save::InfoState;
pub use zenkit::save::LogTopic;
pub use zenkit::save::SaveData;
pub use zenkit::save::SaveGame;
pub use zenkit::save::SaveInfo;
pub use zenkit::save::SymbolState;
pub use zenkit::save::TopicSection;
pub use zenkit::save::TopicStatus;
pub use zenkit::world::World;
pub use zenkit::world::vob::Npc;
pub use zenkit::world::vob::Talent;
use zenkit::world::vob::VobId;
use zenkit::world::vob::VobKind;

use crate::Error;
use crate::Game;
use crate::game::child;

/// Set on an item the hero has equipped.
const ITEM_ACTIVE: i32 = 1 << 30;

/// A save slot's folder, with what the load menu shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub path: PathBuf,
    pub info: SaveInfo,
}

impl Slot {
    /// The folder's name, like `savegame3`.
    pub fn folder(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// Gothic 2 keeps its quick save in slot 0.
    pub fn number(&self) -> Option<u32> {
        let folder = self.folder().to_ascii_lowercase();
        folder.strip_prefix("savegame")?.parse().ok()
    }
}

impl Game {
    /// The folder the game keeps its saves in: `Saves`, or `saves_<id>` for a mod started with
    /// GothicStarter, as in `saves_thechroniclesofmyrtana`. `None` before the first save.
    pub fn saves_folder(&self, with_mod: Option<&str>) -> Option<PathBuf> {
        match with_mod {
            Some(id) => child(&self.root, &format!("saves_{id}")),
            None => child(&self.root, "Saves"),
        }
    }
}

/// The save slots in a folder, in slot order. Folders whose `SAVEINFO.SAV` cannot be read are
/// left out, and so are the ones Adanos keeps beside them, like `savegame3.bak`.
pub fn slots(folder: &Path) -> Result<Vec<Slot>, Error> {
    let entries = std::fs::read_dir(folder)
        .map_err(|source| Error::Io { path: folder.to_owned(), source })?;
    let mut slots = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !path.is_dir() || name.contains('.') || name == "current" {
            continue;
        }
        let Some(file) = child(&path, "SAVEINFO.SAV") else { continue };
        let Ok(bytes) = std::fs::read(&file) else { continue };
        if let Ok(info) = SaveInfo::from_bytes(&bytes) {
            slots.push(Slot { path, info });
        }
    }
    slots.sort_by_key(|slot| (slot.number().unwrap_or(u32::MAX), slot.folder()));
    Ok(slots)
}

/// Where an item the hero carries is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// An item object in the world, like an equipped weapon or anything with a state of its own.
    Object(VobId),
    /// A line in one of the hero's packed lists: the game keeps plain items as `INSTANCE:AMOUNT`
    /// and only makes objects of them when the inventory is opened.
    Packed { list: usize, index: usize },
}

/// Items of one instance in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack {
    pub instance: String,
    pub amount: i32,
    pub place: Place,
    pub equipped: bool,
}

/// A save game being changed. Only the world the player was in is read: it is the one the hero
/// is in.
#[derive(Debug, Clone)]
pub struct Save {
    pub save: SaveGame,
    pub world: World,
    hero: Option<VobId>,
    world_changed: bool,
}

impl Save {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref();
        let failed = |source| Error::Save { path: path.to_owned(), source };
        let save = SaveGame::open(path).map_err(failed)?;
        let world = save.current_world().map_err(failed)?;
        let hero = (world.vobs.iter())
            .find(|(_, vob)| matches!(&vob.kind, VobKind::Npc(npc) if npc.player))
            .map(|(id, _)| id);
        Ok(Self { save, world, hero, world_changed: false })
    }

    pub fn path(&self) -> &Path {
        self.save.path()
    }

    pub fn game(&self) -> GameVersion {
        self.save.game()
    }

    pub fn hero(&self) -> Option<&Npc> {
        match &self.world.vobs[self.hero?].kind {
            VobKind::Npc(npc) => Some(npc),
            _ => None,
        }
    }

    pub fn hero_mut(&mut self) -> Option<&mut Npc> {
        let id = self.hero?;
        self.world_changed = true;
        match &mut self.world.vobs[id].kind {
            VobKind::Npc(npc) => Some(npc),
            _ => None,
        }
    }

    /// Sets the time of day, in the load menu's info and in the game's own state alike.
    pub fn set_time(&mut self, day: i32, hour: i32, minute: i32) {
        let (info, data) = (&mut self.save.info, &mut self.save.data);
        (info.day, info.hour, info.minute) = (day, hour, minute);
        (data.day, data.hour, data.minute) = (day, hour, minute);
    }

    /// What the hero carries: the item objects first, in the inventory's order, then the packed
    /// lines.
    pub fn inventory(&self) -> Vec<Stack> {
        let Some(hero) = self.hero() else { return Vec::new() };
        let mut stacks = Vec::new();
        for item in &hero.items {
            let Some(VobKind::Item(object)) = self.world.vobs.get(item.item).map(|v| &v.kind)
            else {
                continue;
            };
            let state = object.state.unwrap_or_default();
            let in_slot = hero.slots.iter().any(|slot| slot.item == Some(item.item));
            stacks.push(Stack {
                instance: object.instance.clone(),
                amount: state.amount,
                place: Place::Object(item.item),
                equipped: in_slot || state.flags & ITEM_ACTIVE != 0,
            });
        }
        for (list, packed) in hero.packed.iter().enumerate() {
            for (index, (instance, amount)) in unpack(packed).into_iter().enumerate() {
                let place = Place::Packed { list, index };
                stacks.push(Stack { instance, amount, place, equipped: false });
            }
        }
        stacks
    }

    /// Changes how many items a stack holds. A packed line set to none goes away; an object keeps
    /// at least one, since only [`remove`](Self::remove) takes it out of the world.
    pub fn set_amount(&mut self, place: Place, amount: i32) {
        match place {
            Place::Object(id) => {
                if let Some(VobKind::Item(item)) = self.world.vobs.get_mut(id).map(|v| &mut v.kind)
                    && let Some(state) = item.state.as_mut()
                {
                    state.amount = amount.max(1);
                    self.world_changed = true;
                }
            }
            Place::Packed { list, index } => self.edit_packed(list, |lines| {
                if amount <= 0 {
                    if index < lines.len() {
                        lines.remove(index);
                    }
                } else if let Some((_, n)) = lines.get_mut(index) {
                    *n = amount;
                }
            }),
        }
    }

    /// Gives the hero items, adding to a packed line of the same instance if there is one.
    /// `list` matters only in Gothic 1, which packs each inventory category apart: see
    /// [`packed_list`].
    pub fn add(&mut self, instance: &str, amount: i32, list: usize) {
        if amount <= 0 {
            return;
        }
        let instance = instance.to_ascii_uppercase();
        let lists = self.hero().map_or(0, |hero| hero.packed.len());
        if lists == 0 {
            return;
        }
        let existing = (0..lists).find_map(|l| {
            let packed = &self.hero()?.packed[l];
            let index = unpack(packed).iter().position(|(i, _)| *i == instance)?;
            Some((l, index))
        });
        match existing {
            Some((list, index)) => self.edit_packed(list, |lines| lines[index].1 += amount),
            None => self.edit_packed(list.min(lists - 1), |lines| lines.push((instance, amount))),
        }
    }

    /// Takes a stack away. Equipped items stay: the hero's slots hold them.
    pub fn remove(&mut self, place: Place) -> bool {
        match place {
            Place::Object(id) => {
                let equipped = self.inventory().iter().any(|s| s.place == place && s.equipped);
                let Some(hero) = self.hero_mut().filter(|_| !equipped) else { return false };
                let before = hero.items.len();
                hero.items.retain(|item| item.item != id);
                hero.items.len() != before
            }
            Place::Packed { .. } => {
                self.set_amount(place, 0);
                true
            }
        }
    }

    fn edit_packed(&mut self, list: usize, edit: impl FnOnce(&mut Vec<(String, i32)>)) {
        let Some(packed) = self.hero_mut().and_then(|hero| hero.packed.get_mut(list)) else {
            return;
        };
        let mut lines = unpack(packed);
        edit(&mut lines);
        *packed = pack(&lines);
    }

    /// Writes the save back into its folder, keeping the folder as it was beside it with `.bak`
    /// added to its name, and gives the backup's path. The new save is written whole into a
    /// folder of its own first, so a failure leaves the old one as it was.
    pub fn write(&self) -> Result<PathBuf, Error> {
        let path = self.path().to_owned();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let parent = path.parent().unwrap_or(Path::new("."));
        let staging = parent.join(format!("{name}.adanos-new"));
        let backup = parent.join(format!("{name}.bak"));
        let io = |path: &Path| {
            let path = path.to_owned();
            move |source| Error::Write { path, source }
        };

        remove_dir(&staging).map_err(io(&staging))?;
        let world_name = self.save.info.world.as_str();
        let worlds: Vec<(&str, &World)> =
            if self.world_changed { vec![(world_name, &self.world)] } else { Vec::new() };
        if let Err(source) = self.save.write(&staging, &worlds) {
            let _ = remove_dir(&staging);
            return Err(Error::WriteSave { path, source });
        }

        remove_dir(&backup).map_err(io(&backup))?;
        std::fs::rename(&path, &backup).map_err(io(&path))?;
        if let Err(source) = std::fs::rename(&staging, &path) {
            let _ = std::fs::rename(&backup, &path);
            return Err(Error::Write { path, source });
        }
        Ok(backup)
    }
}

/// The packed list Gothic 1 keeps an item in, by the item's main flag: one per inventory
/// category, from weapons (1) to everything else (8). Gothic 2 has a single list.
pub fn packed_list(game: GameVersion, mainflag: i32) -> usize {
    if game == GameVersion::Gothic2 {
        return 0;
    }
    const WEAPONS: i32 = 2 | 4 | 8;
    match mainflag {
        f if f & WEAPONS != 0 => 1,
        16 => 2,
        512 => 3,
        i32::MIN => 4,
        32 => 5,
        128 => 6,
        64 => 7,
        _ => 8,
    }
}

/// A packed list, like `ITMI_GOLD:173,ITKE_XARDAS:1`, as instances and amounts.
fn unpack(packed: &str) -> Vec<(String, i32)> {
    (packed.split(',').map(str::trim).filter(|line| !line.is_empty()))
        .map(|line| match line.rsplit_once(':') {
            Some((instance, amount)) => (instance.to_owned(), amount.trim().parse().unwrap_or(1)),
            None => (line.to_owned(), 1),
        })
        .collect()
}

fn pack(lines: &[(String, i32)]) -> String {
    let lines: Vec<String> = lines.iter().map(|(i, n)| format!("{i}:{n}")).collect();
    lines.join(",")
}

fn remove_dir(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use zenkit::world::WorldState;
    use zenkit::world::vob::InventoryItem;
    use zenkit::world::vob::Item;
    use zenkit::world::vob::ItemState;
    use zenkit::world::vob::Slot as BodySlot;
    use zenkit::world::vob::Vob;
    use zenkit::world::vob::Vobs;

    use super::*;

    const SWORD_FLAGS: i32 = ITEM_ACTIVE | 2;

    /// A save of `game` whose hero has a sword in hand, a torch as an object and gold packed.
    fn write_sample(folder: &Path, game: GameVersion) {
        let gothic2 = game == GameVersion::Gothic2;
        let info = SaveInfo {
            game,
            title: "Sample".into(),
            world: "WORLD".into(),
            day: 2,
            hour: 8,
            minute: 30,
            save_date: "1.1.2026 - 10:00".into(),
            version_major: 1,
            version_minor: 0,
            play_time_seconds: 60,
            version_point: 0,
            version_int: 0,
            version_app_name: if gothic2 { "Gothic II".into() } else { String::new() },
        };
        let guilds = zenkit::save::guild_count(game);
        let data = SaveData {
            day: 2,
            hour: 8,
            minute: 30,
            infos: vec![InfoState { name: "DIA_HELLO".into(), told: false }],
            missions: Vec::new(),
            log: Vec::new(),
            cutscene_pool: Vec::new(),
            symbols: vec![SymbolState { name: "KAPITEL".into(), values: vec![1] }],
            guild_attitudes: vec![vec![0; guilds]; guilds],
        };

        let mut vobs = Vobs::default();
        let item = |instance: &str, amount: i32, flags: i32| Vob {
            name: instance.into(),
            kind: VobKind::Item(Item {
                instance: instance.into(),
                state: Some(ItemState { amount, flags }),
            }),
            ..Vob::default()
        };
        let sword = vobs.push(item("ITMW_SWORD", 1, SWORD_FLAGS));
        let torch = vobs.push(item("ITLSTORCH", 3, 0));
        let mut packed = vec![String::new(); if gothic2 { 1 } else { 9 }];
        packed[if gothic2 { 0 } else { 8 }] = "ITMI_GOLD:10,ITFO_APPLE:2".into();
        let hero = Npc {
            instance: "PC_HERO".into(),
            player: true,
            level: 1,
            attributes: [40, 40, 10, 10, 10, 10, 0, 0],
            packed,
            ai_vars: vec![0; if gothic2 { 100 } else { 50 }],
            spells: vec![0; 4],
            items: [sword, torch].map(|item| InventoryItem { item, short_key: None }).to_vec(),
            slots: vec![BodySlot {
                name: "ZS_SWORD".into(),
                item: Some(sword),
                in_inventory: true,
            }],
            ..Npc::default()
        };
        let hero = vobs.push(Vob {
            name: "PC_HERO".into(),
            kind: VobKind::Npc(Box::new(hero)),
            ..Vob::default()
        });
        let world = World {
            game,
            mesh: Default::default(),
            bsp: Default::default(),
            vobs,
            roots: vec![hero],
            way_net: Default::default(),
            state: Some(WorldState::default()),
        };
        SaveGame::new(info, data).write(folder, &[("WORLD", &world)]).unwrap();
    }

    fn amounts(save: &Save) -> Vec<(String, i32)> {
        let mut amounts: Vec<_> =
            save.inventory().into_iter().map(|s| (s.instance, s.amount)).collect();
        amounts.sort();
        amounts
    }

    #[test]
    fn packs_and_unpacks() {
        let lines = unpack("ITMI_GOLD:173, ITKE_XARDAS:1,,ITFO_APPLE");
        assert_eq!(
            lines,
            [("ITMI_GOLD".into(), 173), ("ITKE_XARDAS".into(), 1), ("ITFO_APPLE".into(), 1)]
        );
        assert_eq!(pack(&lines), "ITMI_GOLD:173,ITKE_XARDAS:1,ITFO_APPLE:1");
        assert!(unpack("").is_empty());
    }

    #[test]
    fn sorts_items_into_gothic_1_lists() {
        let g1 = GameVersion::Gothic1;
        assert_eq!(packed_list(g1, 2), 1);
        assert_eq!(packed_list(g1, 16), 2);
        assert_eq!(packed_list(g1, i32::MIN), 4);
        assert_eq!(packed_list(g1, 64), 7);
        assert_eq!(packed_list(g1, 1), 8);
        assert_eq!(packed_list(GameVersion::Gothic2, 16), 0);
    }

    #[test]
    fn finds_slots_in_order() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["savegame10", "savegame2", "savegame0", "current", "savegame2.bak"] {
            write_sample(&dir.path().join(name), GameVersion::Gothic2);
        }
        std::fs::create_dir(dir.path().join("savegame5")).unwrap();
        let folders: Vec<String> = slots(dir.path()).unwrap().iter().map(Slot::folder).collect();
        assert_eq!(folders, ["savegame0", "savegame2", "savegame10"]);
    }

    #[test]
    fn finds_the_saves_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Data")).unwrap();
        std::fs::create_dir_all(dir.path().join("SAVES")).unwrap();
        std::fs::create_dir_all(dir.path().join("Saves_BigMod")).unwrap();
        let game = Game::open(dir.path()).unwrap();
        // Windows finds a folder by any case, so only the folder found is compared.
        let found = |with_mod| {
            let folder = game.saves_folder(with_mod)?;
            Some(folder.file_name()?.to_string_lossy().to_ascii_lowercase())
        };
        assert_eq!(found(None).as_deref(), Some("saves"));
        assert_eq!(found(Some("bigmod")).as_deref(), Some("saves_bigmod"));
        assert_eq!(found(Some("other")), None);
    }

    #[test]
    fn edits_the_inventory() {
        for game in [GameVersion::Gothic1, GameVersion::Gothic2] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("savegame1");
            write_sample(&folder, game);
            let mut save = Save::open(&folder).unwrap();
            assert_eq!(save.hero().unwrap().instance, "PC_HERO");

            let stacks = save.inventory();
            let gold = stacks.iter().find(|s| s.instance == "ITMI_GOLD").unwrap().place;
            let apple = stacks.iter().find(|s| s.instance == "ITFO_APPLE").unwrap().place;
            let torch = stacks.iter().find(|s| s.instance == "ITLSTORCH").unwrap().place;
            let sword = stacks.iter().find(|s| s.instance == "ITMW_SWORD").unwrap();
            assert!(sword.equipped);
            assert!(!save.remove(sword.place));

            save.set_amount(gold, 500);
            save.set_amount(torch, 0);
            save.add("itmi_gold", 5, 8);
            save.add("ITAR_ARMOR", 1, packed_list(game, 16));
            assert!(save.remove(apple));
            assert_eq!(
                amounts(&save),
                [
                    ("ITAR_ARMOR".into(), 1),
                    ("ITLSTORCH".into(), 1),
                    ("ITMI_GOLD".into(), 505),
                    ("ITMW_SWORD".into(), 1),
                ]
            );
            assert!(save.remove(torch));
            assert_eq!(save.inventory().len(), 3);
        }
    }

    #[test]
    fn writes_back_with_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("savegame1");
        write_sample(&folder, GameVersion::Gothic2);

        let mut save = Save::open(&folder).unwrap();
        save.save.info.title = "Rich".into();
        save.save.data.symbols[0].values[0] = 3;
        save.save.data.infos[0].told = true;
        save.set_time(5, 22, 15);
        save.hero_mut().unwrap().attributes[4] = 100;
        save.add("ITMI_GOLD", 90, 0);
        let backup = save.write().unwrap();
        assert_eq!(backup, dir.path().join("savegame1.bak"));
        assert!(!dir.path().join("savegame1.adanos-new").exists());

        let again = Save::open(&folder).unwrap();
        assert_eq!(again.save.info.title, "Rich");
        assert_eq!(
            (again.save.info.day, again.save.data.hour, again.save.data.minute),
            (5, 22, 15)
        );
        assert_eq!(again.save.data.symbols[0].values, [3]);
        assert!(again.save.data.infos[0].told);
        assert_eq!(again.hero().unwrap().attributes[4], 100);
        assert!(amounts(&again).contains(&("ITMI_GOLD".into(), 100)));

        let old = Save::open(&backup).unwrap();
        assert_eq!(old.save.info.title, "Sample");
        assert_eq!(old.hero().unwrap().attributes[4], 10);

        // A second write replaces the backup with the save as it was before it.
        again.write().unwrap();
        assert_eq!(Save::open(&backup).unwrap().save.info.title, "Rich");
    }

    #[test]
    fn keeps_the_world_file_when_the_world_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("savegame1");
        write_sample(&folder, GameVersion::Gothic1);
        let world = std::fs::read(folder.join("WORLD.SAV")).unwrap();

        let mut save = Save::open(&folder).unwrap();
        save.save.info.title = "Renamed".into();
        save.write().unwrap();
        assert_eq!(std::fs::read(folder.join("WORLD.SAV")).unwrap(), world);
    }
}
