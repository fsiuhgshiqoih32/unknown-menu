//! The mod menu's script side (`VICTORY_MOD_MENU=1`; `docs/mod-menu.md`):
//! what the menu (`victory_gpu::modmenu`) asks for is done by calling the
//! title's own script commands ("natives") on the title's own script thread.
//!
//! Which function of the executable is which command is not known from the
//! executable alone (the doc says what was searched and why it is open), so
//! it is given in a file, `VICTORY_MOD_MENU_NATIVES=<path>`: one line per
//! command, `<name> <rva>` (hex, `0x` optional; `#` starts a comment), with
//! the names of [`Native`]. One of them, `hook`, names a command the title's
//! scripts call every frame: its first bytes are replaced by a jump to a
//! thunk that runs [`tick`] and then the command as before, so everything
//! here runs on a script thread, inside a script command, as the title's
//! own scripts would. Nothing is patched without a `hook` line.
//!
//! The call convention is RAGE's: a handler takes one pointer to a call
//! context (return slots at +0x00, argument count at +0x08, argument slots
//! at +0x10, 8 bytes each; [`Context`]). The argument lists are those the
//! engine's earlier titles use for these commands; for this title they are a
//! guess, which the doc says.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use victory_gpu::modmenu::Action;

/// The commands the menu uses, and the hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Native {
    /// A command the title's scripts call every frame (wrapped, not called).
    Hook,
    PlayerId,
    PlayerPedId,
    SetPlayerInvincible,
    SetEntityInvincible,
    GetEntityMaxHealth,
    SetEntityHealth,
    SetPedArmour,
    GetEntityCoords,
    GetEntityHeading,
    RequestModel,
    HasModelLoaded,
    CreateVehicle,
    SetPedIntoVehicle,
    SetModelAsNoLongerNeeded,
    GiveWeaponToPed,
}

const NAMES: [(&str, Native); 16] = [
    ("hook", Native::Hook),
    ("player_id", Native::PlayerId),
    ("player_ped_id", Native::PlayerPedId),
    ("set_player_invincible", Native::SetPlayerInvincible),
    ("set_entity_invincible", Native::SetEntityInvincible),
    ("get_entity_max_health", Native::GetEntityMaxHealth),
    ("set_entity_health", Native::SetEntityHealth),
    ("set_ped_armour", Native::SetPedArmour),
    ("get_entity_coords", Native::GetEntityCoords),
    ("get_entity_heading", Native::GetEntityHeading),
    ("request_model", Native::RequestModel),
    ("has_model_loaded", Native::HasModelLoaded),
    ("create_vehicle", Native::CreateVehicle),
    ("set_ped_into_vehicle", Native::SetPedIntoVehicle),
    ("set_model_as_no_longer_needed", Native::SetModelAsNoLongerNeeded),
    ("give_weapon_to_ped", Native::GiveWeaponToPed),
];

/// Commands by their offset in the executable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    rvas: std::collections::BTreeMap<Native, u32>,
}

impl Bindings {
    /// A natives file's text, and what in it was not understood.
    pub fn parse(text: &str) -> (Bindings, Vec<String>) {
        let mut out = Bindings::default();
        let mut errors = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut words = line.split_whitespace();
            let (Some(name), Some(rva), None) = (words.next(), words.next(), words.next()) else {
                errors.push(format!("line {}: not `<name> <rva>`", number + 1));
                continue;
            };
            let Some(&(_, native)) = NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) else {
                errors.push(format!("line {}: no command `{name}`", number + 1));
                continue;
            };
            let hex = rva.trim_start_matches("0x").trim_start_matches("0X");
            match u32::from_str_radix(hex, 16) {
                Ok(rva) if rva != 0 => {
                    out.rvas.insert(native, rva);
                }
                _ => errors.push(format!("line {}: `{rva}` is not a hex offset", number + 1)),
            }
        }
        (out, errors)
    }

    pub fn get(&self, native: Native) -> Option<u32> {
        self.rvas.get(&native).copied()
    }

    /// Offsets that do not lie in an image of `size` bytes.
    pub fn outside(&self, size: usize) -> Vec<Native> {
        self.rvas.iter().filter(|&(_, &rva)| rva as usize >= size).map(|(&n, _)| n).collect()
    }

    pub fn len(&self) -> usize {
        self.rvas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rvas.is_empty()
    }
}

