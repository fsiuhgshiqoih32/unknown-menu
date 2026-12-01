//! The single-player mod menu (`VICTORY_MOD_MENU=1`; off by default;
//! `docs/mod-menu.md`). F8 opens and closes it while the game's window has
//! the focus; the arrow keys move (Up/Down) and go in and back (Right/Left),
//! Enter picks, Backspace goes back. While it is open the keys it uses do not
//! reach the title (`swallows`, asked by the keyboard device in `victory-hle`).
//!
//! It is not drawn into the title's picture: it is a window of its own that
//! sits over the game's window (always on top, never takes the focus, lets the
//! mouse through), drawn with the system's fonts, so frame generation and the
//! frame pacer cannot make it blink. A thread of its own reads the keys every
//! 8 ms (a short tap of an arrow is not missed at the title's frame rate) and
//! moves, shows and hides the window.
//!
//! The menu only says what was asked for: its picks go into a queue
//! (`take_actions`) and the godmode switch into a flag (`godmode`), and the
//! side that calls the title's script commands, on the title's own script
//! thread, takes them from there (`victory-hle` `modules::modmenu`). That
//! side says through `set_status` whether it found the commands; the menu
//! shows it in its footer.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// What the player asked for, for the script side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Turn invincibility of the player on or off (it is held each frame
    /// from `godmode()` too: the title's scripts may reset it).
    Godmode(bool),
    /// Fill the player's health (and armour).
    Heal,
    /// Make a vehicle of this model (a `joaat` hash) in front of the player.
    SpawnVehicle(u32),
    /// Make a vehicle with the title's own vehicle-cheat routine: the model's
    /// 64-bit id (from the list file; `victory-hle` `modules::spawn`).
    SpawnModel(u64),
    /// Give the player this weapon (a `joaat` hash) with ammunition.
    GiveWeapon(u32),
    /// Give every weapon of the list.
    GiveAllWeapons,
    /// A step of the health search (`VICTORY_HEALTH_SCAN=1`).
    Scan(ScanStep),
    /// Enter the game's own cheat (index into [`CHEATS`]) by pressing its
    /// D-pad code on the stand-in pad.
    Cheat(usize),
    /// Run the game's own cheat function with this id at once (no unlock,
    /// no phone; `victory-hle` `modules::spawn`).
    GameCheat(usize),
    /// Move the player 15 m the way the camera looks.
    TeleportForward,
    /// Move the player to the destination marked on the game's map, on the
    /// ground there.
    TeleportDestination,
}

/// Cheats the menu runs with the game's own cheat functions (no unlock, no
/// phone, saving stays on): name, what it does, the function's id (read from
/// their code: id 3 sets the player's armor, id 6 steps the weather).
pub const DIRECT_CHEATS: [(&str, &str, usize); 2] = [("Body armor", "Fills your armor", 3), ("Next weather", "Changes the weather", 6)];
/// The phone cheats a direct one stands in for.
const REPLACED: [&str; 2] = ["Body Armor", "Cycle Weather"];

/// A line of the Cheats page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheatLine {
    /// Index into [`DIRECT_CHEATS`].
    Direct(usize),
    /// Index into [`CHEATS`].
    Phone(usize),
}

/// A D-pad direction, as the title's pad buttons (GameInput's bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up = 0x40,
    Down = 0x80,
    Left = 0x100,
    Right = 0x200,
}

/// One of the game's own cheats: its name, what it does, its D-pad code,
/// and whether it makes a vehicle. The game unlocks each through progress
/// (challenges, collectibles); one not unlocked yet may do nothing. The codes
/// are the published ones the user gave (2026-11-30).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cheat {
    pub name: &'static str,
    pub about: &'static str,
    pub code: &'static [Dir],
    pub vehicle: bool,
}

use Dir::{Down as D, Left as L, Right as R, Up as U};

pub const CHEATS: [Cheat; 18] = [
    Cheat { name: "Maibatsu Boomazoom", about: "Spawns a Boomazoom", code: &[L, U, R, D, L, L, U, L], vehicle: true },
    Cheat { name: "MTL Pumper", about: "Spawns a fire truck", code: &[L, U, R, D, L, R, R, U], vehicle: true },
    Cheat { name: "HVY Bulldozer", about: "Spawns a bulldozer", code: &[L, U, R, D, L, R, R, D], vehicle: true },
    Cheat { name: "$250,000", about: "Gives $250,000", code: &[U, R, D, L, U, L, D, R], vehicle: false },
    Cheat { name: "Body Armor", about: "Adds body armor", code: &[D, U, L, U, U, U, U, U, D, D], vehicle: false },
    Cheat { name: "Max Ammo", about: "Fills all ammo", code: &[D, U, R, D, L, L, U, U, D, L], vehicle: false },
    Cheat { name: "Infinite Ammo", about: "Ammo never runs out", code: &[D, U, R, D, L, L, U, D, D, D], vehicle: false },
    Cheat { name: "No Reload", about: "Infinite ammo, no reloading", code: &[D, U, R, D, L, L, U, D, D, U], vehicle: false },
    Cheat { name: "Unlimited Focus", about: "Focus never runs out", code: &[D, U, U, D, U, D, U, D, U, R], vehicle: false },
    Cheat { name: "Attack Force", about: "Hits launch targets", code: &[D, U, L, L, R, D, D, U, D], vehicle: false },
    Cheat { name: "Vehicle Force", about: "Collisions launch targets", code: &[D, U, L, L, R, D, L, U, D], vehicle: false },
    Cheat { name: "Exploding Balls", about: "Sports balls explode", code: &[D, U, L, L, R, D, D, U, R], vehicle: false },
    Cheat { name: "Cycle Weather", about: "Next weather", code: &[D, R, U, D, R, U, R], vehicle: false },
    Cheat { name: "Drunk", about: "You and your partner get drunk", code: &[U, L, R, U, U, L, R, U, L, R], vehicle: false },
    Cheat { name: "Raise Heat Level", about: "More heat across the map", code: &[L, D, R, D, U, D, U], vehicle: false },
    Cheat { name: "Cataclysm", about: "Murky smoke filter", code: &[D, D, U, R, R, U, L, L, R, R], vehicle: false },
    Cheat { name: "Dollhouse", about: "Vivid narrow filter", code: &[D, D, U, R, R, U, L, L, D, R], vehicle: false },
    Cheat { name: "Faded Glory", about: "Colour CRT filter", code: &[D, D, U, R, R, U, L, L, L, R], vehicle: false },
];

/// How a cheat is entered, from the game's own help text for each cheat:
/// "press ~INPUT_GAME_MENU_UP~ to use your phone, then hold
/// ~INPUT_OPEN_WHEEL_MENU~ and ~INPUT_COVER~ and press" the code. Those are
/// taken to be D-pad up, LB and RB (GameInput's bits), the usual layout; the
/// game has not been seen taking them yet.
pub const PHONE: u32 = Dir::Up as u32;
pub const HOLD: u32 = 0x400 | 0x800;
/// How long each press is held, and the gap after it. The title runs at about
/// 10 frames a second here: shorter presses could fall between frames.
pub const PRESS_MS: u64 = 250;
pub const GAP_MS: u64 = 250;
/// A pause after the menu closes, before the phone is opened.
pub const LEAD_MS: u64 = 500;
/// How long the phone gets to come up.
pub const PHONE_MS: u64 = 2000;
/// How long LB and RB are held before the first press and after the last.
pub const HOLD_MS: u64 = 400;

/// The pad buttons a cheat entry holds `elapsed_ms` after it was started:
/// `Some(bits)` while it runs, `None` once it is over. A pause, a tap of Up
/// for the phone, a wait, then LB and RB held through the code.
pub fn code_buttons(code: &[Dir], elapsed_ms: u64) -> Option<u32> {
    let mut t = elapsed_ms;
    for (bits, ms) in [(0, LEAD_MS), (PHONE, PRESS_MS), (0, PHONE_MS), (HOLD, HOLD_MS)] {
        if t < ms {
            return Some(bits);
        }
        t -= ms;
    }
    let each = PRESS_MS + GAP_MS;
    if let Some(dir) = code.get((t / each) as usize) {
        return Some(HOLD | if t % each < PRESS_MS { *dir as u32 } else { 0 });
    }
    (t - code.len() as u64 * each < HOLD_MS).then_some(HOLD)
}

/// Said before the first cheat of a session: the game's own warning is
/// "Achievements will not be awarded and saving will be disabled for the
/// duration of the session."
pub const CHEAT_WARNING: &str = "Cheats turn off saving until you restart. Enter again to use";

/// The health search's steps (`victory-hle` `modules::healthscan`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanStep {
    /// At full health: note every value that could be it.
    Start,
    /// Health went down since the last step.
    Lost,
    /// Health stayed the same.
    Same,
    /// Health went up.
    Gained,
    /// Hold what is left at the values noted at the start (a test of godmode).
    Lock,
    /// Write what is left, with what lies around it, to a file.
    Save,
}

const SCAN_ROWS: [(&str, ScanStep); 6] = [
    ("Start (at full health)", ScanStep::Start),
    ("I lost health", ScanStep::Lost),
    ("Health didn't change", ScanStep::Same),
    ("I gained health", ScanStep::Gained),
    ("Lock them (test godmode)", ScanStep::Lock),
    ("Save results", ScanStep::Save),
];

/// Keys the menu reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Toggle,
    Up,
    Down,
    /// Enter: pick.
    Enter,
    /// Right arrow: open a list, or pick.
    Right,
    /// Backspace: back (in the vehicle grid: the search's last letter
    /// first).
    Back,
    /// Left arrow: back (in the vehicle grid: the card to the left).
    Left,
    /// A letter, digit or space typed: the vehicle search.
    Char(char),
}

/// Virtual keys: F8, arrows, Enter, Backspace.
pub const VK_TOGGLE: u8 = 0x77;
const VK_UP: u8 = 0x26;
const VK_DOWN: u8 = 0x28;
const VK_LEFT: u8 = 0x25;
const VK_RIGHT: u8 = 0x27;
const VK_ENTER: u8 = 0x0D;
const VK_BACK: u8 = 0x08;

/// The `joaat` hash RAGE titles name models and weapons by: case folded, as
/// the title's own lookups do.
pub const fn joaat(name: &[u8]) -> u32 {
    let mut h: u32 = 0;
    let mut i = 0;
    while i < name.len() {
        h = h.wrapping_add(name[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A named model or weapon: what the menu shows, the hash it passes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub label: String,
    pub hash: u32,
    /// The title's 64-bit id of a vehicle model, when the list file gives it
    /// (`vehicle <name> 0x<id>`): what Spawn vehicle passes.
    pub id: Option<u64>,
    /// The heading it is listed under (`section <name>` before it), or none.
    pub section: String,
    /// The model name as written (lower case), shown under the label.
    pub name: String,
}

impl Entry {
    /// `name` is a model name (hashed) or a hash written `0x...`.
    pub fn parse(name: &str) -> Option<Entry> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let hash = match name.strip_prefix("0x").or_else(|| name.strip_prefix("0X")) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => joaat(name.as_bytes()),
        };
        Some(Entry { label: pretty(name), hash, id: None, section: String::new(), name: name.to_ascii_lowercase() })
    }

    /// A list file line's rest: a name, then the 64-bit id if given, then
    /// the name to show if given (the game's own, with spaces).
    pub fn parse_line(rest: &str) -> Option<Entry> {
        let mut words = rest.split_whitespace();
        let mut entry = Entry::parse(words.next()?)?;
        if let Some(id) = words.next() {
            let hex = id.strip_prefix("0x").or_else(|| id.strip_prefix("0X"))?;
            entry.id = Some(u64::from_str_radix(hex, 16).ok()?).filter(|&id| id != 0);
        }
        let shown = words.collect::<Vec<_>>().join(" ");
        if !shown.is_empty() {
            entry.label = shown;
        }
        Some(entry)
    }
}

/// A name as the menu shows it: `weapon_` left off, `_` as spaces, the
/// first letter a capital (`weapon_assaultrifle` is "Assaultrifle").
pub fn pretty(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let bare = if lower.starts_with("weapon_") && name.len() > 7 { &name[7..] } else { name };
    let spaced = bare.replace('_', " ").trim().to_owned();
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The lists the menu offers. Built in: names of the engine's earlier
/// titles, a guess for this one (`docs/mod-menu.md`); a list file replaces
/// them (`VICTORY_MOD_MENU_LIST`, lines `vehicle <name>` and `weapon <name>`,
/// `#` starts a comment).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lists {
    pub vehicles: Vec<Entry>,
    pub weapons: Vec<Entry>,
}

const VEHICLES: [&str; 8] = ["adder", "zentorno", "sultan", "infernus", "bati", "sanchez", "buzzard", "dinghy"];
const WEAPONS: [&str; 8] = [
    "weapon_pistol",
    "weapon_combatpistol",
    "weapon_smg",
    "weapon_assaultrifle",
    "weapon_carbinerifle",
    "weapon_pumpshotgun",
    "weapon_sniperrifle",
    "weapon_rpg",
];

impl Lists {
    pub fn built_in() -> Lists {
        Lists {
            vehicles: VEHICLES.iter().filter_map(|n| Entry::parse(n)).collect(),
            weapons: WEAPONS.iter().filter_map(|n| Entry::parse(n)).collect(),
        }
    }

    /// A list file's text; a kind it leaves empty keeps the built-in list.
    pub fn parse(text: &str) -> Lists {
        let mut vehicles = Vec::new();
        let mut weapons = Vec::new();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((kind, rest)) = line.split_once(char::is_whitespace) else { continue };
            if kind.eq_ignore_ascii_case("section") {
                section = rest.trim().to_owned();
                continue;
            }
            let Some(mut entry) = Entry::parse_line(rest) else { continue };
            match kind.to_ascii_lowercase().as_str() {
                "vehicle" => {
                    entry.section = section.clone();
                    vehicles.push(entry);
                }
                "weapon" => weapons.push(entry),
                _ => {}
            }
        }
        let built = Lists::built_in();
        Lists {
            vehicles: if vehicles.is_empty() { built.vehicles } else { vehicles },
            weapons: if weapons.is_empty() { built.weapons } else { weapons },
        }
    }

    /// The list file: `VICTORY_MOD_MENU_LIST`, else `mod-menu-data\mod-menu-list.txt`
    /// in the loader's folder or one of the five above it (the data folder
    /// beside the repository).
    fn path() -> Option<std::path::PathBuf> {
        if let Some(path) = std::env::var_os("VICTORY_MOD_MENU_LIST") {
            return Some(path.into());
        }
        let exe = std::env::current_exe().ok()?;
        exe.ancestors()
            .skip(1)
            .take(6)
            .map(|dir| dir.join("mod-menu-data").join("mod-menu-list.txt"))
            .find(|p| p.is_file())
    }

    fn load() -> Lists {
        match Lists::path() {
            Some(path) => match std::fs::read_to_string(&path) {
                Ok(text) => Lists::parse(&text),
                Err(e) => {
                    tracing::warn!(path = %std::path::Path::new(&path).display(), error = %e, "mod menu: the list file cannot be read; the built-in lists are used");
                    Lists::built_in()
                }
            },
            None => Lists::built_in(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Main,
    Vehicles,
    /// One section of Spawn vehicle (`Menu::group`).
    Group,
    /// Super jump, super run, teleport.
    Movement,
    Weapons,
    Health,
    Cheats,
}

/// Where Spawn vehicle makes the car, from the player: its name, metres
/// ahead (negative: behind) and to the right (negative: left). The game's
/// own cheat makes it 10 m ahead.
pub const SPOTS: [(&str, f32, f32); 5] = [
    ("In front, 5 m", 5.0, 0.0),
    ("In front, 10 m", 10.0, 0.0),
    ("On your right", 0.0, 4.0),
    ("On your left", 0.0, -4.0),
    ("Behind you", -6.0, 0.0),
];

static SPOT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Spawn vehicle's setting lines before its sections: Spawn spot, Get in.
const VEHICLE_SETTINGS: usize = 2;

/// The pad button the game enters the nearest vehicle with (Y).
pub const ENTER_VEHICLE: u32 = 0x20;

static GET_IN: AtomicBool = AtomicBool::new(true);

/// Whether "Get in after spawning" is on.
pub fn get_in() -> bool {
    GET_IN.load(Ordering::Relaxed)
}

/// Holds pad buttons now for `ms` milliseconds on the pad the game reads
/// (`victory-hle` `modules::spawn`: Get in after spawning).
pub fn hold_pad(bits: u32, ms: u64) {
    let from = std::time::Instant::now();
    *later_pad().lock().unwrap_or_else(PoisonError::into_inner) = Some((bits, from, from + std::time::Duration::from_millis(ms)));
}

/// Pad buttons pressed later: which, from when, until when.
fn later_pad() -> &'static Mutex<Option<(u32, std::time::Instant, std::time::Instant)>> {
    static PAD: Mutex<Option<(u32, std::time::Instant, std::time::Instant)>> = Mutex::new(None);
    &PAD
}

/// The box shown in the game where the next vehicle goes: its 8 corners on
/// the game window (0 to 1 across and down; bottom 4 first), set by
/// `victory-hle` `modules::spawn` while [`marker_wanted`].
fn marker_cell() -> &'static Mutex<Option<[[f32; 2]; 8]>> {
    static MARKER: Mutex<Option<[[f32; 2]; 8]>> = Mutex::new(None);
    &MARKER
}

static WALLHACK: AtomicBool = AtomicBool::new(false);
static SUPER_JUMP: AtomicBool = AtomicBool::new(false);
static SUPER_RUN: AtomicBool = AtomicBool::new(false);
static TELEPORTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TO_DESTINATION: AtomicBool = AtomicBool::new(false);

/// Whether Teleport to destination was asked for since the last call.
pub fn take_destination_teleport() -> bool {
    TO_DESTINATION.swap(false, Ordering::Relaxed)
}

/// Whether Super jump and Super run are on (`victory-hle` `modules::spawn`).
pub fn super_jump() -> bool {
    enabled() && SUPER_JUMP.load(Ordering::Relaxed)
}

pub fn super_run() -> bool {
    enabled() && SUPER_RUN.load(Ordering::Relaxed)
}

/// The game's jump button on foot (A, GameInput's bit).
pub const JUMP: u32 = 0x4;

/// The pad buttons the title read last, and when the jump button last went down.
static PAD_SEEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static JUMP_PRESSED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Notes the pad buttons the title reads now (`victory-hle` `gameinput`), the
/// test channel's included.
pub fn note_pad(buttons: u32) {
    let before = PAD_SEEN.swap(buttons, Ordering::Relaxed);
    if buttons & JUMP != 0 && before & JUMP == 0 {
        *JUMP_PRESSED.lock().unwrap_or_else(PoisonError::into_inner) = Some(std::time::Instant::now());
    }
}

/// When the jump button last went down (`victory-hle` `modules::spawn`: super
/// jump starts on it).
pub fn jump_pressed() -> Option<std::time::Instant> {
    *JUMP_PRESSED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many teleports were asked for and not yet done (taken all at once).
pub fn take_teleports() -> usize {
    TELEPORTS.swap(0, Ordering::Relaxed)
}

/// Whether the Wallhack switch is on (`victory-hle` `modules::spawn` then
/// marks people and vehicles through walls).
pub fn wallhack() -> bool {
    enabled() && WALLHACK.load(Ordering::Relaxed)
}

/// The wallhack writes the distance under the ones nearer than this (metres).
pub const LABEL_WITHIN: f32 = 40.0;

/// A person or vehicle marked by the wallhack: the middle of its outline on
/// the game window (0 to 1), the outline's half size, what kind it is, and
/// its distance in metres.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub at: [f32; 2],
    pub half: [f32; 2],
    pub vehicle: bool,
    pub metres: f32,
    /// The player.
    pub you: bool,
    /// Its skeleton: a line from each bone to its parent, on the game window
    /// (0 to 1). Drawn instead of the outline when there is one.
    pub bones: Vec<[[f32; 2]; 2]>,
}

fn tags_cell() -> &'static Mutex<Vec<Tag>> {
    static TAGS: Mutex<Vec<Tag>> = Mutex::new(Vec::new());
    &TAGS
}

