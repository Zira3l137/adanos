<p align="center">
  <img src="assets/adanos.png" alt="Adanos" width="128">
</p>

# Adanos

A content workbench for Gothic, built on [zenkit-rs](https://github.com/Zira3l137/zenkit-rs) and
[GPUI Kit](https://gpui-kit.com). Open a Gothic folder and Adanos runs the game's scripts the way
the engine does when a new game starts, then shows what they make: every item, NPC and dialogue,
with what each line says, what each NPC carries and wears, and every value their code set. Its
saves can be changed too: what the hero is and carries, the quest log, and the scripts'
variables.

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
- **Appearance.** Light and dark themes, or the system's, and on Windows 11 (22H2 or later) the
  Mica and Mica Alt window materials. The choice, and the games opened lately, are kept in
  `adanos/settings.toml` in your config folder (`%APPDATA%` on Windows, `~/.config` on Linux).

The scripts run once, with every function the engine provides doing nothing but those that give
NPCs their items and looks. So what Adanos shows is each instance as its own code sets it, before
the game changes it: what an NPC carries at the start, not after it traded.

Items given in a save are added the way the game keeps plain items it saves, as a line saying how
many of which instance; the game makes them into items the first time the inventory is opened.
Equipped items cannot be taken away, since the hero's body holds them.

## Keys

| Keys                  | Does                                  |
|-----------------------|---------------------------------------|
| Ctrl+O                | Open a game folder                    |
| Ctrl+1, Ctrl+2        | Content, or saves                     |
| Ctrl+S                | Write the open save                   |
| F5                    | Reload the game                       |
| Ctrl+F                | Search the list                       |
| Up, Down, Page Up/Down, Home, End | Move through the list     |
| Ctrl+Page Up/Down     | The class before or after             |
| Alt+Left, Alt+Right   | Back and forward                      |

## What is next

Adanos is to become four tools on the same content: the browser and the save editor it has, a
**translation** tool that takes every text out and puts it back, and a **mod conflict checker**
that shows what each mod changes and where two mods change the same thing.

## License

MIT