/// An argument: integers (and booleans, handles, hashes) fill a slot
/// sign-extended, a float its low 4 bytes, as script slots hold them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arg {
    Int(i64),
    Float(f32),
}

impl Arg {
    fn slot(self) -> u64 {
        match self {
            Arg::Int(v) => v as u64,
            Arg::Float(f) => u64::from(f.to_bits()),
        }
    }
}

/// A command's result: three slots (a vector is x, y, z in their low halves).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ret(pub [u64; 3]);

impl Ret {
    pub fn int(self) -> i32 {
        self.0[0] as u32 as i32
    }
    pub fn float(self) -> f32 {
        f32::from_bits(self.0[0] as u32)
    }
    pub fn vector(self) -> [f32; 3] {
        self.0.map(|s| f32::from_bits(s as u32))
    }
}

/// Calls of the title's commands; a fake in tests.
pub trait Natives {
    /// `None` when the command is not bound.
    fn call(&mut self, native: Native, args: &[Arg]) -> Option<Ret>;
}

/// A vehicle asked for whose model is still loading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pending {
    hash: u32,
    ticks: u32,
}

/// How many ticks a model may take to load before the spawn is given up.
const MODEL_TICKS: u32 = 600;
/// How far in front of the player a vehicle is made, in metres.
const AHEAD: f32 = 5.0;

/// The menu's picks, done a tick at a time. Pure over [`Natives`].
#[derive(Debug, Default)]
pub struct Executor {
    pending: Vec<Pending>,
    godmode_was: bool,
}