/// Sets what the wallhack marks now.
pub fn set_tags(tags: Vec<Tag>) {
    *tags_cell().lock().unwrap_or_else(PoisonError::into_inner) = tags;
}

fn tags() -> Vec<Tag> {
    tags_cell().lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The Wallhack line's note: how many are marked.
fn wallhack_note() -> String {
    if !WALLHACK.load(Ordering::Relaxed) {
        return String::new();
    }
    let t = tags();
    let people = t.iter().filter(|t| !t.vehicle && !t.you).count();
    format!("{people} people")
}

/// Sets (or clears) the box to show in the game.
pub fn set_marker(corners: Option<[[f32; 2]; 8]>) {
    *marker_cell().lock().unwrap_or_else(PoisonError::into_inner) = corners;
}

fn marker() -> Option<[[f32; 2]; 8]> {
    *marker_cell().lock().unwrap_or_else(PoisonError::into_inner)
}

/// While Spawn vehicle's pages are open: where the next vehicle goes (metres
/// ahead and to the right), so the box can be shown there in the game.
pub fn marker_wanted() -> Option<(f32, f32)> {
    (enabled() && TYPING.load(Ordering::Relaxed)).then(spawn_spot)
}

/// The game window's width over its height (1.78 when unknown).
pub fn game_aspect() -> f32 {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
        let raw = GAME_WINDOW.load(Ordering::Relaxed);
        let mut r = RECT::default();
        // SAFETY: a query about a window handle (a stale one fails).
        if raw != 0 && unsafe { GetClientRect(HWND(raw as *mut _), &mut r) }.is_ok() && r.bottom > r.top {
            return (r.right - r.left) as f32 / (r.bottom - r.top) as f32;
        }
    }
    16.0 / 9.0
}

/// Where the next vehicle goes: metres ahead and to the right of the player
/// (`victory-hle` `modules::spawn`).
pub fn spawn_spot() -> (f32, f32) {
    let (_, ahead, right) = SPOTS[SPOT.load(Ordering::Relaxed) % SPOTS.len()];
    (ahead, right)
}

const MAIN: [&str; 8] = ["Godmode", "Spawn vehicle", "Give weapon", "Give all weapons", "Heal", "Cheats", "Wallhack", "Movement"];
/// The main page's line of the Wallhack switch, of Movement, and of Find health after them.
const WALLHACK_LINE: usize = 6;
const MOVEMENT_LINE: usize = 7;
const HEALTH_LINE: usize = 8;

/// The Movement page's lines.
const MOVES: [(&str, &str); 4] =
    [("Super jump", ""), ("Super run", ""), ("Teleport to destination", "Mark it on the map first"), ("Teleport forward", "15 m where you look")];

/// Main-page lines that do nothing yet (no way to make a vehicle or give a
/// weapon has been found in this title: `docs/mod-menu.md`). They are shown
/// greyed out with a note, and picking one says why.
const NOT_YET: [usize; 3] = [2, 3, CHEATS_LINE];
const NOT_YET_WHY: &str = "Not available yet: the game has no command for this that could be found";
/// The main page's Cheats line: off in the beta (the cheats did not work
/// well enough yet), greyed out like the lines above.
const CHEATS_LINE: usize = 5;
const CHEATS_OFF_WHY: &str = "Cheats are off in this beta: they do not work well enough yet";

/// What picking a greyed-out main-page line says.
fn not_yet_why(line: usize) -> &'static str {
    if line == CHEATS_LINE { CHEATS_OFF_WHY } else { NOT_YET_WHY }
}

/// Lines of a list page shown at once.
pub const VISIBLE: usize = 10;

/// What a line of the menu is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A switch, shown as an ON or OFF pill.
    Toggle(bool),
    /// Opens a list (shown with an arrow).
    Submenu,
    /// Does something when picked.
    Action,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub kind: RowKind,
    pub selected: bool,
    /// A short state on the right ("Holding", "Not yet").
    pub note: String,
    /// False for what does nothing yet (drawn greyed out).
    pub enabled: bool,
}

/// What the window draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// The page's name in the header ("Unknown Menu" on the main page).
    pub title: String,
    /// The line under it.
    pub subtitle: String,
    /// The lines shown (at most [`VISIBLE`]).
    pub rows: Vec<Row>,
    /// Where the picked line is in the whole list, and how long it is
    /// (the footer shows "3 / 8" when the list scrolls).
    pub cursor: usize,
    pub total: usize,
    pub status: String,
    /// On Spawn vehicle's pages: where the car will be made, in decimetres
    /// ahead of and to the right of the player (for the marker in the game).
    pub spot: Option<(i32, i32)>,
    /// A section's vehicles (or the search's) as cards, instead of lines.
    pub grid: Option<Grid>,
}

/// What a card's picture shows while there is no picture of the vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Car,
    Bike,
    Bicycle,
    Truck,
    Plane,
    Heli,
    Boat,
}

impl Icon {
    /// The icon for a section of the list file.
    pub fn of_section(section: &str) -> Icon {
        match section {
            "Motorcycles" => Icon::Bike,
            "Bicycles & Scooters" => Icon::Bicycle,
            "Planes" => Icon::Plane,
            "Helicopters" => Icon::Heli,
            "Boats" => Icon::Boat,
            "Trucks" | "Industrial" | "Trailers" | "Trains" | "Vans" | "Service & Emergency" | "Military" => Icon::Truck,
            _ => Icon::Car,
        }
    }
}

/// A vehicle's card: its name, model name, icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub label: String,
    pub model: String,
    pub icon: Icon,
}

/// The cards shown (at most [`GRID_COLS`] by [`GRID_ROWS`]), which is
/// picked, and the search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grid {
    pub cards: Vec<Card>,
    /// Index into `cards` of the picked one, if shown.
    pub picked: Option<usize>,
    pub search: String,
}

/// The vehicle grid's columns, and its rows shown at once.
pub const GRID_COLS: usize = 3;
pub const GRID_ROWS: usize = 3;

/// The menu's state. Pure: keys in, actions out (tests drive it).
#[derive(Debug)]
pub struct Menu {
    pub open: bool,
    page: Page,
    cursor: usize,
    /// The main page's cursor, kept while a list is open.
    main_cursor: usize,
    pub godmode: bool,
    lists: Lists,
    /// The script side's word, shown in the footer.
    pub status: String,
    /// The main page has "Find health" (`VICTORY_HEALTH_SCAN=1`).
    scan: bool,
    /// A cheat was used this session (no more warning), or the one warned
    /// about and waiting for a second Enter.
    cheats_ok: bool,
    armed: Option<usize>,
    /// The title's vehicle routine was found (`victory-hle` `modules::spawn`):
    /// Spawn vehicle lists every model with an id instead of the cheat cars.
    spawn: bool,
    /// The section open (`Page::Group`), and Spawn vehicle's cursor kept meanwhile.
    group: usize,
    vehicles_cursor: usize,
    /// Index into [`SPOTS`].
    pub spot: usize,
    /// "Get in after spawning".
    pub get_in: bool,
    /// What is typed into the vehicle search.
    pub search: String,
    /// The Wallhack switch.
    pub wallhack: bool,
    /// The Movement page's switches.
    pub super_jump: bool,
    pub super_run: bool,
}

impl Menu {
    pub fn new(lists: Lists) -> Menu {
        Menu {
            open: false,
            page: Page::Main,
            cursor: 0,
            main_cursor: 0,
            godmode: false,
            lists,
            status: "Ready".to_owned(),
            scan: false,
            cheats_ok: false,
            armed: None,
            spawn: false,
            group: 0,
            vehicles_cursor: 0,
            spot: 0,
            get_in: true,
            search: String::new(),
            wallhack: false,
            super_jump: false,
            super_run: false,
        }
    }

    /// With the health search's page.
    pub fn with_scan(mut self, scan: bool) -> Menu {
        self.scan = scan;
        self
    }

    /// With the title's vehicle routine found.
    pub fn with_spawn(mut self, spawn: bool) -> Menu {
        self.spawn = spawn;
        self
    }

    /// The list's vehicles Spawn vehicle offers (those with an id), when the
    /// title's routine was found; empty otherwise (the cheat cars are offered).
    fn spawnable(&self) -> Vec<&Entry> {
        if !self.spawn {
            return Vec::new();
        }
        self.lists.vehicles.iter().filter(|e| e.id.is_some()).collect()
    }

    /// Spawn vehicle's sections, in the list's order (none when no vehicle
    /// has one).
    fn sections(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in self.spawnable() {
            if !e.section.is_empty() && !out.contains(&e.section) {
                out.push(e.section.clone());
            }
        }
        out
    }

    /// The vehicles of the open section.
    fn group_entries(&self) -> Vec<&Entry> {
        let sections = self.sections();
        let Some(name) = sections.get(self.group) else { return Vec::new() };
        self.spawnable().into_iter().filter(|e| &e.section == name).collect()
    }

    /// Whether the vehicle search takes letters now (Spawn vehicle's pages).
    pub fn typing(&self) -> bool {
        !self.spawnable().is_empty() && matches!(self.page, Page::Vehicles | Page::Group)
    }

    /// The grid's vehicles: the search's matches (name or model name) when
    /// something is typed, else the open section's.
    fn results(&self) -> Vec<&Entry> {
        if self.search.is_empty() {
            return self.group_entries();
        }
        let s = self.search.as_str();
        self.spawnable().into_iter().filter(|e| e.label.to_ascii_lowercase().contains(s) || e.name.contains(s)).collect()
    }

    /// A key on the vehicle grid.
    fn grid_key(&mut self, key: Key) -> Option<Action> {
        let n = self.results().len();
        let col = self.cursor % GRID_COLS;
        match key {
            Key::Up => self.cursor = self.cursor.saturating_sub(GRID_COLS),
            Key::Down => self.cursor = (self.cursor + GRID_COLS).min(n.saturating_sub(1)),
            Key::Left if col > 0 => self.cursor -= 1,
            Key::Right if col + 1 < GRID_COLS && self.cursor + 1 < n => self.cursor += 1,
            Key::Left | Key::Right => {}
            Key::Enter => return self.results().get(self.cursor).and_then(|e| e.id).map(Action::SpawnModel),
            Key::Char(c) => {
                if self.search.len() < 24 {
                    self.search.push(c);
                }
                self.cursor = 0;
            }
            Key::Back if !self.search.is_empty() => {
                self.search.pop();
                self.cursor = 0;
                // The search emptied from Spawn vehicle's page goes back there.
                if self.search.is_empty() && self.group == usize::MAX {
                    self.page = Page::Vehicles;
                    self.cursor = self.vehicles_cursor;
                }
            }
            Key::Back => {
                self.page = Page::Vehicles;
                self.cursor = self.vehicles_cursor;
            }
            Key::Toggle => {}
        }
        None
    }

    /// The vehicle grid's view.
    fn grid_view(&self) -> View {
        let results = self.results();
        let n = results.len();
        let rows = n.div_ceil(GRID_COLS);
        let row = self.cursor / GRID_COLS;
        let first_row = row.saturating_sub(1).min(rows.saturating_sub(GRID_ROWS));
        let first = first_row * GRID_COLS;
        let cards = results
            .iter()
            .skip(first)
            .take(GRID_COLS * GRID_ROWS)
            .map(|e| Card { label: e.label.clone(), model: e.name.clone(), icon: Icon::of_section(&e.section) })
            .collect();
        let section = self.sections().get(self.group).cloned().unwrap_or_default();
        let title = if self.search.is_empty() { format!("{section} ({n})") } else { format!("Search ({n})") };
        let subtitle = if n == 0 {
            "Nothing matches  \u{00B7}  Backspace takes a letter off".to_owned()
        } else {
            format!("{} of {}  \u{00B7}  {}", self.cursor + 1, n, SPOTS[self.spot % SPOTS.len()].0)
        };
        View {
            title,
            subtitle,
            rows: Vec::new(),
            cursor: self.cursor,
            total: n,
            status: self.status.clone(),
            spot: None,
            grid: Some(Grid { cards, picked: self.cursor.checked_sub(first).filter(|&i| i < GRID_COLS * GRID_ROWS && self.cursor < n), search: self.search.clone() }),
        }
    }

    /// Spawn vehicle's lines after "Spawn spot": the sections, or every
    /// vehicle when there are none.
    fn vehicle_lines(&self) -> usize {
        let sections = self.sections();
        if sections.is_empty() { self.spawnable().len() } else { sections.len() }
    }

    /// The Cheats page: the direct cheats first (with the game's routine
    /// found), then the phone cheats they do not stand in for.
    fn cheat_lines(&self) -> Vec<CheatLine> {
        let direct = (0..DIRECT_CHEATS.len()).filter(|_| self.spawn).map(CheatLine::Direct);
        let phone = other_cheats().into_iter().filter(|&i| !(self.spawn && REPLACED.contains(&CHEATS[i].name))).map(CheatLine::Phone);
        direct.chain(phone).collect()
    }

    fn len(&self) -> usize {
        match self.page {
            Page::Main => MAIN.len() + usize::from(self.scan),
            Page::Vehicles if !self.spawnable().is_empty() => VEHICLE_SETTINGS + self.vehicle_lines(),
            Page::Group => self.results().len(),
            Page::Movement => MOVES.len(),
            Page::Vehicles => cheat_vehicles().len(),
            Page::Weapons => self.lists.weapons.len(),
            Page::Health => SCAN_ROWS.len(),
            Page::Cheats => self.cheat_lines().len(),
        }
    }

