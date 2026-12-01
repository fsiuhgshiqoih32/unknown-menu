# Unknown Menu

An in-game mod menu for **single-player** play on the VIctory family of Xbox Series compatibility layers. Press
**F8** in the game.

It comes as a patch for [foxhound](https://github.com/readmet3xt-lab/foxhound) (made and tested against its commit
`297f58a`), plus the menu's source files for anyone who wants to add it to another VIctory fork.

![Unknown Menu's main page](docs/main.png)

> **This repository contains no game files, code, assets or data.** You need your own legally obtained copy of the
> title and a loader that runs it. Unknown Menu is not affiliated with or endorsed by the title's developer or
> publisher, Microsoft/Xbox, or the authors of the loaders it patches.

## What it does

| Page | What it does |
|---|---|
| Godmode | holds your health at 5,000 while it is on; turning it off gives you full health back |
| Heal | fills your health (once Godmode has found it) |
| Spawn vehicle | any vehicle in your list file (see below), in sections, as cards with pictures and a search, at a spot you choose (a green box on the ground shows where while you pick). **Get in** seats you in the new vehicle |
| Cheats | Body armor and Next weather at once, no phone needed; the other cheats are entered through the phone code for you (those must be unlocked in your save) |
| Wallhack | skeletons through walls: green on you, red on every person within 150 m (animals left out), with distances for those within 40 m |
| Movement | teleport to the destination marked on your map, teleport 15 m ahead, super jump (about 4.5 m higher), super run (about twice as far) |
| Give weapon, money, stamina | not working yet (marked "Soon" in the menu) |

<p>
  <img src="docs/grid.png" alt="Spawn vehicle: a section of vehicle cards with a search box" width="300">
  <img src="docs/movement.png" alt="The Movement page: super jump, super run and two teleports" width="380">
</p>

It is for offline single player only: it has no online features and does nothing about anti-cheat. The game turns
saving off once cheats are used; Spawn vehicle and the two direct cheats mark that as already done for the session,
so saving stays on. Phone-code cheats still turn it off, as in the game.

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

## Install on foxhound

You need what foxhound's own build needs (Git, Rust and the Visual Studio Build Tools; see "Build it yourself" in
its README) and about 30 minutes.

```powershell
git clone https://github.com/readmet3xt-lab/foxhound
git clone https://github.com/fsiuhgshiqoih32/unknown-menu
cd foxhound
git checkout 297f58aee64f5141e6601909702ffeaf264565fc
git apply ..\unknown-menu\patches\unknown-menu-foxhound-297f58a.patch
cargo build --release --locked -p victory
```

1. Copy `target\release\victory.exe` over the `victory.exe` beside your `Foxhound.exe` (keep the old one).
2. In the launcher's **Further switches** box, add a line `MOD_MENU=1`.
3. Start the game and press **F8**.

The patch was made against that one commit. On a newer foxhound try `git apply --3way ...`; if it no longer
applies, open an issue.

## Spawn vehicle needs a list from your own copy

Spawning passes the game's own 64-bit id of a vehicle model, and those ids come from your copy of the game, so
none are shipped here. Without a list the vehicle page stays empty; everything else works without one.

Put the list at `mod-menu-data\mod-menu-list.txt` beside `victory.exe` (or in one of the five folders above it), or
name it with the switch `MOD_MENU_LIST=C:\path\to\list.txt`:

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

`python mod-menu-data\make_pictures.py "<folder of your screenshots>"` (needs Pillow) turns your own screenshots
into the cards' pictures, `mod-menu-data\pictures\<model>.bmp`. Name each screenshot like
`001 '90 Maker Name.png` (a number, an optional year, the name shown in the game); it is matched to your list by
the name shown, else by the model name. Without pictures the cards show an icon for the kind of vehicle.

## Switches

foxhound's launcher puts `VICTORY_` in front of each line of Further switches; in a script, set the full name.

| Switch | What |
|---|---|
| `VICTORY_MOD_MENU=1` | turns the menu on (off by default; while it is off the menu does nothing) |
| `VICTORY_MOD_MENU_LIST=<file>` | your list file (above) |
| `VICTORY_HEALTH_SCAN=1` | adds a Find health page: a memory search to narrow down your health by hand ("I lost health", "Health didn't change", ...), in case Godmode cannot find it on its own |
| `VICTORY_MOD_MENU_REMOTE=<file>` | a test channel: every quarter second the menu does the lines written to that file (`key down`, `spawn <model>`, `godmode on`, `teleport`, ...) and empties it. For automated tests; leave it off |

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

- Played on the author's own loader, a fork of the same cool_fox base as foxhound. On foxhound `297f58a` it builds
  and its tests pass (81, the menu's and the game input's), but it has not been played there yet: reports welcome.
- People far away keep a box until they are close enough for their bones to be read.
- Give weapon, money and stamina: no way in found yet.

## Credits

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its contributors, and the forks it grew into,
  among them [codec-d/cool_fox](https://github.com/codec-d/cool_fox) and
  [readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound) (see their credits). Unknown Menu is a
  small addition on top of their work.
- Much of Unknown Menu's code was written with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as VIctory and foxhound. See [LICENSE](LICENSE).