impl Executor {
    /// One tick: holds godmode, does `actions`, goes on with loading models.
    /// `weapons` is the menu's list (for "give all"). Returns what the menu
    /// should say, if anything changed.
    pub fn tick(&mut self, n: &mut dyn Natives, godmode: bool, actions: &[Action], weapons: &[u32]) -> Option<String> {
        if !godmode && !self.godmode_was && actions.is_empty() && self.pending.is_empty() {
            return None;
        }
        let Some(ped) = n.call(Native::PlayerPedId, &[]).map(Ret::int) else {
            return Some("player_ped_id not bound".to_owned());
        };
        let mut said = None;
        if godmode || self.godmode_was {
            let player = n.call(Native::PlayerId, &[]).map(Ret::int);
            let entity = n.call(Native::SetEntityInvincible, &[Arg::Int(ped.into()), Arg::Int(godmode.into())]);
            let by_player = player.and_then(|p| n.call(Native::SetPlayerInvincible, &[Arg::Int(p.into()), Arg::Int(godmode.into())]));
            if godmode != self.godmode_was {
                said = Some(if entity.is_none() && by_player.is_none() {
                    "godmode: no invincibility command bound".to_owned()
                } else {
                    format!("godmode {}", if godmode { "on" } else { "off" })
                });
            }
            self.godmode_was = godmode;
        }
        for &action in actions {
            match action {
                Action::Godmode(_) | Action::Scan(_) | Action::Cheat(_) | Action::SpawnModel(_) | Action::GameCheat(_) | Action::TeleportForward | Action::TeleportDestination => {}
                Action::Heal => {
                    let max = n.call(Native::GetEntityMaxHealth, &[Arg::Int(ped.into())]).map_or(200, Ret::int).max(100);
                    let healed = n.call(Native::SetEntityHealth, &[Arg::Int(ped.into()), Arg::Int(max.into()), Arg::Int(0)]);
                    n.call(Native::SetPedArmour, &[Arg::Int(ped.into()), Arg::Int(100)]);
                    said = Some(if healed.is_some() { "healed".to_owned() } else { "set_entity_health not bound".to_owned() });
                }
                Action::GiveWeapon(hash) => said = Some(give(n, ped, hash)),
                Action::GiveAllWeapons => {
                    for &hash in weapons {
                        said = Some(give(n, ped, hash));
                    }
                    if said.as_deref() == Some("weapon given") {
                        said = Some(format!("{} weapons given", weapons.len()));
                    }
                }
                Action::SpawnVehicle(hash) => {
                    if n.call(Native::RequestModel, &[Arg::Int(hash as i32 as i64)]).is_none() {
                        said = Some("request_model not bound".to_owned());
                    } else {
                        self.pending.push(Pending { hash, ticks: 0 });
                        said = Some("loading vehicle".to_owned());
                    }
                }
            }
        }
        let mut still = Vec::new();
        for mut p in std::mem::take(&mut self.pending) {
            let hash = Arg::Int(p.hash as i32 as i64);
            let loaded = n.call(Native::HasModelLoaded, &[hash]).is_some_and(|r| r.int() != 0);
            if !loaded {
                p.ticks += 1;
                if p.ticks >= MODEL_TICKS {
                    said = Some(format!("model {:08X} did not load", p.hash));
                } else {
                    n.call(Native::RequestModel, &[hash]);
                    still.push(p);
                }
                continue;
            }
            let [x, y, z] = n.call(Native::GetEntityCoords, &[Arg::Int(ped.into()), Arg::Int(1)]).map_or([0.0; 3], Ret::vector);
            let heading = n.call(Native::GetEntityHeading, &[Arg::Int(ped.into())]).map_or(0.0, Ret::float);
            let (sin, cos) = heading.to_radians().sin_cos();
            let args = [
                hash,
                Arg::Float(x - sin * AHEAD),
                Arg::Float(y + cos * AHEAD),
                Arg::Float(z),
                Arg::Float(heading),
                Arg::Int(0),
                Arg::Int(0),
                Arg::Int(0),
            ];
            let vehicle = n.call(Native::CreateVehicle, &args).map_or(0, Ret::int);
            n.call(Native::SetModelAsNoLongerNeeded, &[hash]);
            said = Some(if vehicle == 0 {
                "create_vehicle failed".to_owned()
            } else {
                n.call(Native::SetPedIntoVehicle, &[Arg::Int(ped.into()), Arg::Int(vehicle.into()), Arg::Int(-1)]);
                "vehicle spawned".to_owned()
            });
        }
        self.pending = still;
        said
    }
}

fn give(n: &mut dyn Natives, ped: i32, hash: u32) -> String {
    let args = [Arg::Int(ped.into()), Arg::Int(hash as i32 as i64), Arg::Int(9999), Arg::Int(0), Arg::Int(1)];
    match n.call(Native::GiveWeaponToPed, &args) {
        Some(_) => "weapon given".to_owned(),
        None => "give_weapon_to_ped not bound".to_owned(),
    }
}

/// RAGE's script command call context: return slots, argument count,
/// argument slots, the count of vectors to copy back, room for them.
#[repr(C)]
pub struct Context {
    ret: *mut u64,
    argc: u32,
    _pad0: u32,
    args: *mut u64,
    data_count: u32,
    _pad1: u32,
    /// Vector fix-up room (0xC0 in the engine's earlier titles), and more.
    space: [u8; 0x200],
}

const _: () = assert!(std::mem::offset_of!(Context, args) == 0x10 && std::mem::offset_of!(Context, data_count) == 0x18);

/// Commands at their addresses in the mapped image.
struct Bound {
    base: usize,
    bindings: Bindings,
}

impl Natives for Bound {
    fn call(&mut self, native: Native, args: &[Arg]) -> Option<Ret> {
        if native == Native::Hook {
            return None;
        }
        let rva = self.bindings.get(native)?;
        let mut slots = [0u64; 32];
        for (slot, arg) in slots.iter_mut().zip(args) {
            *slot = arg.slot();
        }
        let mut ret = [0u64; 8];
        let mut ctx = Context {
            ret: ret.as_mut_ptr(),
            argc: args.len() as u32,
            _pad0: 0,
            args: slots.as_mut_ptr(),
            data_count: 0,
            _pad1: 0,
            space: [0; 0x200],
        };
        // SAFETY: the user's file says a command handler lies there; it is
        // called as the title's scripts call it, on a script thread.
        unsafe {
            let handler: extern "system" fn(*mut Context) = std::mem::transmute(self.base + rva as usize);
            handler(&mut ctx);
        }
        Some(Ret([ret[0], ret[1], ret[2]]))
    }
}

