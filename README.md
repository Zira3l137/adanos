<p align="center">
  <img src="docs/banner.png" alt="Adanos, a content workbench for Gothic" width="100%">
</p>

# Adanos

A content workbench for Gothic, built on [zenkit-rs](https://github.com/Zira3l137/zenkit-rs) and
[GPUI Kit](https://gpui-kit.com). Open a Gothic folder and Adanos runs the game's scripts the way
the engine does when a new game starts, then shows what they make: every item, NPC and dialogue,
with what each line says, what each NPC carries and wears, and every value their code set. Its
saves can be changed too: what the hero is and carries, the quest log, and the scripts'
variables. Its texts can be translated, and put back into an archive the game loads. And its
archives can be checked against each other: which one the game takes each file from, and what
one's scripts change in another's.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dialogue-dark.png">
  <img src="docs/screenshots/dialogue-light.png" alt="Xardas's first dialogue in Gothic II: every line with its speaker and voice file, and the choices it adds" width="100%">
</picture>

Adanos was made by Zira3l137 with the assistance of Claude (Claude Opus 5.5), Anthropic's AI model.

It is named after the god of balance, whose Water Mages spend the addon deciphering the
Builders' writing.

Windows and Linux builds of every release are on the
[releases page](https://github.com/Zira3l137/adanos/releases). They are compressed with
[UPX](https://upx.github.io/), which some antivirus programs distrust; if yours does, build it
yourself:

```sh
cargo run --release -- "C:\Games\Gothic II"
cargo run --release -- "C:\Games\Gothic II" --mod MyMod
```

It needs a recent stable Rust, and on Linux the packages GPUI builds against
(`libxkbcommon-dev`, `libwayland-dev`, `libxcb1-dev`, `libvulkan-dev`, `libfontconfig-dev`,
and `libasound2-dev` for sound).
It builds on [GPUI Fast](https://github.com/longbridge/gpui-fast), a fork of GPUI with faster
rendering and layout; `--no-default-features` builds it on Zed's GPUI instead.

## What it does

- **Opens a game folder** the way the engine reads it: the archives in `Data` mounted with the
  newest file winning, and the compiled scripts and cutscene library taken from them or from
  `_work`. Gothic, Gothic II and mods built on either; Ikarus and LeGo scripts too, as far as
  they run without the engine.
- **Mods.** The settings button picks one of the mods GothicStarter lists in `System`; its
  archives go on top of the game's. `.mod` files in `Data` are always on, as in the game.
- **Items, NPCs and dialogues** each get a view of their own, and every other class of the
  scripts a list in the sidebar, mods' own classes included. Search filters by the name in the
  scripts or the one the game shows.
- **Items** show their value, model and the tooltip the inventory shows, and which NPCs carry them.
- **NPCs** show their level, guild, attributes and daily routine; their body, head and armour;
  their inventory as their code fills it; and every dialogue they have.
- **Dialogues** show their NPC and conditions, every line spoken with its speaker, text and voice
  file, and the choices they add, with what each one leads to. A line whose voice file the game
  has gets a play button; the file is looked up by name in the archives and then in
  `_work/Data/Sound/Speech`, as the engine does, and may be PCM, ADPCM or MP3 in a WAV.
- **Every member** of every instance, as the code left it. Instances that point to others link to
  them; back and forward go through what you opened.
- **Texts in any code page.** The scripts store bytes; Adanos finds whether a game was localised
  in Windows-1252 (German, English…), 1250 (Polish, Czech) or 1251 (Russian) and reads them so.
  The settings button picks another one if the guess is wrong.
- **Saves.** The Saves view lists the game's save slots, from `Saves`, or from
  `saves_<mod>` for a mod. In the one picked, change the hero's level, experience, learning
  points, guild, attributes, protection, talents and hit chances; give and take items; set each
  quest's status; mark dialogues told or not; change any of the scripts' variables; and change
  the save's title and time of day. Talents, guilds and attributes are named by the scripts'
  own constants, so a mod's get their names too.
- **Writing a save** puts the new one in its folder and keeps the old one beside it, as
  `savegame3.bak` for `savegame3`, until the next write. The game's load menu does not list it;
  to go back, delete the slot's folder and take `.bak` off the backup's name.
- **Translation.** The Translation view lists every text the player reads: the spoken lines, and
  the strings of the scripts and menus that reach the screen, like items' names and
  descriptions, dialogue choices, quest log entries and what `Print` shows. A script string
  counts when it is seen to flow into one of those, through the scripts' own functions too;
  strings that reach only names, like models and animations, are left out, and those that reach
  neither are kept, marked *not sure*, if they read like words.
- **Translating** happens right there: pick a text, type its translation, and Enter goes on to
  the next one, Ctrl+Enter to the next not translated. A spoken line plays from beside it. A
  translation can be marked for review, and the list filtered to those, to those translated or
  not, and searched.
- **The translation is a gettext `.po` file**, saved as you type: one Adanos keeps for each game
  in its data folder, or one of your choice (**Save as…**). It opens in Poedit, Weblate or any
  other editor, each text with what it is in a note and where it is as its context, so work can
  go back and forth (**Open…**). The translator's comments and review marks are kept, and so are
  translations of texts a mod's update took away, as obsolete entries.
- **Installing a translation** writes the translated scripts and spoken lines, in the code page
  its fonts are made for, into an archive over the game's own: `Data/<name>.vdf` for the game,
  which every mod loads too, or `Data/ModVDF/<name>.mod` for a mod, named in its `.ini` (kept
  as `.ini.bak`), which only that mod loads.
- **Conflicts.** The Conflicts view lists the archives the game loads, with the chosen mod's,
  newest first, as the engine weighs them: of two archives with a file, it takes the newer
  one's copy. Each says how many files only it has, how many it takes over others and how many
  it loses to them; picking one shows only its files. Every file more than one archive has is
  listed with the archive taken and the ones it overrides, rated by what it is, scripts and
  worlds first. Files every archive has the same copy of are hidden, and archives as old as
  each other are pointed out, since then the order the engine finds them in decides.
- **What scripts change.** Compiled scripts are taken whole, so a script patch in `Data` can
  replace a mod's quests without a word. Where two archives bring them, Adanos compares the
  ones taken with the ones replaced by name: what they change, add, and lose. The code is
  compared by what it does, so the same scripts compiled again show no changes. Names link to
  the content browser.
- **Appearance.** Light and dark themes, or the system's, and on Windows 11 (22H2 or later) the
  Mica and Mica Alt window materials. The choice, and the games opened lately, are kept in
  `adanos/settings.toml` in your config folder (`%APPDATA%` on Windows, `~/.config` on Linux).

<table>
  <tr>
    <td width="50%"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/items-dark.png">
        <img src="docs/screenshots/items-light.png" alt="Franco's amulet in the item list, with the tooltip the inventory shows and the NPCs who carry it" width="100%">
      </picture></td>
    <td width="50%"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/npc-dark.png">
        <img src="docs/screenshots/npc-light.png" alt="Xardas with his attributes, looks, armour and dialogues" width="100%">
      </picture></td>
  </tr>
  <tr>
    <td width="50%"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/saves-dark.png">
        <img src="docs/screenshots/saves-light.png" alt="A save's hero inventory, with items to give from the scripts" width="100%">
      </picture></td>
    <td width="50%"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/translation-dark.png">
        <img src="docs/screenshots/translation-light.png" alt="Russian texts being translated into English, two of them marked for review" width="100%">
      </picture></td>
  </tr>
  <tr>
    <td width="50%"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/conflicts-dark.png">
        <img src="docs/screenshots/conflicts-light.png" alt="Six archives newest first, and every file more than one of them has, with the one the game takes" width="100%">
      </picture></td>
    <td width="50%"><picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/scripts-dark.png">
        <img src="docs/screenshots/scripts-light.png" alt="The scripts an English translation's archive changes in the game's own" width="100%">
      </picture></td>
  </tr>
</table>

The pictures show the Russian Gothic II with a small English translation made in Adanos, and a
few archives made up to overlap.

The scripts run once, with every function the engine provides doing nothing but those that give
NPCs their items and looks. So what Adanos shows is each instance as its own code sets it, before
the game changes it: what an NPC carries at the start, not after it traded.

Items given in a save are added the way the game keeps plain items it saves, as a line saying how
many of which instance; the game makes them into items the first time the inventory is opened.
Equipped items cannot be taken away, since the hero's body holds them.

## Keys

| Keys                              | Does                                   |
|-----------------------------------|----------------------------------------|
| Ctrl+O                            | Open a game folder                     |
| Ctrl+1 … Ctrl+4                   | Content, saves, translation, conflicts |
| Ctrl+S                            | Write the open save                    |
| F5                                | Reload the game                        |
| Ctrl+F                            | Search the list                        |
| Up, Down, Page Up/Down, Home, End | Move through the list                  |
| Ctrl+Page Up/Down                 | The class before or after              |
| Alt+Left, Alt+Right               | Back and forward                       |

## License

MIT