    /// A key was pressed; what it asks the script side to do, if anything.
    pub fn key(&mut self, key: Key) -> Option<Action> {
        if key == Key::Toggle {
            self.open = !self.open;
            return None;
        }
        if !self.open {
            return None;
        }
        if self.page == Page::Group {
            return self.grid_key(key);
        }
        let key = if key == Key::Left { Key::Back } else { key };
        if let Key::Char(c) = key {
            if self.page == Page::Vehicles && !self.spawnable().is_empty() {
                // Typing on Spawn vehicle searches every vehicle.
                self.vehicles_cursor = self.cursor;
                self.group = usize::MAX;
                self.search = c.to_string();
                self.page = Page::Group;
                self.cursor = 0;
            }
            return None;
        }
        let len = self.len().max(1);
        match key {
            // Left became Back and letters were handled above.
            Key::Toggle | Key::Left | Key::Char(_) => None,
            Key::Up => {
                self.cursor = (self.cursor + len - 1) % len;
                None
            }
            Key::Down => {
                self.cursor = (self.cursor + 1) % len;
                None
            }
            Key::Back => {
                if self.page == Page::Main {
                    self.open = false;
                } else if self.page == Page::Group {
                    self.page = Page::Vehicles;
                    self.cursor = self.vehicles_cursor;
                } else {
                    self.page = Page::Main;
                    self.cursor = self.main_cursor;
                }
                None
            }
            Key::Enter | Key::Right if self.page == Page::Main && NOT_YET.contains(&self.cursor) => {
                self.status = not_yet_why(self.cursor).to_owned();
                None
            }
            Key::Enter | Key::Right => match self.page {
                Page::Main => match self.cursor {
                    // Right on a switch does nothing: only Enter flips it.
                    0 if key == Key::Right => None,
                    0 => {
                        self.godmode = !self.godmode;
                        Some(Action::Godmode(self.godmode))
                    }
                    WALLHACK_LINE if key == Key::Right => None,
                    WALLHACK_LINE => {
                        self.wallhack = !self.wallhack;
                        self.status = format!("Wallhack {}", if self.wallhack { "on" } else { "off" });
                        None
                    }
                    1 | 2 | 5 | MOVEMENT_LINE | HEALTH_LINE => {
                        self.main_cursor = self.cursor;
                        self.page = match self.cursor {
                            1 => Page::Vehicles,
                            2 => Page::Weapons,
                            5 => Page::Cheats,
                            MOVEMENT_LINE => Page::Movement,
                            _ => Page::Health,
                        };
                        self.cursor = 0;
                        None
                    }
                    _ if key == Key::Right => None,
                    3 => Some(Action::GiveAllWeapons),
                    _ => Some(Action::Heal),
                },
                Page::Vehicles if !self.spawnable().is_empty() => {
                    if self.cursor == 0 {
                        // "Spawn spot": the next one.
                        self.spot = (self.spot + 1) % SPOTS.len();
                        self.status = format!("Spawn spot: {}", SPOTS[self.spot].0);
                        return None;
                    }
                    if self.cursor == 1 {
                        self.get_in = !self.get_in;
                        self.status = format!("Get in after spawning: {}", if self.get_in { "on" } else { "off" });
                        return None;
                    }
                    let line = self.cursor - VEHICLE_SETTINGS;
                    if self.sections().is_empty() {
                        return self.spawnable().get(line).and_then(|e| e.id).map(Action::SpawnModel);
                    }
                    self.vehicles_cursor = self.cursor;
                    self.group = line;
                    self.search.clear();
                    self.page = Page::Group;
                    self.cursor = 0;
                    None
                }
                Page::Group => None,
                Page::Movement => match self.cursor {
                    0 if key == Key::Enter => {
                        self.super_jump = !self.super_jump;
                        self.status = format!("Super jump {}", if self.super_jump { "on" } else { "off" });
                        None
                    }
                    1 if key == Key::Enter => {
                        self.super_run = !self.super_run;
                        self.status = format!("Super run {}", if self.super_run { "on" } else { "off" });
                        None
                    }
                    2 => Some(Action::TeleportDestination),
                    3 => Some(Action::TeleportForward),
                    _ => None,
                },
                Page::Vehicles | Page::Cheats => {
                    let i = match self.page {
                        Page::Vehicles => *cheat_vehicles().get(self.cursor)?,
                        _ => match *self.cheat_lines().get(self.cursor)? {
                            // The game's own function: at once, saving stays on.
                            CheatLine::Direct(d) => return Some(Action::GameCheat(DIRECT_CHEATS[d].2)),
                            CheatLine::Phone(i) => i,
                        },
                    };
                    // The first cheat of a session needs a second Enter.
                    if !self.cheats_ok && self.armed != Some(i) {
                        self.armed = Some(i);
                        self.status = CHEAT_WARNING.to_owned();
                        return None;
                    }
                    self.cheats_ok = true;
                    self.armed = None;
                    Some(Action::Cheat(i))
                }
                Page::Weapons => self.lists.weapons.get(self.cursor).map(|e| Action::GiveWeapon(e.hash)),
                Page::Health => SCAN_ROWS.get(self.cursor).map(|&(_, step)| Action::Scan(step)),
            },
        }
    }

    /// What to draw. `godmode_note` is the godmode side's word for its line.
    pub fn view(&self) -> View {
        self.view_with(&godmode_note())
    }

    pub fn view_with(&self, godmode_note: &str) -> View {
        // Spawn vehicle offers every model with an id (else the cheat cars).
        let direct = !self.spawnable().is_empty();
        let (title, entries): (&str, Vec<(String, RowKind)>) = match self.page {
            Page::Main => (
                "Unknown Menu",
                MAIN.iter()
                    .copied()
                    .chain(self.scan.then_some("Find health"))
                    .enumerate()
                    .map(|(i, name)| {
                        let kind = match i {
                            0 => RowKind::Toggle(self.godmode),
                            WALLHACK_LINE => RowKind::Toggle(self.wallhack),
                            1 | 2 | 5 | MOVEMENT_LINE | HEALTH_LINE => RowKind::Submenu,
                            _ => RowKind::Action,
                        };
                        (name.to_owned(), kind)
                    })
                    .collect(),
            ),
            Page::Health => ("Find health", SCAN_ROWS.iter().map(|(name, _)| ((*name).to_owned(), RowKind::Action)).collect()),
            Page::Vehicles if direct => {
                let sections = self.sections();
                let rest: Vec<(String, RowKind)> = if sections.is_empty() {
                    self.spawnable().iter().map(|e| (e.label.clone(), RowKind::Action)).collect()
                } else {
                    sections.iter().map(|name| (name.clone(), RowKind::Submenu)).collect()
                };
                let settings = [("Spawn spot".to_owned(), RowKind::Action), ("Get in after spawning".to_owned(), RowKind::Toggle(self.get_in))];
                ("Spawn vehicle", settings.into_iter().chain(rest).collect())
            }
            Page::Group => return self.grid_view(),
            Page::Movement => (
                "Movement",
                MOVES
                    .iter()
                    .enumerate()
                    .map(|(i, (name, _))| {
                        let kind = match i {
                            0 => RowKind::Toggle(self.super_jump),
                            1 => RowKind::Toggle(self.super_run),
                            _ => RowKind::Action,
                        };
                        ((*name).to_owned(), kind)
                    })
                    .collect(),
            ),
            Page::Vehicles => ("Spawn vehicle", cheat_vehicles().iter().map(|&i| (CHEATS[i].name.to_owned(), RowKind::Action)).collect()),
            Page::Cheats => (
                "Cheats",
                self.cheat_lines()
                    .iter()
                    .map(|line| match *line {
                        CheatLine::Direct(d) => (DIRECT_CHEATS[d].0.to_owned(), RowKind::Action),
                        CheatLine::Phone(i) => (CHEATS[i].name.to_owned(), RowKind::Action),
                    })
                    .collect(),
            ),
            Page::Weapons => ("Give weapon", self.lists.weapons.iter().map(|e| (e.label.clone(), RowKind::Action)).collect()),
        };
        self.finish_view(title.to_owned(), entries, godmode_note)
    }

    /// The view of a page from its title and lines.
    fn finish_view(&self, title: String, entries: Vec<(String, RowKind)>, godmode_note: &str) -> View {
        let _ = godmode_note.len();
        let direct = !self.spawnable().is_empty();
        let sections = self.sections();
        let first = if entries.len() > VISIBLE {
            self.cursor.saturating_sub(VISIBLE / 2).min(entries.len() - VISIBLE)
        } else {
            0
        };
        let main = self.page == Page::Main;
        let rows = entries
            .iter()
            .enumerate()
            .skip(first)
            .take(VISIBLE)
            .map(|(i, (label, kind))| {
                let not_yet = main && NOT_YET.contains(&i);
                let line = match self.page {
                    Page::Vehicles if direct => None,
                    Page::Vehicles => cheat_vehicles().get(i).copied().map(CheatLine::Phone),
                    Page::Cheats => self.cheat_lines().get(i).copied(),
                    _ => None,
                };
                let note = match (main, i) {
                    _ if not_yet => "Not yet".to_owned(),
                    _ if self.page == Page::Vehicles && direct && i == 0 => SPOTS[self.spot % SPOTS.len()].0.to_owned(),
                    _ if self.page == Page::Vehicles && direct && i == 1 => String::new(),
                    _ if self.page == Page::Vehicles && direct && !sections.is_empty() => {
                        let name = &sections[i - VEHICLE_SETTINGS];
                        self.spawnable().iter().filter(|e| &e.section == name).count().to_string()
                    }
                    _ if line.is_some() => match line.unwrap_or(CheatLine::Direct(0)) {
                        CheatLine::Direct(d) => DIRECT_CHEATS[d].1.to_owned(),
                        CheatLine::Phone(c) if self.spawn && self.page == Page::Cheats => format!("{} (phone)", CHEATS[c].about),
                        CheatLine::Phone(c) => CHEATS[c].about.to_owned(),
                    },
                    (true, 0) => godmode_note.to_owned(),
                    (true, 4) if !health_known() => "Needs godmode first".to_owned(),
                    (true, WALLHACK_LINE) => wallhack_note(),
                    _ if self.page == Page::Movement => MOVES.get(i).map_or("", |m| m.1).to_owned(),
                    _ => String::new(),
                };
                Row { label: label.clone(), kind: *kind, selected: i == self.cursor, note, enabled: !not_yet }
            })
            .collect();
        let subtitle = match self.page {
            Page::Main => "Beta  \u{00B7}  single player  \u{00B7}  F8 to close".to_owned(),
            Page::Vehicles if direct => format!("{} vehicles  \u{00B7}  type to search", self.spawnable().len()),
            Page::Group => format!("{} of {}  \u{00B7}  {}", self.cursor + 1, entries.len(), SPOTS[self.spot % SPOTS.len()].0),
            Page::Cheats if self.spawn => "The first ones work at once  \u{00B7}  (phone) ones need unlocking".to_owned(),
            Page::Vehicles | Page::Cheats => "Game cheats, typed on your phone  \u{00B7}  must be unlocked".to_owned(),
            _ => format!("{} of {}", self.cursor + 1, entries.len()),
        };
        let on_spawn = (self.page == Page::Vehicles && direct) || self.page == Page::Group;
        let (_, ahead, right) = SPOTS[self.spot % SPOTS.len()];
        View {
            title,
            subtitle,
            rows,
            cursor: self.cursor,
            total: entries.len(),
            status: self.status.clone(),
            spot: (on_spawn && self.page != Page::Group).then_some(((ahead * 10.0) as i32, (right * 10.0) as i32)),
            grid: None,
        }
    }
}

/// Whether a status line reports a problem (drawn in amber) or not.
pub fn status_is_problem(status: &str) -> bool {
    let s = status.to_ascii_lowercase();
    s.starts_with("no ") || [" no ", "not ", "failed", "cannot", "did not", "past the", "turn off"].iter().any(|w| s.contains(w))
}

/// Indices into [`CHEATS`] of the vehicle cheats, and of the others.
fn cheat_vehicles() -> Vec<usize> {
    (0..CHEATS.len()).filter(|&i| CHEATS[i].vehicle).collect()
}

fn other_cheats() -> Vec<usize> {
    (0..CHEATS.len()).filter(|&i| !CHEATS[i].vehicle).collect()
}

/// The cheat code being pressed: its directions and when it started.
fn code_cell() -> &'static Mutex<Option<(&'static [Dir], std::time::Instant)>> {
    static CODE: Mutex<Option<(&'static [Dir], std::time::Instant)>> = Mutex::new(None);
    &CODE
}

/// The pad buttons the cheat being entered, and the test channel, hold now
/// (0 when none): the keyboard device's stand-in pad ORs them in
/// (`victory-hle` `gameinput`).
pub fn injected_buttons() -> u32 {
    let later = {
        let mut cell = later_pad().lock().unwrap_or_else(PoisonError::into_inner);
        let now = std::time::Instant::now();
        match *cell {
            Some((bits, from, until)) if now >= from && now < until => bits,
            Some((_, _, until)) if now >= until => {
                *cell = None;
                0
            }
            _ => 0,
        }
    };
    let remote = later | {
        let mut cell = remote_pad().lock().unwrap_or_else(PoisonError::into_inner);
        match *cell {
            Some((bits, until)) if std::time::Instant::now() < until => bits,
            Some(_) => {
                *cell = None;
                0
            }
            None => 0,
        }
    };
    let mut cell = code_cell().lock().unwrap_or_else(PoisonError::into_inner);
    let Some((code, started)) = *cell else { return remote };
    match code_buttons(code, started.elapsed().as_millis() as u64) {
        Some(bits) => bits | remote,
        None => {
            *cell = None;
            remote
        }
    }
}

// ---- the test channel ----

/// Sticks held by the test channel (left x, y, right x, y), until when.
fn remote_sticks() -> &'static Mutex<Option<([f32; 4], std::time::Instant)>> {
    static STICKS: Mutex<Option<([f32; 4], std::time::Instant)>> = Mutex::new(None);
    &STICKS
}

/// The sticks the test channel holds now, if any (`victory-hle` `gameinput`).
pub fn injected_sticks() -> Option<[f32; 4]> {
    let mut cell = remote_sticks().lock().unwrap_or_else(PoisonError::into_inner);
    match *cell {
        Some((sticks, until)) if std::time::Instant::now() < until => Some(sticks),
        Some(_) => {
            *cell = None;
            None
        }
        None => None,
    }
}

/// Pad buttons held by the test channel, until when.
fn remote_pad() -> &'static Mutex<Option<(u32, std::time::Instant)>> {
    static PAD: Mutex<Option<(u32, std::time::Instant)>> = Mutex::new(None);
    &PAD
}

/// A pad button's bit (GameInput's), by name.
pub fn pad_bit(name: &str) -> Option<u32> {
    Some(match name.to_ascii_lowercase().as_str() {
        "menu" | "start" => 0x1,
        "view" | "select" => 0x2,
        "a" => 0x4,
        "b" => 0x8,
        "x" => 0x10,
        "y" => 0x20,
        "up" => 0x40,
        "down" => 0x80,
        "left" => 0x100,
        "right" => 0x200,
        "lb" => 0x400,
        "rb" => 0x800,
        "ls" => 0x1000,
        "rs" => 0x2000,
        _ => return None,
    })
}

/// A line of the test channel (`VICTORY_MOD_MENU_REMOTE=<file>`; off by
/// default): what it asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Remote {
    /// `pad a+b [ms]`: hold pad buttons (default 200 ms).
    Pad(u32, u64),
    /// `key toggle|up|down|enter|right|left|back`: a key of the menu.
    Key(Key),
    /// `type <text>`: letters for the vehicle search.
    Type(String),
    /// `stick lx ly rx ry [ms]`: hold the sticks (-1 to 1; default 500 ms).
    Stick([f32; 4], u64),
    /// `spawn <model name>`: Spawn vehicle with that model.
    Spawn(String),
    /// `spot <n>`: Spawn spot `n` (index into [`SPOTS`]).
    Spot(usize),
    /// `godmode on|off`.
    Godmode(bool),
    /// `heal`.
    Heal,
    /// `cheat <id>`: one of the game's cheat functions.
    Cheat(usize),
    /// `teleport`: Teleport forward.
    Teleport,
    /// `destination`: Teleport to destination.
    Destination,
    /// `superjump on|off`, `superrun on|off`, `wallhack on|off`: the switches.
    Switch(Switch, bool),
}

/// The switches the test channel sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    SuperJump,
    SuperRun,
    Wallhack,
}

pub fn parse_remote(line: &str) -> Option<Remote> {
    let mut words = line.split_whitespace();
    let what = words.next()?.to_ascii_lowercase();
    let arg = words.next().unwrap_or("");
    Some(match what.as_str() {
        "pad" => {
            let bits = arg.split('+').map(pad_bit).collect::<Option<Vec<u32>>>()?.into_iter().fold(0, |a, b| a | b);
            Remote::Pad(bits, words.next().and_then(|ms| ms.parse().ok()).unwrap_or(200))
        }
        "stick" => {
            let mut v = [0f32; 4];
            v[0] = arg.parse().ok()?;
            for x in v.iter_mut().skip(1) {
                *x = words.next()?.parse().ok()?;
            }
            Remote::Stick(v.map(|x: f32| x.clamp(-1.0, 1.0)), words.next().and_then(|ms| ms.parse().ok()).unwrap_or(500))
        }
        "key" => Remote::Key(match arg.to_ascii_lowercase().as_str() {
            "toggle" | "f8" => Key::Toggle,
            "up" => Key::Up,
            "down" => Key::Down,
            "enter" => Key::Enter,
            "right" => Key::Right,
            "back" => Key::Back,
            "left" => Key::Left,
            _ => return None,
        }),
        "spawn" if !arg.is_empty() => Remote::Spawn(arg.to_ascii_lowercase()),
        "type" if !arg.is_empty() => Remote::Type(line.split_once(char::is_whitespace).map_or("", |(_, t)| t).trim().to_ascii_lowercase()),
        "spot" => Remote::Spot(arg.parse().ok().filter(|&n: &usize| n < SPOTS.len())?),
        "godmode" => Remote::Godmode(on_off(arg)?),
        "heal" => Remote::Heal,
        "cheat" => Remote::Cheat(arg.parse().ok()?),
        "teleport" => Remote::Teleport,
        "destination" | "waypoint" => Remote::Destination,
        "superjump" => Remote::Switch(Switch::SuperJump, on_off(arg)?),
        "superrun" => Remote::Switch(Switch::SuperRun, on_off(arg)?),
        "wallhack" => Remote::Switch(Switch::Wallhack, on_off(arg)?),
        _ => return None,
    })
}