/// The length of whole instructions at the start of `code` that are at
/// least `need` bytes long, if every one of them is of the few kinds a
/// function's prologue has and can run anywhere else unchanged (no
/// branches, nothing relative to the instruction pointer).
pub fn prologue_len(code: &[u8], need: usize) -> Option<usize> {
    let mut at = 0;
    while at < need {
        at += instruction_len(code.get(at..)?)?;
    }
    Some(at)
}

/// The bytes a ModRM (and SIB and displacement) takes, or `None` for an
/// address relative to the instruction pointer.
fn modrm_len(code: &[u8]) -> Option<usize> {
    let modrm = *code.first()?;
    let (md, rm) = (modrm >> 6, modrm & 7);
    let sib = md != 3 && rm == 4;
    let disp = match md {
        0 if rm == 5 => return None,
        0 if sib && code.get(1)? & 7 == 5 => 4,
        0 | 3 => 0,
        1 => 1,
        _ => 4,
    };
    Some(1 + usize::from(sib) + disp)
}

fn instruction_len(code: &[u8]) -> Option<usize> {
    let first = *code.first()?;
    let (rex, rest) = if (0x40..=0x4F).contains(&first) { (1, &code[1..]) } else { (0, code) };
    let op = *rest.first()?;
    let len = match op {
        // push r64
        0x50..=0x57 => 1,
        // mov r/m,r; mov r,r/m; lea; xor r32,r/m32 (zeroing)
        0x89 | 0x8B | 0x8D => 1 + modrm_len(&rest[1..])?,
        0x31 | 0x33 if rest.get(1)? >> 6 == 3 => 2,
        // sub rsp, imm8 / imm32
        0x83 if *rest.get(1)? == 0xEC => 3,
        0x81 if *rest.get(1)? == 0xEC => 6,
        // movaps xmm stores and loads (callee-saved xmm registers)
        0x0F if matches!(*rest.get(1)?, 0x28 | 0x29) => 2 + modrm_len(&rest[2..])?,
        _ => return None,
    };
    Some(rex + len)
}

/// A 14-byte absolute jump: `jmp [rip+0]` and the address.
fn absolute_jump(to: usize) -> [u8; 14] {
    let mut out = [0u8; 14];
    out[..6].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
    out[6..].copy_from_slice(&(to as u64).to_le_bytes());
    out
}

/// The thunk the hooked command jumps to: keeps the argument registers,
/// calls `tick` with the stack aligned, then goes on to `trampoline`.
pub fn thunk_code(tick: usize, trampoline: usize) -> Vec<u8> {
    let mut code = vec![
        0x51, // push rcx
        0x52, // push rdx
        0x41, 0x50, // push r8
        0x41, 0x51, // push r9
        0x48, 0x83, 0xEC, 0x28, // sub rsp, 0x28 (shadow space; 16-byte aligned)
        0x48, 0xB8, // mov rax, imm64
    ];
    code.extend_from_slice(&(tick as u64).to_le_bytes());
    code.extend_from_slice(&[
        0xFF, 0xD0, // call rax
        0x48, 0x83, 0xC4, 0x28, // add rsp, 0x28
        0x41, 0x59, // pop r9
        0x41, 0x58, // pop r8
        0x5A, // pop rdx
        0x59, // pop rcx
    ]);
    code.extend_from_slice(&absolute_jump(trampoline));
    code
}

struct State {
    executor: Executor,
    bound: Bound,
}

fn state() -> &'static Mutex<Option<State>> {
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    &STATE
}

/// Ticks closer than this are skipped (the hooked command may run many
/// times a frame, from several scripts).
const TICK_EVERY_US: u64 = 8_000;

