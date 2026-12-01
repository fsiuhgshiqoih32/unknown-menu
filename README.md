# Unknown Menu (beta)

An in-game mod menu for **gta 6** play on the VIctory family of Xbox Series compatibility layers:
[VIctory](https://github.com/Marvisak/VIctory), [foxhound](https://github.com/readmet3xt-lab/foxhound),
[cool_fox](https://github.com/codec-d/cool_fox) and their forks. Press **F8** in the game.

**This is a beta.** What works is below; Cheats are switched off in this version because they did not work well
enough yet.

![Unknown Menu's main page](docs/main.png)

> **This repository contains no game files, code, assets or data** (the few screenshots of cars in the README are
> the author's own captures). You need your own legally obtained copy of the
> title and a loader that runs it. Unknown Menu is not affiliated with or endorsed by the title's developer or
> publisher, Microsoft/Xbox, or the authors of the loaders it works with.

## Install it (Windows, under a minute)

You need a VIctory-family loader that already runs your game.

**1. Download** `UnknownMenuSetup.exe` from the [latest release](https://github.com/fsiuhgshiqoih32/unknown-menu/releases).
Windows may warn that the publisher is unknown (the program is not signed): click **More info**, then
**Run anyway**. The release notes list each file's SHA-256.

**2. Close the game and its launcher**, start the setup and press **Next**.

![Setup, page 1: what it does and what you need](docs/setup/1-welcome.png)

**3. Pick your loader's folder**: the one with `victory.exe` in it (for foxhound, the folder with `Foxhound.exe`).
The setup looks beside itself, at the desktop shortcut foxhound makes and in your Downloads folder; if it did not
find it, press **Browse**.

![Setup, page 2: the loader's folder, found](docs/setup/2-folder.png)

**4. Build the vehicle list and press Install.** Leave both switches on. "Build the vehicle list" reads your own
copy of the game (its `packs.rpf` and `data.rpf`) for the vehicles Spawn vehicle can make; put your game's folder
in the box if the setup did not find it (foxhound's launcher tells it where the game is). It takes a minute or two.
There is nothing to switch on: victory.exe loads the menu by itself.

![Setup, page 3: the data folder, the vehicle list and the game folder](docs/setup/3-options.png)

**5. Done.** Start your game as always and press **F8**.

![Setup, page 4: every step done](docs/setup/4-done.png)

**To take it out**, run the setup again and pick the same folder: **Remove** deletes the menu's file (and puts back
an `xinput1_4.dll` that was there before). Your saves, settings and `mod-menu-data` are kept.

**Without the setup:** copy `xinput1_4.dll` from the release next to `victory.exe`. Delete it to take the menu out,
or start a run with `VICTORY_MOD_MENU=0` to keep it out of that run.

### How it gets in

victory.exe uses XInput (the gamepad API), and Windows looks for `xinput1_4.dll` in victory.exe's own folder
first. Unknown Menu's `xinput1_4.dll` passes every XInput call on to Windows' own, and brings the menu in once the
loader has mapped the game: it finds the game in memory, checks the game's code at every place it uses (and turns
a feature off where the code differs), and opens its window over the game's. It stays out of a `victory.exe` that
already has Unknown Menu built in, and out of every other program. Its source is in [dll/](dll) and [src/](src).

Coming from 0.2 (which replaced foxhound's `victory.exe`)? The setup puts your own `victory.exe` back first and
takes `MOD_MENU=1` out of foxhound's Further switches; neither is needed now.

A DLL named like a Windows one, beside a program, is a common way to add mods, and some antivirus programs flag it
for that reason. If yours does, the source is here to read and build yourself (below).

## What it does

| Page | What it does |
|---|---|
| Godmode | holds your health at 5,000 while it is on; turning it off gives you full health back |
| Heal | fills your health (once Godmode has found it) |
| Spawn vehicle | any vehicle of your list (the setup builds it from your copy of the game; see below), as cards with pictures and a search, at a spot you choose (a green box on the ground shows where while you pick). **Get in** seats you in the new vehicle |
| Wallhack | skeletons through walls: green on you, red on every person within 150 m (animals left out), with distances for those within 40 m |
| Movement | teleport to the destination marked on your map, teleport 15 m ahead, super jump (about 4.5 m higher), super run (about twice as far) |
| Cheats | **off in this beta** (greyed out, marked "Soon") |
| Give weapon, money, stamina | not working yet (marked "Soon") |

<p>
  <img src="docs/grid.png" alt="Spawn vehicle: seven cars as cards with photos, one picked to spawn" width="380">
  <img src="docs/search.png" alt="Spawn vehicle's search: cards with photos, and icons for vehicles without one" width="380">
</p>
<p>
  <img src="docs/godmode.png" alt="Godmode on: holding the player's health" width="380">
  <img src="docs/sections.png" alt="Spawn vehicle: the spawn spot, Get in, and the vehicle sections" width="380">
</p>
<p>
  <img src="docs/movement.png" alt="Movement: super jump, super run and two teleports" width="380">
  <img src="docs/cheats-off.png" alt="The Cheats line greyed out, with the note that cheats are off in this beta" width="380">
</p>

The car photos on these cards are the author's own screenshots, taken in their own copy of the game with the menu's
Spawn vehicle. The menu shows yours the same way once you make pictures (below); vehicles without one get an icon.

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

While the menu is open the game does not see the arrows, Enter or Backspace, and it never sees F8.

## The vehicle list comes from your own copy

Spawning passes the game's own 64-bit id of a vehicle model, and those ids come from your copy of the game, so
none are shipped here. The setup's "Build the vehicle list" makes the list from your game's files and puts it at
`mod-menu-data\mod-menu-list.txt` beside `victory.exe`. Without a list the vehicle page stays empty; everything
else works without one. To make it again later (another game folder, a game update), run the setup again.

How it is made ([installer/VehicleList.cs](installer/VehicleList.cs)): `packs.rpf` holds tables pairing each
model's name hash with its 64-bit id, and `data.rpf` the game's text in every language. The vehicles are the one
table whose models have English names, and those names are what the menu shows. Nothing is sent anywhere; only
the list file is written.

You can also write or edit the list by hand (another file can be named with the switch
`VICTORY_MOD_MENU_LIST=C:\path\to\list.txt`):

```text
# section <heading>: the vehicles after it are listed under that heading
section Super
# vehicle <model name> 0x<64-bit model id> [name to show]
vehicle examplecar 0x0123456789abcdef Example Car
# weapon <weapon name>: for Give weapon (not working yet)
weapon weapon_example
```

A vehicle can be written by its model name (hashed with `joaat`, as the game does) or by that hash, `0x...`; the
setup writes hashes and English names. Lines can be grouped under `section` lines, which the menu shows as pages.

### Pictures on the cards

The cards show a picture of each vehicle from `mod-menu-data\pictures\<model>.bmp`; without one they show an icon
for its kind (as in the pictures above). `python mod-menu-data\make_pictures.py "<folder of your screenshots>"`
(needs Pillow) makes them from your own screenshots: name each one like `001 '90 Maker Name.png` (a number, an
optional year, the name shown in the game) and it is matched to your list by that name, else by the model name.

## Switches

Set them where your loader takes `VICTORY_...` switches: foxhound's launcher under Further switches (one
`NAME=value` a line, without `VICTORY_`), or in the window or script that starts victory.exe.

| Switch | What |
|---|---|
| `VICTORY_MOD_MENU=0` | keeps the menu out of a run (it is on whenever its DLL is there) |
| `VICTORY_MOD_MENU_LIST=<file>` | your list file (above) |
| `VICTORY_HEALTH_SCAN=1` | adds a Find health page: a memory search to narrow down your health by hand ("I lost health", "Health didn't change", ...), in case Godmode cannot find it on its own |
| `VICTORY_MOD_MENU_REMOTE=<file>` | a test channel: every quarter second the menu does the lines written to that file (`key down`, `pad a`, `spawn <model>`, `godmode on`, `teleport`, ...) and empties it. For automated tests; leave it off |

## Build it yourself

You need Rust (the version in `dll\rust-toolchain.toml`; rustup fetches it) and the Visual Studio Build Tools.

```powershell
git clone https://github.com/fsiuhgshiqoih32/unknown-menu
cd unknown-menu\dll
cargo build --release
```

That makes `dll\target\release\xinput1_4.dll`. The menu's five source files in `src\` compile there unchanged,
against three small crates (in `dll\crates`) that stand in for the loader crates they use.
`installer\build.ps1 -Dll dll\target\release\xinput1_4.dll` builds the setup around it (with the .NET Framework
compiler that comes with Windows).

**Built into a loader instead:** [patches/unknown-menu-foxhound-v0.8.2.patch](patches/unknown-menu-foxhound-v0.8.2.patch)
adds the menu to foxhound's own source (it applies to v0.8.2 and to its main branch as of 2026-12-01): `git apply`
it in a foxhound checkout and build as foxhound's README says. A victory.exe built that way needs no DLL (and the DLL
stays out of it).

## Which game build

Every feature checks the game's code at each place it uses before it touches anything, and turns itself off (the
menu says so) where the code differs. It was written for the title's build 1.0.2.1, the one the VIctory loaders
support. On another build it stays safe, but most features will be off.

## How it works, in short

- **Godmode and Heal** find the player's health block in memory by the two code pointers it starts with, take the
  one whose health drops at your first hit, and hold it.
- **Spawn vehicle** calls the game's own vehicle-cheat routine with the model's id, posted to the game thread the
  cheats run on (from one of the game's own threads: the DLL hooks the game's clock reads to get there). The spot is
  set by changing the distance and side the routine places a vehicle at.
- **Wallhack** reads each character's bone names and parents from its skeleton data and the live rotations from
  its animation frame, and draws them with the game's camera.
- **Movement** uses the game's own move-an-entity call; teleport to destination reads the map's marked spot and
  its ground height.
- The DLL keeps the menu's keys from the game by hooking victory.exe's key reads, and writes the game's memory the
  way the game does, so a loader that watches the game's writes (to copy them to the graphics card) sees them.

## Adding it to another VIctory fork's source

`src/` holds the five files as the patch adds them. The rest of the patch is about 135 lines in six places:

1. `victory-gpu/src/lib.rs`: `pub mod modmenu;`
2. `victory-gpu/src/host.rs`: `crate::modmenu::set_game_window(hwnd)` once the game's window exists.
3. `victory-hle/src/modules/mod.rs`: the four modules.
4. `victory-hle/src/modules/gameinput.rs`: the menu's held buttons added to the pad the title reads, the pad
   noted for super jump (`note_pad`), `spawn::on_title_thread()` at the top of `current_reading`, and the menu's
   keys taken out of the keyboard state (`swallows`).
5. `apps/victory/src/run.rs`: the four `install(image.base(), size)` calls before the title runs.
6. `victory-loader/src/lib.rs`: two small helpers, `image_bytes` and `write_image`.

## Status and known faults

- Beta. The DLL was tested with an unmodified foxhound 0.8.2 and with upstream VIctory (`63bcca4`): the game is
  found, Godmode and Spawn vehicle report ready, and the menu opens over the game. In the game on foxhound, Godmode
  held the player's health and Spawn vehicle made a car. Reports from other loaders are welcome.
- At a very low frame rate (a first run that is still compiling its shaders), Get in can give up before it reaches
  the car: walk to it and press Y.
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