fn on_off(arg: &str) -> Option<bool> {
    match arg {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// The test channel's file, if asked for.
fn remote_path() -> Option<&'static std::path::PathBuf> {
    static PATH: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("VICTORY_MOD_MENU_REMOTE").map(Into::into)).as_ref()
}

/// Takes the test channel's lines (emptying its file) and does them.
fn remote_step() {
    let Some(path) = remote_path() else { return };
    let Ok(text) = std::fs::read_to_string(path) else { return };
    if text.trim().is_empty() {
        return;
    }
    let _ = std::fs::write(path, "");
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let Some(command) = parse_remote(line) else {
            eprintln!("mod menu       remote: not understood: {line}");
            continue;
        };
        eprintln!("mod menu       remote: {line}");
        match command {
            Remote::Pad(bits, ms) => {
                *remote_pad().lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((bits, std::time::Instant::now() + std::time::Duration::from_millis(ms)));
            }
            Remote::Key(key) => press(key),
            Remote::Type(text) => text.chars().for_each(|c| press(Key::Char(c))),
            Remote::Stick(sticks, ms) => {
                *remote_sticks().lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((sticks, std::time::Instant::now() + std::time::Duration::from_millis(ms)));
            }
            Remote::Spawn(name) => {
                let hash = joaat(name.as_bytes());
                let mut menu = menu().lock().unwrap_or_else(PoisonError::into_inner);
                let found = menu.lists.vehicles.iter().find(|e| e.hash == hash).and_then(|e| e.id.map(|id| (id, e.label.clone())));
                match found {
                    Some((id, label)) => {
                        menu.status = format!("Spawning {label}");
                        spawn_queue().lock().unwrap_or_else(PoisonError::into_inner).push_back(id);
                    }
                    None => eprintln!("mod menu       remote: no vehicle {name} with an id in the list"),
                }
            }
            Remote::Spot(n) => {
                menu().lock().unwrap_or_else(PoisonError::into_inner).spot = n;
                SPOT.store(n, Ordering::Relaxed);
            }
            Remote::Godmode(on) => {
                menu().lock().unwrap_or_else(PoisonError::into_inner).godmode = on;
                GODMODE.store(on, Ordering::Relaxed);
            }
            Remote::Heal => push_action(Action::Heal),
            // Cheats are off in the beta (`CHEATS_OFF_WHY`).
            Remote::Cheat(id) => eprintln!("mod menu       remote: cheat {id} not run: cheats are off in this beta"),
            Remote::Teleport => {
                TELEPORTS.fetch_add(1, Ordering::Relaxed);
            }
            Remote::Destination => TO_DESTINATION.store(true, Ordering::Relaxed),
            Remote::Switch(which, on) => {
                let mut menu = menu().lock().unwrap_or_else(PoisonError::into_inner);
                match which {
                    Switch::SuperJump => menu.super_jump = on,
                    Switch::SuperRun => menu.super_run = on,
                    Switch::Wallhack => menu.wallhack = on,
                }
                SUPER_JUMP.store(menu.super_jump, Ordering::Relaxed);
                SUPER_RUN.store(menu.super_run, Ordering::Relaxed);
                WALLHACK.store(menu.wallhack, Ordering::Relaxed);
            }
        }
    }
}

fn godmode_note_cell() -> &'static Mutex<String> {
    static NOTE: Mutex<String> = Mutex::new(String::new());
    &NOTE
}

/// The godmode side's word for its line ("Searching", "Armed", "Holding").
pub fn set_godmode_note(text: &str) {
    *godmode_note_cell().lock().unwrap_or_else(PoisonError::into_inner) = text.to_owned();
}

static HEALTH_KNOWN: AtomicBool = AtomicBool::new(false);

/// Whether godmode knows where the player's health is (Heal works then).
pub fn set_health_known(known: bool) {
    HEALTH_KNOWN.store(known, Ordering::Relaxed);
}

fn health_known() -> bool {
    HEALTH_KNOWN.load(Ordering::Relaxed)
}

fn godmode_note() -> String {
    godmode_note_cell().lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Whether the menu is asked for (`VICTORY_MOD_MENU=1`), read once.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_MOD_MENU"))
}

fn menu() -> &'static Mutex<Menu> {
    static MENU: OnceLock<Mutex<Menu>> = OnceLock::new();
    MENU.get_or_init(|| Mutex::new(Menu::new(Lists::load()).with_scan(scan_enabled())))
}

/// Whether the health search's page is asked for (`VICTORY_HEALTH_SCAN=1`).
pub fn scan_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_HEALTH_SCAN"))
}

fn scan_queue() -> &'static Mutex<VecDeque<ScanStep>> {
    static QUEUE: Mutex<VecDeque<ScanStep>> = Mutex::new(VecDeque::new());
    &QUEUE
}

/// The health search's steps not taken yet, oldest first.
pub fn take_scan_steps() -> Vec<ScanStep> {
    scan_queue().lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect()
}

fn queue() -> &'static Mutex<VecDeque<Action>> {
    static QUEUE: Mutex<VecDeque<Action>> = Mutex::new(VecDeque::new());
    &QUEUE
}

/// Picks [`take_actions`] holds at most: without a natives file nothing takes
/// them (only the script commands' executor does), so the oldest go.
const QUEUE_MOST: usize = 64;

/// Heals asked for and not yet done (`victory-hle` `modules::godmode`).
/// Heal has a counter of its own: godmode used to take every pick from the
/// shared queue to find Heal among them, and the others were lost about one
/// time in seven (half the time while it held health), before the script
/// commands' executor could take them.
static HEALS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Queues a pick for [`take_actions`]; a Heal is counted for [`take_heal`] as
/// well.
fn push_action(action: Action) {
    if action == Action::Heal {
        HEALS.fetch_add(1, Ordering::Relaxed);
    }
    let mut queue = queue().lock().unwrap_or_else(PoisonError::into_inner);
    if queue.len() >= QUEUE_MOST {
        queue.pop_front();
    }
    queue.push_back(action);
}

/// Whether a Heal was asked for since the last call (`victory-hle`
/// `modules::godmode`, which heals through the health it holds).
pub fn take_heal() -> bool {
    HEALS.swap(0, Ordering::Relaxed) > 0
}

static OPEN: AtomicBool = AtomicBool::new(false);
/// The vehicle pages are open: letters, digits and space go to the search.
static TYPING: AtomicBool = AtomicBool::new(false);
/// The keys the search takes: A to Z, 0 to 9, space.
const TYPED: [u8; 37] = {
    let mut keys = [0u8; 37];
    let mut i = 0;
    while i < 26 {
        keys[i] = b'A' + i as u8;
        i += 1;
    }
    while i < 36 {
        keys[i] = b'0' + (i - 26) as u8;
        i += 1;
    }
    keys[36] = b' ';
    keys
};
static GODMODE: AtomicBool = AtomicBool::new(false);

/// Whether the title should not see virtual key `vk` now: the menu's
/// hotkey always (with the menu on), its other keys while it is open.
pub fn swallows(vk: u8) -> bool {
    if !enabled() {
        return false;
    }
    vk == VK_TOGGLE
        || (OPEN.load(Ordering::Relaxed) && matches!(vk, VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_ENTER | VK_BACK))
        || (TYPING.load(Ordering::Relaxed) && TYPED.contains(&vk))
}

/// Whether godmode is switched on in the menu.
pub fn godmode() -> bool {
    GODMODE.load(Ordering::Relaxed)
}

/// The picks not taken yet, oldest first.
pub fn take_actions() -> Vec<Action> {
    queue().lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect()
}

fn spawn_queue() -> &'static Mutex<VecDeque<u64>> {
    static QUEUE: Mutex<VecDeque<u64>> = Mutex::new(VecDeque::new());
    &QUEUE
}

/// The vehicles (64-bit model ids) Spawn vehicle asked for and not yet made,
/// oldest first (`victory-hle` `modules::spawn`, on a title thread).
pub fn take_spawns() -> Vec<u64> {
    spawn_queue().lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect()
}

fn game_cheat_queue() -> &'static Mutex<VecDeque<usize>> {
    static QUEUE: Mutex<VecDeque<usize>> = Mutex::new(VecDeque::new());
    &QUEUE
}

/// The game's cheat functions (ids) the Cheats page asked for and not yet
/// run, oldest first (`victory-hle` `modules::spawn`, on a title thread).
pub fn take_game_cheats() -> Vec<usize> {
    game_cheat_queue().lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect()
}

/// Says that the title's vehicle routine was found: Spawn vehicle then lists
/// every model of the list file that has an id.
pub fn set_spawn_ready(ready: bool) {
    if !enabled() {
        return;
    }
    menu().lock().unwrap_or_else(PoisonError::into_inner).spawn = ready;
}

/// The hashes of the menu's weapon list ("give all weapons").
pub fn weapon_hashes() -> Vec<u32> {
    if !enabled() {
        return Vec::new();
    }
    menu().lock().unwrap_or_else(PoisonError::into_inner).lists.weapons.iter().map(|e| e.hash).collect()
}

/// The script side's word for the menu's footer (its first letter is
/// shown as a capital).
pub fn set_status(text: &str) {
    if !enabled() {
        return;
    }
    menu().lock().unwrap_or_else(PoisonError::into_inner).status = pretty_status(text);
}

fn pretty_status(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Applies a key to the shared menu.
pub fn press(key: Key) {
    let mut menu = menu().lock().unwrap_or_else(PoisonError::into_inner);
    match menu.key(key) {
        Some(Action::Scan(step)) => scan_queue().lock().unwrap_or_else(PoisonError::into_inner).push_back(step),
        Some(Action::TeleportForward) => {
            menu.status = "Teleported".to_owned();
            TELEPORTS.fetch_add(1, Ordering::Relaxed);
        }
        Some(Action::TeleportDestination) => {
            menu.status = "Going to the destination".to_owned();
            TO_DESTINATION.store(true, Ordering::Relaxed);
        }
        Some(Action::GameCheat(id)) => {
            let label = DIRECT_CHEATS.iter().find(|c| c.2 == id).map_or("cheat", |c| c.0);
            menu.status = format!("{label}: done");
            game_cheat_queue().lock().unwrap_or_else(PoisonError::into_inner).push_back(id);
            tracing::info!(cheat = label, id, "mod menu: the game's cheat function asked for");
        }
        Some(Action::SpawnModel(id)) => {
            let label = menu.lists.vehicles.iter().find(|e| e.id == Some(id)).map_or_else(String::new, |e| e.label.clone());
            menu.status = format!("Spawning {label}");
            spawn_queue().lock().unwrap_or_else(PoisonError::into_inner).push_back(id);
            tracing::info!(vehicle = label, id = format_args!("{id:#018x}"), "mod menu: vehicle asked for");
        }
        Some(Action::Cheat(i)) => {
            // The menu closes; the phone opens and the code is pressed after a short pause.
            let cheat = CHEATS[i];
            menu.open = false;
            menu.status = format!("Entering cheat: {}", cheat.name);
            *code_cell().lock().unwrap_or_else(PoisonError::into_inner) = Some((cheat.code, std::time::Instant::now()));
            tracing::info!(cheat = cheat.name, "mod menu: cheat code pressed");
        }
        Some(action) => {
            tracing::info!(?action, "mod menu: asked");
            push_action(action);
        }
        None => {}
    }
    OPEN.store(menu.open, Ordering::Relaxed);
    GODMODE.store(menu.godmode, Ordering::Relaxed);
    SPOT.store(menu.spot, Ordering::Relaxed);
    GET_IN.store(menu.get_in, Ordering::Relaxed);
    TYPING.store(menu.open && menu.typing(), Ordering::Relaxed);
    WALLHACK.store(menu.wallhack, Ordering::Relaxed);
    SUPER_JUMP.store(menu.super_jump, Ordering::Relaxed);
    SUPER_RUN.store(menu.super_run, Ordering::Relaxed);
}

/// The view while the menu is open, `None` while closed or off.
pub fn shown_view() -> Option<View> {
    if !enabled() || !OPEN.load(Ordering::Relaxed) {
        return None;
    }
    Some(menu().lock().unwrap_or_else(PoisonError::into_inner).view())
}

/// Edge detection with repeat for held keys, from key states sampled every
/// few milliseconds. Pure, for tests: `step` gets which of the menu's keys
/// are down (in [`KEYS`] order) and the time in milliseconds.
#[derive(Default, Debug)]
pub struct Keys {
    down: [bool; 7],
    since: [u64; 7],
    last_repeat: [u64; 7],
}

/// A held Up or Down repeats after this long, this often.
const REPEAT_AFTER_MS: u64 = 350;
const REPEAT_EVERY_MS: u64 = 90;

pub const KEYS: [Key; 7] = [Key::Toggle, Key::Up, Key::Down, Key::Enter, Key::Right, Key::Back, Key::Left];

impl Keys {
    pub fn step(&mut self, now_down: [bool; 7], now_ms: u64) -> Vec<Key> {
        let mut out = Vec::new();
        for i in 0..KEYS.len() {
            match (self.down[i], now_down[i]) {
                (false, true) => {
                    out.push(KEYS[i]);
                    self.since[i] = now_ms;
                    self.last_repeat[i] = now_ms;
                }
                (true, true) if matches!(KEYS[i], Key::Up | Key::Down | Key::Left | Key::Right | Key::Back) => {
                    if now_ms - self.since[i] >= REPEAT_AFTER_MS && now_ms - self.last_repeat[i] >= REPEAT_EVERY_MS {
                        out.push(KEYS[i]);
                        self.last_repeat[i] = now_ms;
                    }
                }
                _ => {}
            }
            self.down[i] = now_down[i];
        }
        out
    }
}

// ---- the window's layout ----

/// The box's edges, as pairs of corners (bottom 0-3 around, top 4-7 above them).
pub const BOX_EDGES: [(usize, usize); 12] = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)];

/// Sizes in pixels for a game window `client_height` pixels high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    /// A line's height.
    pub row: i32,
    /// Text height of lines, of the title, of the footer.
    pub font: i32,
    pub title_font: i32,
    pub small_font: i32,
    pub width: i32,
    /// Space at the sides, and from the game window's corner.
    pub pad: i32,
    pub margin: i32,
    pub header: i32,
    pub footer: i32,
}

pub fn metrics(client_height: i32) -> Metrics {
    // As the loader's F1 settings menu (`crate::settings`): a little larger
    // lines, the same proportions.
    let row = (client_height / 30).clamp(25, 40);
    Metrics {
        row,
        font: row * 11 / 20,
        title_font: row * 13 / 20,
        small_font: row * 9 / 20,
        width: row * 14,
        pad: row / 2,
        margin: row,
        header: row * 2,
        footer: row * 9 / 4,
    }
}

/// The panel's height for `rows` lines.
pub fn panel_height(m: &Metrics, rows: usize) -> i32 {
    m.header + rows as i32 * m.row + m.footer
}

/// The panel's height for a view (its lines, and the map if it has one; or
/// its cards).
pub fn view_height(m: &Metrics, view: &View) -> i32 {
    if view.grid.is_some() {
        let g = grid_metrics(m);
        return m.header + g.search + GRID_ROWS as i32 * (g.card_h + g.gap) + m.footer;
    }
    panel_height(m, view.rows.len())
}

/// The panel's width for a view (wider for cards).
pub fn view_width(m: &Metrics, view: &View) -> i32 {
    if view.grid.is_some() { m.row * 16 } else { m.width }
}

/// The vehicle grid's sizes: the search box's height (with its margin), a
/// card's width and height, its picture's height, the gap between cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridMetrics {
    pub search: i32,
    pub card_w: i32,
    pub card_h: i32,
    pub picture: i32,
    pub gap: i32,
}

pub fn grid_metrics(m: &Metrics) -> GridMetrics {
    let gap = (m.pad / 2).max(4);
    let card_w = (m.row * 16 - m.pad * 2 - gap * (GRID_COLS as i32 - 1)) / GRID_COLS as i32;
    let picture = card_w * 9 / 16;
    GridMetrics { search: m.row + m.pad, card_w, card_h: picture + m.row * 2 + m.row * 3 / 4, picture, gap }
}