thread_local! {
    static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run by the thunk on a script thread, before the hooked command.
extern "system" fn tick() {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    if INSIDE.with(|i| i.replace(true)) {
        return;
    }
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64 + TICK_EVERY_US;
    let last = LAST.load(Ordering::Relaxed);
    if now - last.min(now) >= TICK_EVERY_US && LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        // A panic must not unwind into the title's code.
        let _ = std::panic::catch_unwind(|| {
            let Ok(mut guard) = state().try_lock() else { return };
            let Some(s) = guard.as_mut() else { return };
            let actions = victory_gpu::modmenu::take_actions();
            let weapons = victory_gpu::modmenu::weapon_hashes();
            if let Some(said) = s.executor.tick(&mut s.bound, victory_gpu::modmenu::godmode(), &actions, &weapons) {
                tracing::info!(said, "mod menu");
                victory_gpu::modmenu::set_status(&said);
            }
        });
    }
    INSIDE.with(|i| i.set(false));
}

static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Reads the natives file and hooks its `hook` command in the image mapped
/// at `base` (`size` bytes), before the title runs. Says on the menu's last
/// line, and in the log, what it did.
///
/// # Safety
///
/// `base` starts the title's image, mapped for `size` bytes, and none of it
/// has run yet.
#[cfg(windows)]
pub unsafe fn install(base: usize, size: usize) {
    use victory_gpu::modmenu::set_status;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect,
    };
    if !victory_gpu::modmenu::enabled() || INSTALLED.swap(true, Ordering::Relaxed) {
        return;
    }
    let Some(path) = std::env::var_os("VICTORY_MOD_MENU_NATIVES") else {
        eprintln!("mod menu       on (F8); no VICTORY_MOD_MENU_NATIVES file (godmode, Heal and Spawn vehicle work without it)");
        set_status("Ready");
        return;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("mod menu       {}: {e}", std::path::Path::new(&path).display());
            set_status("natives file not readable");
            return;
        }
    };
    let (bindings, errors) = Bindings::parse(&text);
    for e in &errors {
        eprintln!("mod menu       natives file {e}");
    }
    let outside = bindings.outside(size);
    if !outside.is_empty() {
        eprintln!("mod menu       offsets past the image's end: {outside:?}; nothing hooked");
        set_status("natives file: offsets past the image");
        return;
    }
    let Some(hook) = bindings.get(Native::Hook) else {
        eprintln!("mod menu       {} commands bound but no `hook` line; nothing hooked", bindings.len());
        set_status("no hook command in the natives file");
        return;
    };
    let at = base + hook as usize;
    // SAFETY: inside the mapped image (checked above), which nothing writes yet.
    let code = unsafe { std::slice::from_raw_parts(at as *const u8, 64.min(size - hook as usize)) };
    let Some(len) = prologue_len(code, 14) else {
        eprintln!("mod menu       the hook command at +{hook:#x} starts with instructions that cannot be moved ({:02x?}); nothing hooked", &code[..16.min(code.len())]);
        set_status("hook command cannot be wrapped");
        return;
    };
    // SAFETY: a fresh allocation of ours.
    let memory = unsafe { VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
    if memory == 0 {
        eprintln!("mod menu       no memory for the thunk; nothing hooked");
        return;
    }
    let trampoline = memory;
    let mut tramp = code[..len].to_vec();
    tramp.extend_from_slice(&absolute_jump(at + len));
    let thunk_at = memory + 0x100;
    let thunk = thunk_code(tick as *const () as usize, trampoline);
    // SAFETY: our page, large enough for both; then made read-and-execute.
    unsafe {
        std::ptr::copy_nonoverlapping(tramp.as_ptr(), trampoline as *mut u8, tramp.len());
        std::ptr::copy_nonoverlapping(thunk.as_ptr(), thunk_at as *mut u8, thunk.len());
        let mut was = 0;
        VirtualProtect(memory as *const _, 0x1000, PAGE_EXECUTE_READ, &mut was);
    }
    *state().lock().unwrap_or_else(PoisonError::into_inner) =
        Some(State { executor: Executor::default(), bound: Bound { base, bindings: bindings.clone() } });
    let mut patch = absolute_jump(thunk_at).to_vec();
    patch.resize(len, 0x90);
    // SAFETY: the caller's contract; the whole instructions replaced were copied.
    if unsafe { victory_loader::write_image(at, &patch) } {
        eprintln!("mod menu       on (F8); {} commands bound, hook at +{hook:#x} ({len} bytes moved)", bindings.len());
        set_status(&format!("{} commands bound", bindings.len()));
    } else {
        eprintln!("mod menu       the hook command could not be written; nothing hooked");
        set_status("hook could not be written");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_natives_file_is_read_with_its_mistakes_named() {
        let (b, errors) = Bindings::parse(
            "# mine\nhook 0x1A2B3C\nPLAYER_PED_ID 4d5e6f  # case does not matter\nnot_a_command 10\ncreate_vehicle zz\ngive_weapon_to_ped\n",
        );
        assert_eq!(b.get(Native::Hook), Some(0x1A_2B3C));
        assert_eq!(b.get(Native::PlayerPedId), Some(0x4D_5E6F));
        assert_eq!(b.get(Native::CreateVehicle), None);
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert_eq!(b.outside(0x20_0000), vec![Native::PlayerPedId]);
    }

    #[test]
    fn every_command_has_one_name() {
        for (i, (a, na)) in NAMES.iter().enumerate() {
            for (b, nb) in &NAMES[i + 1..] {
                assert_ne!(a, b);
                assert_ne!(na, nb);
            }
        }
    }

    #[test]
    fn slots_hold_values_as_scripts_do() {
        assert_eq!(Arg::Int(-1).slot(), u64::MAX);
        assert_eq!(Arg::Float(1.0).slot(), 0x3F80_0000);
        let r = Ret([0xFFFF_FFFF_0000_0005, 0x4000_0000, 0x4040_0000]);
        assert_eq!(r.int(), 5);
        assert_eq!(r.vector(), [f32::from_bits(5), 2.0, 3.0]);
    }

    /// Records calls; answers from a table.
    #[derive(Default)]
    struct Fake {
        calls: Vec<(Native, Vec<Arg>)>,
        unbound: Vec<Native>,
        loaded_after: u32,
        asked_loaded: u32,
    }

    impl Natives for Fake {
        fn call(&mut self, native: Native, args: &[Arg]) -> Option<Ret> {
            if self.unbound.contains(&native) {
                return None;
            }
            self.calls.push((native, args.to_vec()));
            let f = |v: f32| u64::from(v.to_bits());
            Some(match native {
                Native::PlayerPedId => Ret([42, 0, 0]),
                Native::PlayerId => Ret([0, 0, 0]),
                Native::GetEntityMaxHealth => Ret([328, 0, 0]),
                Native::GetEntityCoords => Ret([f(10.0), f(20.0), f(30.0)]),
                Native::GetEntityHeading => Ret([f(90.0), 0, 0]),
                Native::HasModelLoaded => {
                    self.asked_loaded += 1;
                    Ret([u64::from(self.asked_loaded > self.loaded_after), 0, 0])
                }
                Native::CreateVehicle => Ret([77, 0, 0]),
                _ => Ret::default(),
            })
        }
    }

    impl Fake {
        fn called(&self, native: Native) -> Vec<Vec<Arg>> {
            self.calls.iter().filter(|(n, _)| *n == native).map(|(_, a)| a.clone()).collect()
        }
    }

    #[test]
    fn nothing_is_called_while_nothing_is_asked() {
        let mut fake = Fake::default();
        assert_eq!(Executor::default().tick(&mut fake, false, &[], &[]), None);
        assert!(fake.calls.is_empty());
    }

    #[test]
    fn godmode_is_held_every_tick_and_let_go_once() {
        let mut fake = Fake::default();
        let mut e = Executor::default();
        assert_eq!(e.tick(&mut fake, true, &[Action::Godmode(true)], &[]).as_deref(), Some("godmode on"));
        assert_eq!(e.tick(&mut fake, true, &[], &[]), None);
        assert_eq!(fake.called(Native::SetEntityInvincible).len(), 2);
        assert_eq!(fake.called(Native::SetEntityInvincible)[0], vec![Arg::Int(42), Arg::Int(1)]);
        assert_eq!(e.tick(&mut fake, false, &[Action::Godmode(false)], &[]).as_deref(), Some("godmode off"));
        assert_eq!(fake.called(Native::SetPlayerInvincible).last().unwrap(), &vec![Arg::Int(0), Arg::Int(0)]);
        let before = fake.calls.len();
        assert_eq!(e.tick(&mut fake, false, &[], &[]), None);
        assert_eq!(fake.calls.len(), before, "off and let go: nothing more");
    }

    #[test]
    fn godmode_without_its_commands_says_so() {
        let mut fake = Fake { unbound: vec![Native::SetEntityInvincible, Native::SetPlayerInvincible], ..Fake::default() };
        let said = Executor::default().tick(&mut fake, true, &[], &[]);
        assert_eq!(said.as_deref(), Some("godmode: no invincibility command bound"));
    }

    #[test]
    fn a_vehicle_waits_for_its_model_and_is_made_ahead() {
        let mut fake = Fake { loaded_after: 2, ..Fake::default() };
        let mut e = Executor::default();
        let hash = 0xB779_A091;
        assert_eq!(e.tick(&mut fake, false, &[Action::SpawnVehicle(hash)], &[]).as_deref(), Some("loading vehicle"));
        assert!(fake.called(Native::CreateVehicle).is_empty());
        assert_eq!(e.tick(&mut fake, false, &[], &[]), None);
        assert_eq!(e.tick(&mut fake, false, &[], &[]).as_deref(), Some("vehicle spawned"));
        let made = &fake.called(Native::CreateVehicle)[0];
        assert_eq!(made[0], Arg::Int(hash as i32 as i64));
        // Heading 90: ahead is -x.
        let Arg::Float(x) = made[1] else { panic!() };
        let Arg::Float(y) = made[2] else { panic!() };
        assert!((x - 5.0).abs() < 1e-4 && (y - 20.0).abs() < 1e-4, "{x} {y}");
        assert_eq!(made.len(), 8);
        assert_eq!(fake.called(Native::SetPedIntoVehicle)[0], vec![Arg::Int(42), Arg::Int(77), Arg::Int(-1)]);
        assert_eq!(fake.called(Native::SetModelAsNoLongerNeeded).len(), 1);
        assert_eq!(e.tick(&mut fake, false, &[], &[]), None, "done: nothing pending");
    }

    #[test]
    fn a_model_that_never_loads_is_given_up() {
        let mut fake = Fake { loaded_after: u32::MAX, ..Fake::default() };
        let mut e = Executor::default();
        e.tick(&mut fake, false, &[Action::SpawnVehicle(1)], &[]);
        let mut last = None;
        for _ in 0..MODEL_TICKS {
            last = e.tick(&mut fake, false, &[], &[]).or(last);
        }
        assert_eq!(last.as_deref(), Some("model 00000001 did not load"));
        assert!(e.pending.is_empty());
    }

    #[test]
    fn weapons_and_health() {
        let mut fake = Fake::default();
        let mut e = Executor::default();
        assert_eq!(e.tick(&mut fake, false, &[Action::GiveWeapon(0x1B06_D571)], &[]).as_deref(), Some("weapon given"));
        assert_eq!(
            fake.called(Native::GiveWeaponToPed)[0],
            vec![Arg::Int(42), Arg::Int(0x1B06_D571), Arg::Int(9999), Arg::Int(0), Arg::Int(1)]
        );
        assert_eq!(e.tick(&mut fake, false, &[Action::GiveAllWeapons], &[1, 2, 3]).as_deref(), Some("3 weapons given"));
        assert_eq!(fake.called(Native::GiveWeaponToPed).len(), 4);
        assert_eq!(e.tick(&mut fake, false, &[Action::Heal], &[]).as_deref(), Some("healed"));
        assert_eq!(fake.called(Native::SetEntityHealth)[0], vec![Arg::Int(42), Arg::Int(328), Arg::Int(0)]);
    }

    #[test]
    fn prologues_are_measured_and_risky_code_refused() {
        // mov [rsp+8],rbx; mov [rsp+10h],rsi; push rdi; sub rsp,20h; mov rbx,rcx
        let p = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9];
        assert_eq!(prologue_len(&p, 14), Some(15));
        // push rbx; sub rsp,20h; mov rax,[rcx+10h]; mov rbx,rcx; lea rbp,[rsp+40h]
        let q = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x41, 0x10, 0x48, 0x8B, 0xD9, 0x48, 0x8D, 0x6C, 0x24, 0x40];
        assert_eq!(prologue_len(&q, 14), Some(18));
        // sub rsp,328h; movaps [rsp+310h],xmm6
        let r = [0x48, 0x81, 0xEC, 0x28, 0x03, 0, 0, 0x0F, 0x29, 0xB4, 0x24, 0x10, 0x03, 0, 0];
        assert_eq!(prologue_len(&r, 14), Some(15));
        // A rip-relative load, a call, a short function: refused.
        assert_eq!(prologue_len(&[0x48, 0x8B, 0x05, 1, 2, 3, 4, 0x48, 0x83, 0xEC, 0x20, 0x57, 0x57, 0x57], 14), None);
        assert_eq!(prologue_len(&[0x57, 0xE8, 0, 0, 0, 0, 0x57, 0x57, 0x57, 0x57, 0x57, 0x57, 0x57, 0x57], 14), None);
        assert_eq!(prologue_len(&[0x48, 0x8B, 0x01, 0xC3], 14), None);
    }

    #[test]
    fn the_thunk_keeps_registers_and_ends_in_the_trampoline() {
        let code = thunk_code(0x1122_3344_5566_7788, 0x99AA_BBCC_DDEE_FF00);
        assert_eq!(&code[..4], &[0x51, 0x52, 0x41, 0x50]);
        assert_eq!(&code[12..20], &0x1122_3344_5566_7788_u64.to_le_bytes());
        let tail = &code[code.len() - 14..];
        assert_eq!(tail, &absolute_jump(0x99AA_BBCC_DDEE_FF00));
        // Four pushes and 0x28 leave the stack 16-byte aligned at the call
        // (it is 8 off at entry).
        assert_eq!((8 + 4 * 8 + 0x28) % 16, 0);
    }

    /// The thunk and a trampoline run for real: a small function wrapped
    /// the way `install` wraps the hook command still returns its value,
    /// and `tick`'s stand-in ran first.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn a_wrapped_function_runs_after_the_tick() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        static TICKS: AtomicU64 = AtomicU64::new(0);
        extern "system" fn counted() {
            TICKS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: a page of ours, written then run by this test only.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(page, 0);
            // The function: push rbx; sub rsp,20h; mov rbx,rcx; lea rax,[rbx+7]; add rsp,20h; pop rbx; ret
            let function = [
                0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0x48, 0x8D, 0x43, 0x07, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3,
            ];
            let f = page;
            std::ptr::copy_nonoverlapping(function.as_ptr(), f as *mut u8, function.len());
            let len = prologue_len(&function, 9).unwrap();
            assert_eq!(len, 9);
            let tramp = page + 0x100;
            let mut t = function[..len].to_vec();
            t.extend_from_slice(&absolute_jump(f + len));
            std::ptr::copy_nonoverlapping(t.as_ptr(), tramp as *mut u8, t.len());
            let thunk = page + 0x200;
            let code = thunk_code(counted as *const () as usize, tramp);
            std::ptr::copy_nonoverlapping(code.as_ptr(), thunk as *mut u8, code.len());
            let wrapped: extern "system" fn(u64) -> u64 = std::mem::transmute(thunk);
            assert_eq!(wrapped(35), 42);
            assert_eq!(TICKS.load(Ordering::Relaxed), 1);
        }
    }
}
