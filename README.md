# Unknown Menu (beta)

An in-game mod menu for **single-player** play on [foxhound](https://github.com/readmet3xt-lab/foxhound), the
VIctory-based Xbox Series compatibility layer. Press **F8** in the game.

**This is a beta.** What works is below; Cheats are switched off in this version because they did not work well
enough yet.

![Unknown Menu's main page](docs/main.png)

> **This repository contains no game files, code, assets or data.** You need your own legally obtained copy of the
> title and foxhound. Unknown Menu is not affiliated with or endorsed by the title's developer or publisher,
> Microsoft/Xbox, or foxhound's authors.

## Install it (Windows, about a minute)

You need **foxhound 0.8.2**, started at least once, and your own copy of the game.

**1. Download** `UnknownMenuSetup.exe` from the [latest release](https://github.com/fsiuhgshiqoih32/unknown-menu/releases).
Windows may warn that the publisher is unknown (the program is not signed): click **More info**, then
**Run anyway**. The release notes list each file's SHA-256.

**2. Close the game and Foxhound**, start the setup and press **Next**.

![Setup, page 1: what it does and what you need](docs/setup/1-welcome.png)

**3. Pick your Foxhound folder.** The setup looks beside itself, at the desktop shortcut Foxhound made and in your
Downloads folder. If it did not find it, press **Browse** and pick the folder that has `Foxhound.exe` and
`victory.exe` in it.

![Setup, page 2: the Foxhound folder, found](docs/setup/2-folder.png)

**4. Leave both switches on** and press **Install**. "Turn the menu on" adds `MOD_MENU=1` to the launcher's
Further switches; the data folder is where your vehicle list and pictures go (see below).

![Setup, page 3: the two switches](docs/setup/3-options.png)

**5. Done.** Start Foxhound, play, and press **F8**. The first start goes through the loading screen's shader step
once more; your saves and settings stay as they are.

![Setup, page 4: every step done](docs/setup/4-done.png)

**To take it out**, run the setup again and pick the same folder: **Remove** puts your own `victory.exe` back and
takes `MOD_MENU=1` out of the launcher. Your saves, settings and `mod-menu-data` are kept.

What the setup does, exactly: it puts a `victory.exe` with the menu built in beside `Foxhound.exe` (foxhound
v0.8.2 with [the patch](patches/unknown-menu-foxhound-v0.8.2.patch), built as foxhound builds its own release),
keeps yours as `victory.exe.before-unknown-menu`, edits the `extra` line of `%LOCALAPPDATA%\foxhound\launcher.ini`,
and makes `mod-menu-data` beside them. It needs no administrator rights and does not go online. Its source is
[installer/UnknownMenuSetup.cs](installer/UnknownMenuSetup.cs).

## What it does

| Page | What it does |
|---|---|
| Godmode | holds your health at 5,000 while it is on; turning it off gives you full health back |
| Heal | fills your health (once Godmode has found it) |
| Spawn vehicle | any vehicle in your list file (see below), in sections, as cards with pictures and a search, at a spot you choose (a green box on the ground shows where while you pick). **Get in** seats you in the new vehicle |
| Wallhack | skeletons through walls: green on you, red on every person within 150 m (animals left out), with distances for those within 40 m |
| Movement | teleport to the destination marked on your map, teleport 15 m ahead, super jump (about 4.5 m higher), super run (about twice as far) |
| Cheats | **off in this beta** (greyed out, marked "Soon") |
| Give weapon, money, stamina | not working yet (marked "Soon") |

<p>
  <img src="docs/godmode.png" alt="Godmode on: holding the player's health" width="380">
  <img src="docs/sections.png" alt="Spawn vehicle: the spawn spot, Get in, and the vehicle sections" width="380">
</p>
<p>
  <img src="docs/search.png" alt="Spawn vehicle's search: cards for cars, a motorcycle, a helicopter and a truck" width="300">
  <img src="docs/movement.png" alt="Movement: super jump, super run and two teleports" width="380">
  <img src="docs/cheats-off.png" alt="The Cheats line greyed out, with the note that cheats are off in this beta" width="380">
</p>

It is for offline single player only: it has no online features and does nothing about anti-cheat. The game turns
saving off once cheats are used; Spawn vehicle marks that as already done for the session, so saving stays on.

The menu is a window of its own over the game's window, not part of the game's picture, so frame generation does
not make it blink. It never takes the focus, lets the mouse through, and hides when the game is not in front.

| Key | Does |
|---|---|
| F8 | open / close |
| Up / Down | move (held: repeats) |
| Right | open a page; in a list, pick |
| Enter | pick, flip a switch |
| Left or Backspace | back; on the main page, close |
| Letters, digits | search, on the vehicle pages |

While the menu is open the game does not see the arrows, Enter or Backspace, and it never sees F8 while the menu is
switched on.

## Spawn vehicle needs a list from your own copy

Spawning passes the game's own 64-bit id of a vehicle model, and those ids come from your copy of the game, so
none are shipped here. Without a list the vehicle page stays empty; everything else works without one.

Put the list at `mod-menu-data\mod-menu-list.txt` beside `victory.exe` (the setup makes that folder), or name it
with the switch `MOD_MENU_LIST=C:\path\to\list.txt`:

```text
# section <heading>: the vehicles after it are listed under that heading
section Super
# vehicle <model name> 0x<64-bit model id> [name to show]
vehicle examplecar 0x0123456789abcdef Example Car
# weapon <weapon name>: for Give weapon (not working yet)
weapon weapon_example
```

Model names are hashed with `joaat`, as the game does. The game pairs each model's name hash with its 64-bit id in
its model tables in `packs.rpf` (`PSIN` resources; entries of u64 0, u32 name hash, u32 0, u64 id, u32 kind).

### Pictures on the cards

The cards show a picture of each vehicle from `mod-menu-data\pictures\<model>.bmp`; without one they show an icon
for its kind (as in the pictures above). `python mod-menu-data\make_pictures.py "<folder of your screenshots>"`
(needs Pillow) makes them from your own screenshots: name each one like `001 '90 Maker Name.png` (a number, an
optional year, the name shown in the game) and it is matched to your list by that name, else by the model name.

## Switches

The launcher's Further switches take one `NAME=value` a line and put `VICTORY_` in front; in a script, set the full
name.

| Switch | What |
|---|---|
| `VICTORY_MOD_MENU=1` | turns the menu on (off by default; while it is off the menu does nothing) |
| `VICTORY_MOD_MENU_LIST=<file>` | your list file (above) |
| `VICTORY_HEALTH_SCAN=1` | adds a Find health page: a memory search to narrow down your health by hand ("I lost health", "Health didn't change", ...), in case Godmode cannot find it on its own |
| `VICTORY_MOD_MENU_REMOTE=<file>` | a test channel: every quarter second the menu does the lines written to that file (`key down`, `spawn <model>`, `godmode on`, `teleport`, ...) and empties it. For automated tests; leave it off |

## Build it yourself instead

The patch applies to foxhound v0.8.2 and to its main branch as of 2026-12-01 (`297f58a`). You need what foxhound's
own build needs (Git, Rust and the Visual Studio Build Tools; see "Build it yourself" in its README).

```powershell
git clone https://github.com/readmet3xt-lab/foxhound
git clone https://github.com/fsiuhgshiqoih32/unknown-menu
cd foxhound
git checkout v0.8.2
git apply ..\unknown-menu\patches\unknown-menu-foxhound-v0.8.2.patch
cargo build --release --locked -p victory
```

Then copy `target\release\victory.exe` over the one beside your `Foxhound.exe` (keep the old one) and add
`MOD_MENU=1` under Further switches. `installer\build.ps1 -Victory <that exe>` builds the setup around it.

## Which game build

Every feature checks the game's code at each place it uses before it touches anything, and turns itself off (the
menu says so) where the code differs. It was written for the title's build 1.0.2.1, the one the VIctory loaders
support. On another build it stays safe, but most features will be off.

## How it works, in short

- **Godmode and Heal** find the player's health block in memory by the two code pointers it starts with, take the
  one whose health drops at your first hit, and hold it.
- **Spawn vehicle** calls the game's own vehicle-cheat routine with the model's id, posted to the game thread the
  cheats run on. The spot is set by changing the distance and side the routine places a vehicle at.
- **Wallhack** reads each character's bone names and parents from its skeleton data and the live rotations from
  its animation frame, and draws them with the game's camera.
- **Movement** uses the game's own move-an-entity call; teleport to destination reads the map's marked spot and
  its ground height.
- The menu's window and keys live in `victory-gpu` (`modmenu.rs`); the game side lives in `victory-hle`
  (`modules/modmenu.rs`, `godmode.rs`, `spawn.rs`, `healthscan.rs`).

## Adding it to another VIctory fork

`src/` holds the five files as the patch adds them. The rest of the patch is about 135 lines in six places:

1. `victory-gpu/src/lib.rs`: `pub mod modmenu;`
2. `victory-gpu/src/host.rs`: `crate::modmenu::set_game_window(hwnd)` once the game's window exists.
3. `victory-hle/src/modules/mod.rs`: the four modules.
4. `victory-hle/src/modules/gameinput.rs`: the menu's held buttons added to the pad the title reads, the pad
   noted for super jump (`note_pad`), `spawn::on_title_thread()` at the top of `current_reading`, and the menu's
   keys taken out of the keyboard state (`swallows`).
5. `apps/victory/src/run.rs`: the four `install(image.base(), size)` calls before the title runs.
6. `victory-loader/src/lib.rs`: two small helpers, `image_bytes` and `write_image`.

The game side also uses `victory_gpu::kernel_will_write` (the write guards most forks from cool_fox on have).

## Status and known faults

- Beta. Played on the author's own loader, a fork of the same cool_fox base as foxhound. On foxhound it builds and
  its tests pass (81, the menu's and the game input's); reports from foxhound players are welcome.
- Cheats are off in this beta. Give weapon, money and stamina: no way in found yet.
- People far away keep a box until they are close enough for their bones to be read.

## Credits

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its contributors, and the forks it grew into,
  among them [codec-d/cool_fox](https://github.com/codec-d/cool_fox) and
  [readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound) (see their credits). Unknown Menu is a
  small addition on top of their work.
- Much of Unknown Menu's code was written with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as VIctory and foxhound. See [LICENSE](LICENSE).