/// The game window, from the presenter (`set_game_window`).
static GAME_WINDOW: AtomicIsize = AtomicIsize::new(0);

/// The window the title's frames are shown in; starts the menu's thread the
/// first time (with the menu on).
#[cfg(windows)]
pub(crate) fn set_game_window(hwnd: isize) {
    GAME_WINDOW.store(hwnd, Ordering::Relaxed);
    if !enabled() {
        return;
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let started = std::thread::Builder::new().name("victory mod menu".into()).spawn(window::run);
        match started {
            Ok(_) => eprintln!("mod menu       window thread started; F8 opens the menu"),
            Err(e) => tracing::warn!(error = %e, "mod menu: its thread was not started; no menu"),
        }
    });
}

#[cfg(windows)]
mod window {
    use super::*;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    /// The see-through window over the game that shows the box where the next
    /// vehicle goes: black is the colour key (not drawn), the box's edges are
    /// bright green. It sits under the menu's panel.
    mod overlay {
        use super::*;

        /// What the overlay shows: the spawn box, the wallhack's marks.
        #[derive(Clone, Debug, PartialEq, Default)]
        pub(super) struct Scene {
            pub marker: Option<[[f32; 2]; 8]>,
            pub tags: Vec<Tag>,
        }

        static SCENE: Mutex<Option<Scene>> = Mutex::new(None);
        const KEY: COLORREF = COLORREF(0);
        const GREEN: COLORREF = rgb(40, 235, 110);
        const PERSON: COLORREF = rgb(255, 90, 80);
        const VEHICLE: COLORREF = rgb(80, 200, 255);

        pub(super) fn create() -> Option<HWND> {
            // SAFETY: a window class and a window of this thread's own.
            unsafe {
                let module = GetModuleHandleW(None).ok()?;
                let class = WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: module.into(),
                    lpszClassName: w!("victory mod marker"),
                    ..Default::default()
                };
                RegisterClassW(&class);
                let hwnd = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("victory mod marker"),
                    w!("marker"),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    None,
                    None,
                    Some(module.into()),
                    None,
                )
                .ok()?;
                let _ = SetLayeredWindowAttributes(hwnd, KEY, 255, LWA_COLORKEY);
                Some(hwnd)
            }
        }

        /// Shows, moves or hides the box; returns what is shown now.
        pub(super) fn update(
            hwnd: HWND,
            menu: HWND,
            want: Option<(RECT, Scene)>,
            shown: Option<(Scene, RECT)>,
        ) -> Option<(Scene, RECT)> {
            match want {
                None => {
                    if shown.is_some() {
                        // SAFETY: our window.
                        unsafe {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                    None
                }
                Some((area, scene)) => {
                    if shown.as_ref().is_some_and(|(c, a)| *c == scene && *a == area) {
                        return shown;
                    }
                    *SCENE.lock().unwrap_or_else(PoisonError::into_inner) = Some(scene.clone());
                    // SAFETY: our windows; the menu's panel stays above the box.
                    unsafe {
                        let moved = shown.as_ref().is_none_or(|(_, a)| *a != area);
                        if moved {
                            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), area.left, area.top, area.right - area.left, area.bottom - area.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                            let _ = SetWindowPos(menu, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                        }
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    Some((scene, area))
                }
            }
        }

        extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            match message {
                WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
                WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
                WM_ERASEBKGND => LRESULT(1),
                WM_PAINT => {
                    // SAFETY: painting our own window between BeginPaint and EndPaint.
                    unsafe {
                        let mut ps = PAINTSTRUCT::default();
                        let hdc = BeginPaint(hwnd, &mut ps);
                        let mut rect = RECT::default();
                        let _ = GetClientRect(hwnd, &mut rect);
                        let scene = SCENE.lock().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_default();
                        paint_box(hdc, &rect, &scene);
                        let _ = EndPaint(hwnd, &ps);
                    }
                    LRESULT(0)
                }
                // SAFETY: the default handling of our window's other messages.
                _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
            }
        }

        /// The box's 12 edges and the wallhack's outlines over the colour key,
        /// through a bitmap.
        unsafe fn paint_box(target: HDC, area: &RECT, scene: &Scene) {
            let corners = scene.marker;
            let (w, h) = (area.right, area.bottom);
            // SAFETY: GDI objects of ours, freed before returning.
            unsafe {
                let hdc = CreateCompatibleDC(Some(target));
                let bitmap = CreateCompatibleBitmap(target, w, h);
                let old_bitmap = SelectObject(hdc, bitmap.into());
                fill(hdc, &RECT { left: 0, top: 0, right: w, bottom: h }, KEY);
                if let Some(c) = corners {
                    let pen = CreatePen(PS_SOLID, (h / 300).max(3), GREEN);
                    let old_pen = SelectObject(hdc, pen.into());
                    let at = |i: usize| POINT { x: (c[i][0] * w as f32) as i32, y: (c[i][1] * h as f32) as i32 };
                    for (a, b) in super::super::BOX_EDGES {
                        let (pa, pb) = (at(a), at(b));
                        let _ = MoveToEx(hdc, pa.x, pa.y, None);
                        let _ = LineTo(hdc, pb.x, pb.y);
                    }
                    SelectObject(hdc, old_pen);
                    let _ = DeleteObject(pen.into());
                }
                // The wallhack: an outline around each, its distance under it.
                if !scene.tags.is_empty() {
                    let font = super::font((h / 60).max(12), true);
                    let old_font = SelectObject(hdc, font.into());
                    SetBkMode(hdc, TRANSPARENT);
                    for t in &scene.tags {
                        let colour = if t.you { GREEN } else if t.vehicle { VEHICLE } else { PERSON };
                        let pen = CreatePen(PS_SOLID, 2, colour);
                        let old_pen = SelectObject(hdc, pen.into());
                        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                        let (cx, cy) = ((t.at[0] * w as f32) as i32, (t.at[1] * h as f32) as i32);
                        let (hw, hh) = (((t.half[0] * w as f32) as i32).max(3), ((t.half[1] * h as f32) as i32).max(5));
                        if t.bones.is_empty() {
                            let _ = Rectangle(hdc, cx - hw, cy - hh, cx + hw, cy + hh);
                        }
                        for [a, b] in &t.bones {
                            let _ = MoveToEx(hdc, (a[0] * w as f32) as i32, (a[1] * h as f32) as i32, None);
                            let _ = LineTo(hdc, (b[0] * w as f32) as i32, (b[1] * h as f32) as i32);
                        }
                        SelectObject(hdc, old_brush);
                        SelectObject(hdc, old_pen);
                        let _ = DeleteObject(pen.into());
                        // Distances only for the near ones: far crowds made a band of
                        // overlapping labels along the horizon (run of 08:52).
                        if t.you || t.metres < LABEL_WITHIN {
                            let label = RECT { left: cx - 60, top: cy + hh + 2, right: cx + 60, bottom: cy + hh + 2 + (h / 50).max(14) };
                            let said = if t.you { "You".to_owned() } else { format!("{:.0} m", t.metres) };
                            super::text(hdc, &said, &label, colour, DT_CENTER);
                        }
                    }
                    SelectObject(hdc, old_font);
                    let _ = DeleteObject(font.into());
                }
                let _ = BitBlt(target, 0, 0, w, h, Some(hdc), 0, 0, SRCCOPY);
                SelectObject(hdc, old_bitmap);
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(hdc);
            }
        }
    }

    /// What the painter draws: the view and the sizes, set by the thread.
    static PAINT: Mutex<Option<(View, Metrics)>> = Mutex::new(None);

    const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
        COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
    }
    // The Neon look the user picked from four (2026-11-30): a black-violet
    // panel, magenta edges and picks, cyan for what is on and well.
    const PANEL: COLORREF = rgb(10, 8, 18);
    const HEADER: COLORREF = rgb(13, 10, 23);
    const EDGE: COLORREF = rgb(58, 29, 79);
    const ACCENT: COLORREF = rgb(255, 43, 214);
    /// The accent blended into the panel (a picked line's fill, the glow rings).
    const PICKED: COLORREF = rgb(44, 13, 45);
    const GLOW: COLORREF = rgb(120, 25, 104);
    const TEXT: COLORREF = rgb(246, 234, 255);
    const LIGHT: COLORREF = rgb(216, 198, 239);
    const MUTED: COLORREF = rgb(155, 134, 184);
    const DIM: COLORREF = rgb(91, 74, 115);
    const WARN: COLORREF = rgb(255, 190, 80);
    /// A card's picture area.
    const CARD: COLORREF = rgb(20, 15, 34);
    /// A row's highlight, a keycap, the status dot when all is well.
    const GOOD: COLORREF = rgb(43, 255, 210);

    /// The Neon look writes in capitals.
    fn caps(text: &str) -> String {
        text.to_uppercase()
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn held(vk: u8) -> bool {
        // SAFETY: a plain query.
        (unsafe { GetAsyncKeyState(i32::from(vk)) }) < 0
    }

    /// The game window when it is in front and not minimised, with its
    /// client area on the screen.
    fn game_area() -> Option<RECT> {
        let raw = GAME_WINDOW.load(Ordering::Relaxed);
        if raw == 0 {
            return None;
        }
        let game = HWND(raw as *mut _);
        // SAFETY: plain queries about a window handle (a stale one fails).
        unsafe {
            if GetForegroundWindow() != game || IsIconic(game).as_bool() {
                return None;
            }
            let mut rect = RECT::default();
            GetClientRect(game, &mut rect).ok()?;
            let mut corner = POINT { x: 0, y: 0 };
            if !ClientToScreen(game, &mut corner).as_bool() {
                return None;
            }
            Some(RECT { left: corner.x, top: corner.y, right: corner.x + rect.right, bottom: corner.y + rect.bottom })
        }
    }

    pub(super) fn run() {
        // SAFETY: a window class and a window of this thread's own.
        let hwnd = unsafe {
            let Ok(module) = GetModuleHandleW(None) else { return };
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: module.into(),
                lpszClassName: w!("VictoryModMenu"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let made = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                w!("VictoryModMenu"),
                w!("Unknown Menu"),
                WS_POPUP,
                0,
                0,
                100,
                100,
                None,
                None,
                Some(module.into()),
                None,
            );
            match made {
                Ok(hwnd) => hwnd,
                Err(e) => {
                    eprintln!("mod menu       its window was not made ({e}); no menu");
                    return;
                }
            }
        };
        // SAFETY: our window.
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 242, LWA_ALPHA);
        }
        let marker_window = overlay::create();
        let mut marker_shown: Option<(overlay::Scene, RECT)> = None;
        let start = std::time::Instant::now();
        let mut keys = Keys::default();
        let mut shown: Option<(View, RECT)> = None;
        let mut last_remote = start;
        let mut last_status = String::new();
        let mut typed_down = [false; 256];
        loop {
            if remote_path().is_some() && last_remote.elapsed() >= std::time::Duration::from_millis(250) {
                last_remote = std::time::Instant::now();
                remote_step();
                let status = menu().lock().unwrap_or_else(PoisonError::into_inner).status.clone();
                if status != last_status {
                    eprintln!("mod menu       status: {status}");
                    last_status = status;
                }
            }
            // SAFETY: this thread's own messages.
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let area = game_area();
            let down = match area {
                Some(_) => [
                    held(VK_TOGGLE),
                    held(VK_UP),
                    held(VK_DOWN),
                    held(VK_ENTER),
                    held(VK_RIGHT),
                    held(VK_BACK),
                    held(VK_LEFT),
                ],
                None => [false; 7],
            };
            for key in keys.step(down, start.elapsed().as_millis() as u64) {
                press(key);
            }
            // Letters, digits and space while the vehicle search takes them.
            if area.is_some() && TYPING.load(Ordering::Relaxed) {
                for vk in TYPED {
                    let now = held(vk);
                    if now && !typed_down[usize::from(vk)] {
                        press(Key::Char((vk as char).to_ascii_lowercase()));
                    }
                    typed_down[usize::from(vk)] = now;
                }
            }
            // The box in the game where the next vehicle goes.
            if let Some(mw) = marker_window {
                let scene = overlay::Scene {
                    marker: marker().filter(|_| OPEN.load(Ordering::Relaxed)),
                    tags: if WALLHACK.load(Ordering::Relaxed) { tags() } else { Vec::new() },
                };
                let want = area.filter(|_| scene.marker.is_some() || !scene.tags.is_empty()).map(|a| (a, scene));
                marker_shown = overlay::update(mw, hwnd, want, marker_shown);
            }
            let wanted = area.zip(shown_view());
            match (wanted, &shown) {
                (None, Some(_)) => {
                    // SAFETY: our window.
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    shown = None;
                }
                (Some((area, view)), _) => {
                    let m = metrics(area.bottom - area.top);
                    let height = view_height(&m, &view);
                    let width = view_width(&m, &view);
                    let place = RECT {
                        left: area.left + m.margin,
                        top: area.top + m.margin,
                        right: area.left + m.margin + width,
                        bottom: area.top + m.margin + height,
                    };
                    let same_place = shown.as_ref().is_some_and(|(_, r)| *r == place);
                    let same_view = shown.as_ref().is_some_and(|(v, _)| *v == view);
                    if !same_view || !same_place {
                        *PAINT.lock().unwrap_or_else(PoisonError::into_inner) = Some((view.clone(), m));
                        // SAFETY: our window.
                        unsafe {
                            if !same_place {
                                let _ = SetWindowPos(
                                    hwnd,
                                    Some(HWND_TOPMOST),
                                    place.left,
                                    place.top,
                                    place.right - place.left,
                                    place.bottom - place.top,
                                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                );
                            }
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                        shown = Some((view, place));
                    }
                }
                (None, None) => {}
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    }

    extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match message {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                // SAFETY: painting our own window between BeginPaint and EndPaint.
                unsafe {
                    let mut ps = PAINTSTRUCT::default();
                    let hdc = BeginPaint(hwnd, &mut ps);
                    let painted = PAINT.lock().unwrap_or_else(PoisonError::into_inner).clone();
                    if let Some((view, m)) = painted {
                        let mut rect = RECT::default();
                        let _ = GetClientRect(hwnd, &mut rect);
                        paint(hdc, &rect, &view, &m);
                    }
                    let _ = EndPaint(hwnd, &ps);
                }
                LRESULT(0)
            }
            // SAFETY: the default handling of our window's other messages.
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    fn font(height: i32, bold: bool) -> HFONT {
        // SAFETY: plain creation of a font.
        unsafe {
            CreateFontW(
                -height,
                0,
                0,
                0,
                if bold { 600 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Consolas"),
            )
        }
    }

    unsafe fn fill(hdc: HDC, rect: &RECT, colour: COLORREF) {
        // SAFETY: the caller's device context; the brush is ours and freed.
        unsafe {
            let brush = CreateSolidBrush(colour);
            FillRect(hdc, rect, brush);
            let _ = DeleteObject(brush.into());
        }
    }

    /// A filled rectangle with round corners, with a rim of `edge` if given.
    unsafe fn round(hdc: HDC, r: &RECT, radius: i32, inside: COLORREF, edge: Option<(COLORREF, i32)>) {
        // SAFETY: the caller's device context; the brush and pen are ours and freed.
        unsafe {
            let brush = CreateSolidBrush(inside);
            let old_brush = SelectObject(hdc, brush.into());
            let pen = edge.map(|(c, width)| CreatePen(PS_SOLID, width, c));
            let old_pen = match pen {
                Some(pen) => SelectObject(hdc, pen.into()),
                None => SelectObject(hdc, GetStockObject(NULL_PEN)),
            };
            // Without a pen the shape leaves out its right and bottom pixel.
            let grow = i32::from(edge.is_none());
            let _ = RoundRect(hdc, r.left, r.top, r.right + grow, r.bottom + grow, radius * 2, radius * 2);
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            if let Some(pen) = pen {
                let _ = DeleteObject(pen.into());
            }
            let _ = DeleteObject(brush.into());
        }
    }

    /// A filled circle in `r`.
    unsafe fn disc(hdc: HDC, r: &RECT, colour: COLORREF) {
        // SAFETY: as `round`.
        unsafe {
            let brush = CreateSolidBrush(colour);
            let old_brush = SelectObject(hdc, brush.into());
            let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
            let _ = Ellipse(hdc, r.left, r.top, r.right + 1, r.bottom + 1);
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            let _ = DeleteObject(brush.into());
        }
    }

    /// A switch `h` high whose right end is at `right`, centred on `cy`: an
    /// accent track with the knob on the right when on, a grey one when off.
    unsafe fn switch(hdc: HDC, right: i32, cy: i32, h: i32, on: bool) {
        let tw = h * 9 / 5;
        let track = RECT { left: right - tw, top: cy - h / 2, right, bottom: cy + h / 2 };
        let d = h - 6;
        let knob_x = if on { right - 3 - d } else { track.left + 3 };
        // SAFETY: the caller's device context.
        unsafe {
            round(hdc, &track, 2, PANEL, Some((if on { ACCENT } else { DIM }, 2)));
            let knob = RECT { left: knob_x + 1, top: cy - d / 2 + 1, right: knob_x + d - 1, bottom: cy - d / 2 + d - 1 };
            round(hdc, &knob, 1, if on { GOOD } else { DIM }, None);
        }
    }

    /// An icon font (Windows' own Segoe MDL2 Assets).
    fn glyph_font(height: i32) -> HFONT {
        // SAFETY: plain creation of a font.
        unsafe {
            CreateFontW(-height, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe MDL2 Assets"))
        }
    }

    /// The icon of a line, by its label (Segoe MDL2 Assets code points).
    fn row_icon(label: &str) -> Option<char> {
        Some(match label {
            "Godmode" => '\u{EA18}',
            "Spawn vehicle" => '\u{E804}',
            "Give weapon" | "Give all weapons" => '\u{E81D}',
            "Heal" => '\u{EB51}',
            "Cheats" => '\u{E945}',
            "Wallhack" => '\u{E890}',
            "Movement" => '\u{E805}',
            "Find health" => '\u{E721}',
            "Super jump" => '\u{E74A}',
            "Super run" => '\u{E805}',
            "Teleport to destination" => '\u{E707}',
            "Teleport forward" => '\u{E72A}',
            "Spawn spot" => '\u{E81A}',
            "Get in after spawning" => '\u{E8AD}',
            _ => return None,
        })
    }

    /// Key hints as keycaps along `r`: each key in a small rounded box, its
    /// word after it.
    unsafe fn keycaps(hdc: HDC, r: &RECT, keys: &[(&str, &str)], m: &Metrics, small_font: HFONT) {
        let mut x = r.left;
        let cap_h = (r.bottom - r.top).min(m.small_font * 3 / 2 + 4);
        let cy = (r.top + r.bottom) / 2;
        // SAFETY: the caller's device context and font.
        unsafe {
            SelectObject(hdc, small_font.into());
            for (key, word) in keys {
                let size = |t: &str| {
                    let mut chars = wide(t);
                    let mut box_ = RECT::default();
                    DrawTextW(hdc, &mut chars, &mut box_, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                    box_.right - box_.left
                };
                let key = &caps(key);
                let cap_w = size(key) + m.pad;
                if x + cap_w > r.right {
                    break;
                }
                let cap = RECT { left: x, top: cy - cap_h / 2, right: x + cap_w, bottom: cy - cap_h / 2 + cap_h };
                round(hdc, &cap, 0, PANEL, Some((DIM, 1)));
                text(hdc, key, &cap, LIGHT, DT_CENTER);
                x = cap.right + m.pad / 3;
                let word = &caps(word);
                let word_w = size(word);
                text(hdc, word, &RECT { left: x, top: r.top, right: x + word_w + 2, bottom: r.bottom }, MUTED, DT_LEFT);
                x += word_w + m.pad;
            }
        }
    }

    /// The vehicle grid: the search box and the cards.
    unsafe fn paint_grid(hdc: HDC, w: i32, view: &View, grid: &Grid, m: &Metrics, [row_font, bold_font, small_font]: [HFONT; 3]) {
        let g = grid_metrics(m);
        // SAFETY: the caller's device context and fonts.
        unsafe {
            // The search box: rounded, a magnifier, the text.
            let top = m.header + m.pad / 3;
            let search = RECT { left: m.pad, top, right: w - m.pad, bottom: top + m.row };
            round(hdc, &search, 0, CARD, Some((if grid.search.is_empty() { DIM } else { ACCENT }, 1)));
            let glyphs = glyph_font(m.small_font);
            SelectObject(hdc, glyphs.into());
            let lens = RECT { left: search.left + m.pad / 2, right: search.left + m.pad / 2 + m.row * 2 / 3, ..search };
            text(hdc, "\u{E721}", &lens, MUTED, DT_LEFT);
            SelectObject(hdc, row_font.into());
            let inside = RECT { left: lens.right, ..search };
            if grid.search.is_empty() {
                text(hdc, "TYPE TO SEARCH", &inside, DIM, DT_LEFT);
            } else {
                text(hdc, &format!("{}_", caps(&grid.search)), &inside, TEXT, DT_LEFT);
            }
            // The cards.
            let first = m.header + g.search;
            let radius = 4;
            for (k, card) in grid.cards.iter().enumerate() {
                let (col, row) = ((k % GRID_COLS) as i32, (k / GRID_COLS) as i32);
                let x = m.pad + col * (g.card_w + g.gap);
                let y = first + row * (g.card_h + g.gap);
                let picked = grid.picked == Some(k);
                let whole = RECT { left: x, top: y, right: x + g.card_w, bottom: y + g.card_h };
                round(hdc, &whole, radius, CARD, Some(if picked { (ACCENT, 2) } else { (EDGE, 1) }));
                if picked {
                    // A glow just inside the picked card's rim.
                    round(hdc, &RECT { left: x + 2, top: y + 2, right: x + g.card_w - 2, bottom: y + g.card_h - 2 }, radius, CARD, Some((GLOW, 1)));
                }
                let rim = if picked { 2 } else { 1 };
                let picture = RECT { left: x + rim, top: y + rim, right: x + g.card_w - rim, bottom: y + rim + g.picture };
                fill(hdc, &picture, CARD);
                if !self::picture(&card.model).is_some_and(|bmp| draw_picture(hdc, bmp, &picture)) {
                    icon(hdc, card.icon, &picture, if picked { LIGHT } else { DIM });
                }
                SelectObject(hdc, bold_font.into());
                let name = RECT { left: x + m.pad / 2, top: picture.bottom + m.pad / 4, right: x + g.card_w - m.pad / 2, bottom: picture.bottom + m.pad / 4 + m.row };
                text(hdc, &caps(&card.label), &name, TEXT, DT_LEFT);
                SelectObject(hdc, small_font.into());
                let model = RECT { top: name.bottom - m.pad / 3, bottom: name.bottom - m.pad / 3 + m.row * 3 / 4, ..name };
                text(hdc, &card.model, &model, MUTED, DT_LEFT);
                if picked {
                    // "ENTER: SPAWN" on the picked card only, a magenta tag.
                    let pill_h = m.small_font * 3 / 2 + 2;
                    let bottom = whole.bottom - m.pad / 2;
                    let pill = RECT { left: name.left, top: bottom - pill_h, right: name.right, bottom };
                    round(hdc, &pill, 0, ACCENT, None);
                    SelectObject(hdc, bold_font.into());
                    text(hdc, "ENTER: SPAWN", &pill, TEXT, DT_CENTER);
                }
            }
            let _ = DeleteObject(glyphs.into());
            let _ = view;
        }
    }

    /// A card's picture: `pictures\<model>.bmp` beside the list file (made from
    /// your own photos by `mod-menu-data\make_pictures.py`; kept out of the
    /// repository like the list), loaded the first time its card shows and
    /// kept. `None`: no such file, and the card shows the drawing of its kind.
    fn picture(model: &str) -> Option<HBITMAP> {
        use std::os::windows::ffi::OsStrExt;
        static DIR: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
        static LOADED: Mutex<Option<std::collections::HashMap<String, isize>>> = Mutex::new(None);
        let dir = DIR.get_or_init(|| Lists::path().and_then(|p| p.parent().map(|d| d.join("pictures")))).as_ref()?;
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        let raw = *loaded.get_or_insert_with(Default::default).entry(model.to_owned()).or_insert_with(|| {
            // A model name only: nothing that could reach outside the folder.
            if model.is_empty() || !model.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return 0;
            }
            let path = dir.join(format!("{model}.bmp"));
            if !path.is_file() {
                return 0;
            }
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: a file name ending in a 0.
            let bmp = unsafe { LoadImageW(None, windows::core::PCWSTR(wide.as_ptr()), IMAGE_BITMAP, 0, 0, LR_LOADFROMFILE | LR_CREATEDIBSECTION) };
            bmp.map_or(0, |h| h.0 as isize)
        });
        (raw != 0).then(|| HBITMAP(raw as *mut _))
    }

    /// Draws `bmp` filling `r`, its middle cut to `r`'s shape; false when it
    /// cannot (the caller draws the icon instead).
    unsafe fn draw_picture(hdc: HDC, bmp: HBITMAP, r: &RECT) -> bool {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return false;
        }
        // SAFETY: the caller's device context; our own bitmap, selected into a
        // device context of our own and put back before it is deleted.
        unsafe {
            let mut info = BITMAP::default();
            if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some((&raw mut info).cast())) == 0 || info.bmWidth <= 0 || info.bmHeight == 0 {
                return false;
            }
            let (bw, bh) = (info.bmWidth, info.bmHeight.abs());
            let (sw, sh) = if bw * h > bh * w { (bh * w / h, bh) } else { (bw, bw * h / w) };
            let src = CreateCompatibleDC(Some(hdc));
            let old = SelectObject(src, bmp.into());
            SetStretchBltMode(hdc, HALFTONE);
            let _ = SetBrushOrgEx(hdc, 0, 0, None);
            let drawn = StretchBlt(hdc, r.left, r.top, w, h, Some(src), (bw - sw) / 2, (bh - sh) / 2, sw, sh, SRCCOPY).as_bool();
            SelectObject(src, old);
            let _ = DeleteDC(src);
            drawn
        }
    }

    /// A plain drawing of a kind of vehicle in `r`, while the card has no
    /// picture of its own.
    unsafe fn icon(hdc: HDC, kind: Icon, r: &RECT, colour: COLORREF) {
        let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let p = |x: f32, y: f32| POINT { x: r.left + (x * w) as i32, y: r.top + (y * h) as i32 };
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| RECT { left: r.left + (x0 * w) as i32, top: r.top + (y0 * h) as i32, right: r.left + (x1 * w) as i32, bottom: r.top + (y1 * h) as i32 };
        let wheel = (h * 0.11).max(3.0) as i32;
        // SAFETY: the caller's device context; brushes and pens are ours and freed.
        unsafe {
            let brush = CreateSolidBrush(colour);
            let pen = CreatePen(PS_SOLID, (h / 24.0).max(2.0) as i32, colour);
            let old_brush = SelectObject(hdc, brush.into());
            let old_pen = SelectObject(hdc, pen.into());
            let disc = |x: f32, y: f32, rad: i32| {
                let c = p(x, y);
                let _ = Ellipse(hdc, c.x - rad, c.y - rad, c.x + rad, c.y + rad);
            };
            let ring = |x: f32, y: f32, rad: i32| {
                let c = p(x, y);
                let held = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                let _ = Ellipse(hdc, c.x - rad, c.y - rad, c.x + rad, c.y + rad);
                SelectObject(hdc, held);
            };
            match kind {
                Icon::Car => {
                    fill(hdc, &rect(0.14, 0.52, 0.86, 0.70), colour);
                    let _ = Polygon(hdc, &[p(0.30, 0.53), p(0.40, 0.34), p(0.62, 0.34), p(0.74, 0.53)]);
                    disc(0.30, 0.72, wheel);
                    disc(0.70, 0.72, wheel);
                }
                Icon::Truck => {
                    fill(hdc, &rect(0.10, 0.26, 0.60, 0.68), colour);
                    let _ = Polygon(hdc, &[p(0.63, 0.68), p(0.63, 0.36), p(0.78, 0.36), p(0.88, 0.52), p(0.88, 0.68)]);
                    disc(0.24, 0.72, wheel);
                    disc(0.46, 0.72, wheel);
                    disc(0.76, 0.72, wheel);
                }
                Icon::Bike | Icon::Bicycle => {
                    let rad = (h * 0.17) as i32;
                    ring(0.30, 0.66, rad);
                    ring(0.70, 0.66, rad);
                    let held = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                    let _ = Polygon(hdc, &[p(0.30, 0.66), p(0.46, 0.42), p(0.62, 0.42), p(0.70, 0.66), p(0.50, 0.66)]);
                    SelectObject(hdc, held);
                    if kind == Icon::Bike {
                        fill(hdc, &rect(0.40, 0.38, 0.62, 0.48), colour);
                    }
                }
                Icon::Plane => {
                    let _ = Polygon(hdc, &[p(0.10, 0.54), p(0.20, 0.48), p(0.86, 0.48), p(0.92, 0.52), p(0.86, 0.56), p(0.20, 0.58)]);
                    let _ = Polygon(hdc, &[p(0.42, 0.50), p(0.58, 0.50), p(0.48, 0.80), p(0.40, 0.80)]);
                    let _ = Polygon(hdc, &[p(0.42, 0.50), p(0.58, 0.50), p(0.48, 0.22), p(0.40, 0.22)]);
                    let _ = Polygon(hdc, &[p(0.12, 0.52), p(0.18, 0.30), p(0.24, 0.30), p(0.22, 0.50)]);
                }
                Icon::Heli => {
                    let body = rect(0.26, 0.42, 0.58, 0.70);
                    let _ = Ellipse(hdc, body.left, body.top, body.right, body.bottom);
                    fill(hdc, &rect(0.56, 0.52, 0.88, 0.58), colour);
                    fill(hdc, &rect(0.84, 0.44, 0.88, 0.58), colour);
                    fill(hdc, &rect(0.14, 0.32, 0.72, 0.36), colour);
                    fill(hdc, &rect(0.41, 0.34, 0.45, 0.44), colour);
                    fill(hdc, &rect(0.28, 0.76, 0.58, 0.79), colour);
                }
                Icon::Boat => {
                    let _ = Polygon(hdc, &[p(0.10, 0.54), p(0.90, 0.54), p(0.78, 0.74), p(0.24, 0.74)]);
                    fill(hdc, &rect(0.34, 0.40, 0.60, 0.54), colour);
                    fill(hdc, &rect(0.46, 0.26, 0.49, 0.40), colour);
                }
            }
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            let _ = DeleteObject(pen.into());
            let _ = DeleteObject(brush.into());
        }
    }

    unsafe fn text(hdc: HDC, text: &str, rect: &RECT, colour: COLORREF, format: DRAW_TEXT_FORMAT) {
        let mut chars = wide(text);
        let mut r = *rect;
        // SAFETY: the caller's device context; our buffer.
        unsafe {
            SetTextColor(hdc, colour);
            DrawTextW(hdc, &mut chars, &mut r, format | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
        }
    }

    /// Draws `view` into `target` (the whole window), through a bitmap so
    /// nothing flickers: flat and plain, as the loader's F1 settings menu.
    unsafe fn paint(target: HDC, area: &RECT, view: &View, m: &Metrics) {
        let (w, h) = (area.right, area.bottom);
        // SAFETY: GDI objects of ours, freed before returning.
        unsafe {
            let hdc = CreateCompatibleDC(Some(target));
            let bitmap = CreateCompatibleBitmap(target, w, h);
            let old_bitmap = SelectObject(hdc, bitmap.into());
            SetBkMode(hdc, TRANSPARENT);
            let row_font = font(m.font, false);
            let bold_font = font(m.font, true);
            let title_font = font(m.title_font, true);
            let small_font = font(m.small_font, false);
            let old_font = SelectObject(hdc, row_font.into());

            let glyphs = glyph_font(m.font);
            let small_glyphs = glyph_font(m.small_font);
            // The panel: a magenta rim, a glow fading inside it, the header
            // band and a magenta line under it.
            fill(hdc, &RECT { left: 0, top: 0, right: w, bottom: h }, ACCENT);
            fill(hdc, &RECT { left: 1, top: 1, right: w - 1, bottom: h - 1 }, GLOW);
            fill(hdc, &RECT { left: 2, top: 2, right: w - 2, bottom: h - 2 }, PICKED);
            fill(hdc, &RECT { left: 3, top: 3, right: w - 3, bottom: h - 3 }, PANEL);
            fill(hdc, &RECT { left: 3, top: 3, right: w - 3, bottom: m.header }, HEADER);
            fill(hdc, &RECT { left: m.pad, top: m.header - 1, right: w - m.pad, bottom: m.header }, GLOW);
            // A badge (a controller), the title, the page's line under it.
            let badge_size = m.row;
            let badge = RECT { left: m.pad, top: (m.header - badge_size) / 2 + 1, right: m.pad + badge_size, bottom: (m.header - badge_size) / 2 + 1 + badge_size };
            round(hdc, &badge, 0, PANEL, Some((ACCENT, 2)));
            SelectObject(hdc, glyphs.into());
            text(hdc, "\u{E7FC}", &badge, ACCENT, DT_CENTER);
            let words_left = badge.right + m.pad * 2 / 3;
            SelectObject(hdc, title_font.into());
            let title = RECT { left: words_left, top: 3, right: w - m.pad, bottom: m.header * 11 / 20 + 2 };
            text(hdc, &caps(&view.title), &title, TEXT, DT_LEFT);
            SelectObject(hdc, small_font.into());
            let sub = RECT { left: words_left, top: title.bottom - 2, right: w - m.pad, bottom: m.header - 4 };
            text(hdc, &caps(&view.subtitle), &sub, MUTED, DT_LEFT);
            if let Some(grid) = &view.grid {
                paint_grid(hdc, w, view, grid, m, [row_font, bold_font, small_font]);
            }

            for (i, row) in view.rows.iter().enumerate() {
                let top = m.header + i as i32 * m.row;
                let line = RECT { left: m.pad / 3, top: top + 2, right: w - m.pad / 3, bottom: top + m.row - 2 };
                if row.selected {
                    round(hdc, &line, 3, PICKED, Some((if row.enabled { ACCENT } else { DIM }, 2)));
                }
                let colour = match (row.enabled, row.selected) {
                    (false, _) => DIM,
                    (true, true) => TEXT,
                    (true, false) => LIGHT,
                };
                // The icon, then the label.
                let mut label_left = m.pad;
                if let Some(glyph) = row_icon(&row.label) {
                    SelectObject(hdc, glyphs.into());
                    let spot = RECT { left: m.pad, top, right: m.pad + m.row * 3 / 4, bottom: top + m.row };
                    let tone = match (row.enabled, row.selected) {
                        (false, _) => DIM,
                        (true, true) => ACCENT,
                        (true, false) => MUTED,
                    };
                    text(hdc, &glyph.to_string(), &spot, tone, DT_CENTER);
                    label_left = spot.right + m.pad / 2;
                }
                SelectObject(hdc, if row.selected { bold_font.into() } else { row_font.into() });
                let label = RECT { left: label_left, top, right: w - m.pad * 7, bottom: top + m.row };
                text(hdc, &caps(&row.label), &label, colour, DT_LEFT);
                // Where the label ends: notes start after it (long capitals
                // in Consolas ran into them).
                let label_end = {
                    let mut chars = wide(&caps(&row.label));
                    let mut r = RECT::default();
                    DrawTextW(hdc, &mut chars, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                    (label_left + r.right - r.left + m.pad).min(w - m.pad * 7)
                };
                // The right side: a switch, a list's chevron, a note, "Soon".
                let mid = top + m.row / 2;
                let mut right_edge = w - m.pad;
                // A note that only repeats the switch's state is not said twice.
                let repeats = ["on", "off"].iter().any(|s| row.note.eq_ignore_ascii_case(s));
                match row.kind {
                    RowKind::Toggle(on) => {
                        let sh = m.row * 9 / 20;
                        switch(hdc, right_edge, mid, sh, on);
                        right_edge -= sh * 9 / 5 + m.pad / 2;
                        if !row.note.is_empty() && !repeats {
                            SelectObject(hdc, small_font.into());
                            text(hdc, &caps(&row.note), &RECT { left: label_end, top, right: right_edge, bottom: top + m.row }, if on { ACCENT } else { MUTED }, DT_RIGHT);
                        }
                    }
                    RowKind::Submenu if row.enabled => {
                        // Wide enough for the glyph (a narrow box cut it to an ellipsis).
                        SelectObject(hdc, small_glyphs.into());
                        let chevron = RECT { left: right_edge - m.row * 2 / 3, top, right: right_edge, bottom: top + m.row };
                        text(hdc, "\u{E76C}", &chevron, if row.selected { TEXT } else { MUTED }, DT_RIGHT);
                        right_edge = chevron.left - m.pad / 3;
                        if !row.note.is_empty() {
                            SelectObject(hdc, small_font.into());
                            text(hdc, &caps(&row.note), &RECT { left: label_end, top, right: right_edge, bottom: top + m.row }, MUTED, DT_RIGHT);
                        }
                    }
                    _ if !row.enabled => {
                        // A small "Soon" tag.
                        SelectObject(hdc, small_font.into());
                        let tag_h = m.small_font * 3 / 2;
                        let tag = RECT { left: right_edge - m.small_font * 3, top: mid - tag_h / 2, right: right_edge, bottom: mid - tag_h / 2 + tag_h };
                        round(hdc, &tag, 0, PANEL, Some((DIM, 1)));
                        text(hdc, "SOON", &tag, DIM, DT_CENTER);
                    }
                    _ if !row.note.is_empty() => {
                        SelectObject(hdc, small_font.into());
                        text(hdc, &caps(&row.note), &RECT { left: label_end, top, right: right_edge, bottom: top + m.row }, MUTED, DT_RIGHT);
                    }
                    _ => {}
                }
            }

            // Footer: a rule, the status with its dot, the keys as keycaps.
            let foot = if view.grid.is_some() {
                let g = grid_metrics(m);
                m.header + g.search + GRID_ROWS as i32 * (g.card_h + g.gap) - g.gap
            } else {
                m.header + view.rows.len() as i32 * m.row
            };
            fill(hdc, &RECT { left: m.pad, top: foot + m.row / 4, right: w - m.pad, bottom: foot + m.row / 4 + 1 }, EDGE);
            let status_line = RECT { left: m.pad, top: foot + m.row / 3, right: w - m.pad, bottom: foot + m.row * 4 / 3 };
            if !view.status.is_empty() {
                let problem = status_is_problem(&view.status);
                let d = m.small_font * 2 / 3;
                let cy = (status_line.top + status_line.bottom) / 2;
                disc(hdc, &RECT { left: m.pad, top: cy - d / 2, right: m.pad + d, bottom: cy - d / 2 + d }, if problem { WARN } else { GOOD });
                SelectObject(hdc, small_font.into());
                text(hdc, &caps(&view.status), &RECT { left: m.pad + d + m.pad / 2, ..status_line }, if problem { WARN } else { LIGHT }, DT_LEFT);
            }
            let keys_line = RECT { left: m.pad, top: status_line.bottom, right: w - m.pad, bottom: status_line.bottom + m.row * 3 / 4 };
            let keys: &[(&str, &str)] = if view.grid.is_some() {
                &[("\u{2190}\u{2191}\u{2192}\u{2193}", "Move"), ("Enter", "Spawn"), ("Bksp", "Back"), ("A-Z", "Search")]
            } else {
                &[("\u{2191}\u{2193}", "Move"), ("Enter", "Select"), ("\u{2190}", "Back"), ("F8", "Close")]
            };
            keycaps(hdc, &keys_line, keys, m, small_font);
            let _ = DeleteObject(glyphs.into());
            let _ = DeleteObject(small_glyphs.into());

            let _ = BitBlt(target, 0, 0, w, h, Some(hdc), 0, 0, SRCCOPY);
            SelectObject(hdc, old_font);
            for f in [row_font, bold_font, title_font, small_font] {
                let _ = DeleteObject(f.into());
            }
            SelectObject(hdc, old_bitmap);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(hdc);
        }
    }

    /// Paints `view` for a game window `client_height` high into a 32-bit
    /// BMP file: the menu as it looks, without the game (a preview).
    #[cfg(test)]
    pub(super) fn preview(view: &View, client_height: i32, path: &std::path::Path) -> std::io::Result<()> {
        let m = metrics(client_height);
        let (w, h) = (view_width(&m, view), view_height(&m, view));
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        // SAFETY: GDI objects of ours, freed before returning; `pixels` has room.
        unsafe {
            let screen = GetDC(None);
            let target = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(target, bitmap.into());
            paint(target, &RECT { left: 0, top: 0, right: w, bottom: h }, view, &m);
            SelectObject(target, old);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            GetDIBits(target, bitmap, 0, h as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(target);
            ReleaseDC(None, screen);
        }
        let mut file = Vec::with_capacity(54 + pixels.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&54u32.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&w.to_le_bytes());
        file.extend_from_slice(&(-h).to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&32u16.to_le_bytes());
        file.extend_from_slice(&[0; 24]);
        file.extend_from_slice(&pixels);
        std::fs::write(path, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Heal is counted for godmode apart from the shared queue, and the
    /// queue holds at most [`QUEUE_MOST`] picks when nobody takes them.
    #[test]
    fn heal_has_its_own_counter_and_the_queue_is_bounded() {
        push_action(Action::Heal);
        assert!(take_heal(), "the heal is there for godmode");
        assert!(!take_heal(), "and taken once");
        for _ in 0..QUEUE_MOST + 10 {
            push_action(Action::GiveAllWeapons);
        }
        assert!(queue().lock().unwrap_or_else(PoisonError::into_inner).len() <= QUEUE_MOST);
    }

    #[test]
    fn joaat_matches_known_hashes() {
        // Published values of the engine's hash: "adder" and a weapon, and
        // the player model the Freinds loader measured in this title.
        assert_eq!(joaat(b"adder"), 0xB779_A091);
        assert_eq!(joaat(b"weapon_pistol"), 0x1B06_D571);
        assert_eq!(joaat(b"player_story000_00"), 0xE472_B687);
        assert_eq!(joaat(b"ADDER"), joaat(b"adder"));
    }

    #[test]
    fn entries_take_names_or_hashes_and_show_them_plainly() {
        assert_eq!(Entry::parse("0x1B06D571").unwrap().hash, 0x1B06_D571);
        let adder = Entry::parse(" adder ").unwrap();
        assert_eq!((adder.hash, adder.label.as_str()), (joaat(b"adder"), "Adder"));
        assert_eq!(Entry::parse("weapon_pump_shotgun").unwrap().label, "Pump shotgun");
        assert_eq!(pretty("WEAPON_RPG"), "RPG");
        assert_eq!(pretty("weapon_"), "Weapon");
        assert!(Entry::parse("  ").is_none());
        assert!(Entry::parse("0xZZ").is_none());
    }

    #[test]
    fn a_list_file_replaces_only_the_kinds_it_names() {
        let lists = Lists::parse("# mine\nvehicle sanchez\nvehicle 0x12345678 # by hash\nnonsense line\n");
        assert_eq!(lists.vehicles.len(), 2);
        assert_eq!(lists.vehicles[1].hash, 0x1234_5678);
        assert_eq!(lists.weapons, Lists::built_in().weapons);
    }

    #[test]
    fn keys_drive_the_menu() {
        let mut m = Menu::new(Lists::built_in());
        assert_eq!(m.key(Key::Enter), None, "closed: nothing");
        m.key(Key::Toggle);
        assert!(m.open);
        assert_eq!(m.key(Key::Right), None, "Right does not flip a switch");
        assert_eq!(m.key(Key::Enter), Some(Action::Godmode(true)));
        assert_eq!(m.key(Key::Enter), Some(Action::Godmode(false)));
        m.cursor = 4; // Heal
        assert_eq!(m.key(Key::Right), None, "Right does not pick an action of the main page");
        assert_eq!(m.key(Key::Enter), Some(Action::Heal));
        // What does nothing yet says so and opens nothing.
        for line in [2usize, 3] {
            m.cursor = line;
            m.status.clear();
            assert_eq!(m.key(Key::Enter), None);
            assert_eq!(m.key(Key::Right), None);
            assert_eq!(m.status, NOT_YET_WHY);
            assert_eq!(m.view().title, "Unknown Menu", "no list opened");
        }
        m.cursor = 0;
        m.key(Key::Back);
        assert!(!m.open, "back on the main page closes");
    }

    #[test]
    fn the_view_shows_notes_greyed_lines_and_scrolls() {
        let names: String = (0..30).map(|i| format!("vehicle car{i}\n")).collect();
        let mut m = Menu::new(Lists::parse(&names));
        m.key(Key::Toggle);
        let v = m.view_with("Armed");
        assert_eq!((v.title.as_str(), v.subtitle.contains("F8")), ("Unknown Menu", true));
        assert_eq!(
            v.rows[0],
            Row { label: "Godmode".to_owned(), kind: RowKind::Toggle(false), selected: true, note: "Armed".to_owned(), enabled: true }
        );
        for i in [2, 3, CHEATS_LINE] {
            assert!(!v.rows[i].enabled, "line {i} does nothing yet");
            assert_eq!(v.rows[i].note, "Not yet");
        }
        assert!(v.rows[1].enabled && v.rows[4].enabled && v.rows[6].enabled);
        assert_eq!((v.rows[1].kind, v.rows[5].label.as_str()), (RowKind::Submenu, "Cheats"));
        m.key(Key::Enter);
        assert_eq!(m.view_with("").rows[0].kind, RowKind::Toggle(true));
        // A long list page scrolls.
        m.page = Page::Weapons;
        m.lists = Lists::parse(&(0..30).map(|i| format!("weapon gun{i}\n")).collect::<String>());
        m.cursor = 20;
        let v = m.view_with("");
        assert_eq!(v.rows.len(), VISIBLE);
        assert_eq!((v.cursor, v.total, v.subtitle.as_str()), (20, 30, "21 of 30"));
        let picked: Vec<_> = v.rows.iter().filter(|r| r.selected).collect();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].label, "Gun20");
        assert!(v.rows.iter().all(|r| r.enabled && r.note.is_empty()));
    }

    #[test]
    fn cheats_close_the_menu_and_press_their_code() {
        let mut m = Menu::new(Lists::built_in());
        m.key(Key::Toggle);
        m.key(Key::Down); // Spawn vehicle
        assert_eq!(m.key(Key::Right), None);
        let v = m.view_with("");
        assert_eq!(v.title, "Spawn vehicle");
        assert_eq!(v.rows.len(), 3);
        assert_eq!((v.rows[0].label.as_str(), v.rows[0].note.as_str()), ("Maibatsu Boomazoom", "Spawns a Boomazoom"));
        // The first cheat warns that saving goes off, and needs a second Enter.
        assert_eq!(m.key(Key::Enter), None);
        assert_eq!(m.status, CHEAT_WARNING);
        assert!(status_is_problem(&m.status));
        m.key(Key::Down);
        assert_eq!(m.key(Key::Enter), None, "another line is warned about anew");
        m.key(Key::Up);
        assert_eq!(m.key(Key::Enter), None);
        assert_eq!(m.key(Key::Enter), Some(Action::Cheat(0)));
        // After that, one Enter does.
        m.key(Key::Down);
        assert_eq!(m.key(Key::Enter), Some(Action::Cheat(1)));
        // In the beta the main page's Cheats line does not open: it says why.
        m.page = Page::Main;
        m.cursor = CHEATS_LINE;
        assert_eq!(m.key(Key::Enter), None);
        assert!(matches!(m.page, Page::Main));
        assert_eq!(m.status, CHEATS_OFF_WHY);
        assert!(!m.view_with("").rows[CHEATS_LINE].enabled, "greyed out");
        // The page itself is kept for when they work.
        m.page = Page::Cheats;
        m.cursor = 0;
        let v = m.view_with("");
        assert_eq!(v.title, "Cheats");
        assert_eq!(v.rows[0].label, "$250,000");
        assert!(CHEATS.iter().all(|c| !c.code.is_empty() && c.code.len() <= 10));
        assert_eq!(CHEATS.iter().filter(|c| c.vehicle).count(), 3);
    }

    #[test]
    fn spawn_vehicle_lists_every_model_with_an_id_once_the_routine_is_found() {
        let text = "vehicle bulldozer 0xdb4399e43a1c19de\nvehicle adder\nvehicle sanchez 0x10D323D555AC74DB\nvehicle bad 0xzz\nvehicle airbus 0x1 Airport Bus\n";
        let lists = Lists::parse(text);
        assert_eq!((lists.vehicles[3].label.as_str(), lists.vehicles[3].id), ("Airport Bus", Some(1)), "the game's name");
        let text = &text[..text.find("vehicle airbus").unwrap_or(text.len())];
        let lists = Lists::parse(text);
        assert_eq!(lists.vehicles.len(), 3, "a bad id drops the line");
        assert_eq!(lists.vehicles[0].id, Some(0xdb43_99e4_3a1c_19de));
        assert_eq!(lists.vehicles[1].id, None);
        // Without the routine: the cheat cars.
        let mut m = Menu::new(lists.clone());
        m.key(Key::Toggle);
        m.key(Key::Down);
        m.key(Key::Enter);
        assert_eq!(m.view_with("").rows[0].label, "Maibatsu Boomazoom");
        // With it: the models with an id, picked at once.
        let mut m = Menu::new(lists).with_spawn(true);
        m.key(Key::Toggle);
        m.key(Key::Down);
        m.key(Key::Enter);
        let v = m.view_with("");
        assert_eq!(v.rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Spawn spot", "Get in after spawning", "Bulldozer", "Sanchez"]);
        assert_eq!((v.rows[0].note.as_str(), v.rows[1].kind, v.rows[2].note.as_str()), ("In front, 5 m", RowKind::Toggle(true), ""));
        assert_eq!(v.spot, Some((50, 0)), "the map shows where it goes");
        // Enter on "Spawn spot" steps through the places.
        assert_eq!(m.key(Key::Enter), None);
        assert_eq!(m.view_with("").spot, Some((100, 0)));
        m.key(Key::Enter);
        assert_eq!((m.view_with("").rows[0].note.as_str(), m.view_with("").spot), ("On your right", Some((0, 40))));
        // Enter on "Get in" flips it.
        m.key(Key::Down);
        assert_eq!(m.key(Key::Enter), None);
        assert!(!m.get_in);
        assert_eq!(m.view_with("").rows[1].kind, RowKind::Toggle(false));
        m.key(Key::Down);
        m.key(Key::Down);
        assert_eq!(m.key(Key::Enter), Some(Action::SpawnModel(0x10D3_23D5_55AC_74DB)));
        // A list without ids keeps the cheat cars even with the routine.
        let mut m = Menu::new(Lists::built_in()).with_spawn(true);
        m.key(Key::Toggle);
        m.key(Key::Down);
        m.key(Key::Enter);
        assert_eq!(m.view_with("").rows.len(), 3);
        assert_eq!(m.view_with("").spot, None, "no map for the cheat cars");
    }

    #[test]
    fn the_grid_moves_by_card_and_by_row_and_searches() {
        let text: String = (0..8).map(|i| format!("vehicle car{i} 0x{:x} Car {i}\n", i + 1)).collect();
        let text = format!("section Sports\n{text}section Boats\nvehicle dinghy 0x99 Dinghy\n");
        let mut m = Menu::new(Lists::parse(&text)).with_spawn(true);
        m.key(Key::Toggle);
        m.key(Key::Down);
        m.key(Key::Enter);
        m.cursor = VEHICLE_SETTINGS;
        m.key(Key::Enter);
        assert_eq!(m.view_with("").title, "Sports (8)");
        m.key(Key::Right);
        m.key(Key::Right);
        m.key(Key::Right);
        assert_eq!(m.cursor, 2, "the row ends at the third card");
        m.key(Key::Down);
        m.key(Key::Down);
        assert_eq!(m.cursor, 7, "down stops at the last card");
        m.key(Key::Left);
        m.key(Key::Up);
        assert_eq!(m.cursor, 3);
        assert_eq!(m.key(Key::Enter), Some(Action::SpawnModel(4)));
        // Cards shown from one row above the picked one.
        let v = m.view_with("");
        assert_eq!((v.grid.as_ref().map(|g| g.cards.len()), v.grid.as_ref().and_then(|g| g.picked)), (Some(8), Some(3)));
        // Typing searches every vehicle; Backspace takes letters off, then goes back.
        m.key(Key::Char('d'));
        m.key(Key::Char('i'));
        let v = m.view_with("");
        assert_eq!((v.title.as_str(), v.grid.as_ref().map(|g| g.cards[0].label.clone())), ("Search (1)", Some("Dinghy".to_owned())));
        m.key(Key::Back);
        m.key(Key::Back);
        assert_eq!(m.view_with("").title, "Sports (8)");
        m.key(Key::Back);
        assert_eq!(m.view_with("").title, "Spawn vehicle");
        // Typing on Spawn vehicle's page starts a search; emptying it comes back.
        m.key(Key::Char('c'));
        assert_eq!(m.view_with("").title, "Search (8)");
        assert!(m.typing());
        m.key(Key::Back);
        assert_eq!(m.view_with("").title, "Spawn vehicle");
        // Left is back on the other pages.
        m.key(Key::Left);
        assert_eq!(m.view_with("").title, "Unknown Menu");
        assert!(!m.typing());
    }

    #[test]
    fn spawn_vehicle_has_sections_and_each_lists_its_vehicles() {
        let text = "section Super\nvehicle cheetah2 0x1 '95 Cheetah\nvehicle zorrusso 0x2\nsection Boats\nvehicle dinghy 0x3 Dinghy\n";
        let mut m = Menu::new(Lists::parse(text)).with_spawn(true);
        m.key(Key::Toggle);
        m.key(Key::Down);
        m.key(Key::Enter);
        let v = m.view_with("");
        assert_eq!(v.rows.iter().map(|r| (r.label.as_str(), r.note.as_str())).collect::<Vec<_>>(), [
            ("Spawn spot", "In front, 5 m"),
            ("Get in after spawning", ""),
            ("Super", "2"),
            ("Boats", "1")
        ]);
        assert_eq!(v.rows[2].kind, RowKind::Submenu);
        m.key(Key::Down);
        m.key(Key::Down);
        m.key(Key::Down);
        assert_eq!(m.key(Key::Enter), None, "a section opens");
        let v = m.view_with("");
        let grid = v.grid.clone().expect("cards");
        assert_eq!((v.title.as_str(), grid.cards[0].label.as_str(), grid.cards[0].model.as_str()), ("Boats (1)", "Dinghy", "dinghy"));
        assert_eq!((grid.cards[0].icon, grid.picked), (Icon::Boat, Some(0)));
        assert_eq!(m.key(Key::Enter), Some(Action::SpawnModel(3)));
        // Back to the sections, on the one left.
        m.key(Key::Back);
        let v = m.view_with("");
        assert_eq!((v.title.as_str(), v.cursor), ("Spawn vehicle", 3));
        m.key(Key::Back);
        assert_eq!(m.view_with("").title, "Unknown Menu");
    }

    #[test]
    fn the_test_channel_reads_its_lines() {
        assert_eq!(parse_remote("pad a"), Some(Remote::Pad(0x4, 200)));
        assert_eq!(parse_remote("pad lb+rb+up 900"), Some(Remote::Pad(0x400 | 0x800 | 0x40, 900)));
        assert_eq!(parse_remote("pad z"), None);
        assert_eq!(parse_remote("key F8"), Some(Remote::Key(Key::Toggle)));
        assert_eq!(parse_remote("key left"), Some(Remote::Key(Key::Left)));
        assert_eq!(parse_remote("type Sea Sparrow"), Some(Remote::Type("sea sparrow".to_owned())));
        assert_eq!(parse_remote("stick 0 1 -0.5 0"), Some(Remote::Stick([0.0, 1.0, -0.5, 0.0], 500)));
        assert_eq!(parse_remote("stick 0 3 0 0 900"), Some(Remote::Stick([0.0, 1.0, 0.0, 0.0], 900)), "clamped");
        assert_eq!(parse_remote("stick 0 1"), None);
        assert_eq!(parse_remote("spawn Bulldozer"), Some(Remote::Spawn("bulldozer".to_owned())));
        assert_eq!(parse_remote("spot 4"), Some(Remote::Spot(4)));
        assert_eq!(parse_remote("spot 9"), None);
        assert_eq!(parse_remote("godmode on"), Some(Remote::Godmode(true)));
        assert_eq!(parse_remote("cheat 6"), Some(Remote::Cheat(6)));
        assert_eq!(parse_remote("teleport"), Some(Remote::Teleport));
        assert_eq!(parse_remote("waypoint"), Some(Remote::Destination));
        assert_eq!(parse_remote("superrun on"), Some(Remote::Switch(Switch::SuperRun, true)));
        assert_eq!(parse_remote("wallhack off"), Some(Remote::Switch(Switch::Wallhack, false)));
        assert_eq!(parse_remote("superjump maybe"), None);
        assert_eq!(parse_remote("dance"), None);
    }

    #[test]
    fn a_code_is_pressed_slowly_after_a_pause() {
        let code = [Dir::Left, Dir::Up];
        assert_eq!(code_buttons(&code, 0), Some(0), "pause after the menu closes");
        assert_eq!(code_buttons(&code, LEAD_MS), Some(PHONE), "up opens the phone");
        assert_eq!(code_buttons(&code, LEAD_MS + PRESS_MS), Some(0), "the phone comes up");
        let held = LEAD_MS + PRESS_MS + PHONE_MS;
        assert_eq!(code_buttons(&code, held), Some(HOLD), "LB and RB held first");
        let first = held + HOLD_MS;
        assert_eq!(code_buttons(&code, first), Some(HOLD | Dir::Left as u32));
        assert_eq!(code_buttons(&code, first + PRESS_MS - 1), Some(HOLD | 0x100));
        assert_eq!(code_buttons(&code, first + PRESS_MS), Some(HOLD), "released between presses");
        assert_eq!(code_buttons(&code, first + PRESS_MS + GAP_MS), Some(HOLD | Dir::Up as u32));
        let after = first + 2 * (PRESS_MS + GAP_MS);
        assert_eq!(code_buttons(&code, after), Some(HOLD), "still held a moment after");
        assert_eq!(code_buttons(&code, after + HOLD_MS), None, "done");
        assert_eq!(HOLD, 0x400 | 0x800, "GameInput's LB and RB");
        // The pad's D-pad bits as the title reads them.
        assert_eq!((Dir::Up as u32, Dir::Down as u32, Dir::Left as u32, Dir::Right as u32), (0x40, 0x80, 0x100, 0x200));
    }

    #[test]
    fn the_health_page_is_there_only_when_asked_for() {
        let mut m = Menu::new(Lists::built_in());
        m.key(Key::Toggle);
        assert_eq!(m.view().rows.len(), 8);
        let mut m = Menu::new(Lists::built_in()).with_scan(true);
        m.key(Key::Toggle);
        let v = m.view();
        assert_eq!(v.rows.len(), 9);
        assert_eq!((v.rows[8].label.as_str(), v.rows[8].kind), ("Find health", RowKind::Submenu));
        m.key(Key::Up); // to Find health
        assert_eq!(m.key(Key::Right), None);
        assert_eq!(m.view().title, "Find health");
        assert_eq!(m.key(Key::Enter), Some(Action::Scan(ScanStep::Start)));
        m.key(Key::Down);
        assert_eq!(m.key(Key::Enter), Some(Action::Scan(ScanStep::Lost)));
        m.key(Key::Up);
        m.key(Key::Up); // wraps to Save
        assert_eq!(m.key(Key::Right), Some(Action::Scan(ScanStep::Save)));
        m.key(Key::Back);
        assert_eq!((m.view().title.as_str(), m.cursor), ("Unknown Menu", 8));
    }

    #[test]
    fn the_movement_page_has_two_switches_and_two_teleports() {
        let mut m = Menu::new(Lists::built_in());
        m.key(Key::Toggle);
        m.cursor = MOVEMENT_LINE;
        m.key(Key::Enter);
        let v = m.view();
        assert_eq!(v.title, "Movement");
        assert_eq!(
            v.rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [RowKind::Toggle(false), RowKind::Toggle(false), RowKind::Action, RowKind::Action]
        );
        m.key(Key::Enter);
        assert!(m.super_jump);
        m.key(Key::Down);
        m.key(Key::Enter);
        assert!(m.super_run);
        m.key(Key::Down);
        assert_eq!(m.key(Key::Enter), Some(Action::TeleportDestination));
        m.key(Key::Down);
        assert_eq!(m.key(Key::Enter), Some(Action::TeleportForward));
        assert_eq!(m.view().rows[3].note, "15 m where you look");
    }

    #[test]
    fn the_wallhack_is_a_switch_on_the_main_page() {
        let mut m = Menu::new(Lists::built_in());
        m.key(Key::Toggle);
        m.cursor = WALLHACK_LINE;
        assert_eq!(m.view().rows[WALLHACK_LINE].kind, RowKind::Toggle(false));
        assert_eq!(m.key(Key::Right), None, "Right does not flip it");
        assert!(!m.wallhack);
        assert_eq!(m.key(Key::Enter), None);
        assert!(m.wallhack);
        assert_eq!((m.view().rows[WALLHACK_LINE].kind, m.status.as_str()), (RowKind::Toggle(true), "Wallhack on"));
    }

    #[test]
    fn held_arrows_repeat_and_other_keys_do_not() {
        let mut k = Keys::default();
        let down = [false, false, true, true, false, false, false];
        assert_eq!(k.step(down, 0), vec![Key::Down, Key::Enter]);
        assert_eq!(k.step(down, 100), vec![]);
        assert_eq!(k.step(down, 400), vec![Key::Down]);
        assert_eq!(k.step(down, 450), vec![]);
        assert_eq!(k.step(down, 500), vec![Key::Down]);
        assert_eq!(k.step([false; 7], 600), vec![]);
        assert_eq!(k.step([true, false, false, false, false, false, false], 700), vec![Key::Toggle]);
        // A tap shorter than a game frame (two 8 ms samples) still counts.
        assert_eq!(k.step([false, true, false, false, false, false, false], 708), vec![Key::Up]);
        assert_eq!(k.step([false; 7], 716), vec![]);
    }

    #[test]
    fn statuses_that_report_a_problem_are_told_apart() {
        for bad in [
            "No natives file: see docs/mod-menu.md",
            "Godmode: no invincibility command bound",
            "Request_model not bound",
            "Create_vehicle failed",
            "Model 00000001 did not load",
            "Hook command cannot be wrapped",
            "Natives file: offsets past the image",
        ] {
            assert!(status_is_problem(bad), "{bad}");
        }
        for good in ["Godmode on", "Vehicle spawned", "3 weapons given", "Healed", "12 commands bound"] {
            assert!(!status_is_problem(good), "{good}");
        }
    }

    /// `VICTORY_MOD_MENU_PREVIEW=<folder>`: writes pictures of the menu's
    /// pages there (`cargo test -p victory-gpu --lib modmenu -- --ignored`).
    #[cfg(windows)]
    #[test]
    #[ignore = "writes pictures; needs VICTORY_MOD_MENU_PREVIEW"]
    fn preview_pictures() {
        let dir = std::path::PathBuf::from(std::env::var_os("VICTORY_MOD_MENU_PREVIEW").expect("VICTORY_MOD_MENU_PREVIEW"));
        let mut m = Menu::new(Lists::built_in());
        m.key(Key::Toggle);
        window::preview(&m.view_with("Off"), 1080, &dir.join("main.bmp")).unwrap();
        m.key(Key::Enter);
        m.status = "Godmode on (1 health block held)".to_owned();
        window::preview(&m.view_with("Holding"), 1080, &dir.join("godmode.bmp")).unwrap();
        m.cursor = 2;
        m.key(Key::Enter);
        window::preview(&m.view_with("Holding"), 1080, &dir.join("not-yet.bmp")).unwrap();
        // Spawn vehicle with a list of models with ids.
        let text: String = ["airbus", "bulldozer", "buffalo", "dinghy", "dominator", "faggio", "infernus2", "maverick", "sanchez", "speedo", "taco", "vectre"]
            .iter()
            .enumerate()
            .map(|(i, n)| format!("vehicle {n} 0x{:016x}\n", i + 1))
            .collect();
        let text = ["Super", "Sports", "Coupes", "Muscle & Classics", "SUVs", "Motorcycles", "Planes", "Helicopters", "Boats"]
            .iter()
            .enumerate()
            .map(|(s, name)| format!("section {name}\n") + &text.lines().skip(s).take(3 + s % 2).map(|l| format!("{l}\n")).collect::<String>())
            .collect::<String>();
        let mut m = Menu::new(Lists::parse(&text)).with_spawn(true);
        m.key(Key::Toggle);
        m.key(Key::Down);
        m.key(Key::Enter);
        window::preview(&m.view_with(""), 1080, &dir.join("sections.bmp")).unwrap();
        m.key(Key::Enter);
        m.key(Key::Down);
        m.key(Key::Enter);
        m.key(Key::Down);
        window::preview(&m.view_with(""), 1080, &dir.join("spawn.bmp")).unwrap();
        m.key(Key::Back);
        m.cursor = 0;
        m.key(Key::Enter);
        m.key(Key::Enter);
        m.key(Key::Enter);
        m.cursor = 1;
        m.key(Key::Enter);
        window::preview(&m.view_with(""), 1080, &dir.join("spawn-behind.bmp")).unwrap();
        // The cards: a section, and a search over icons of every kind.
        let list = "section Super\nvehicle cheetah2 0x1 '95 Cheetah\nvehicle infernus2 0x2 '96 Infernus\nvehicle emerus 0x3 Emerus\n\
                    vehicle furia 0x4\nvehicle thrax 0x5 Thrax\nvehicle zorrusso 0x6\nvehicle wymankitcar 0x7 Kit Car\n\
                    section Motorcycles\nvehicle sanchez 0x8 Sanchez\nsection Planes\nvehicle dodo 0x9 Dodo\n\
                    section Helicopters\nvehicle buzzard 0xa Buzzard\nsection Boats\nvehicle dinghy 0xb Dinghy\n\
                    section Trucks\nvehicle hauler 0xc Hauler\nsection Bicycles & Scooters\nvehicle bmx 0xd BMX\n";
        let mut m = Menu::new(Lists::parse(list)).with_spawn(true);
        m.key(Key::Toggle);
        m.key(Key::Down);
        m.key(Key::Enter);
        m.cursor = VEHICLE_SETTINGS;
        m.key(Key::Enter);
        m.key(Key::Right);
        window::preview(&m.view_with(""), 1080, &dir.join("grid.bmp")).unwrap();
        m.key(Key::Back);
        m.key(Key::Char('a'));
        window::preview(&m.view_with(""), 1080, &dir.join("search.bmp")).unwrap();
        // Movement (a switch on) and Cheats.
        let mut m = Menu::new(Lists::built_in()).with_spawn(true);
        m.key(Key::Toggle);
        m.cursor = MOVEMENT_LINE;
        m.key(Key::Enter);
        m.super_run = true;
        m.cursor = 2;
        window::preview(&m.view_with(""), 1080, &dir.join("movement.bmp")).unwrap();
        m.key(Key::Back);
        m.cursor = CHEATS_LINE;
        m.key(Key::Enter);
        window::preview(&m.view_with(""), 1080, &dir.join("cheats-off.bmp")).unwrap();
    }

    #[test]
    fn the_panel_fits_small_and_large_windows() {
        for height in [540, 720, 1080, 1440, 2160] {
            let m = metrics(height);
            let tallest = panel_height(&m, VISIBLE);
            assert!(m.margin + tallest <= height, "{height}: {tallest}");
            assert!(m.font >= 13 && m.small_font >= 11, "{height}: text readable");
            assert!(m.width >= m.row * 10);
        }
        assert_eq!(metrics(1080).row, 36);
    }
}
