//! Godmode without script commands (`docs/mod-menu.md`, "Godmode"): with the
//! mod menu on, its Godmode switch holds the player's health at full by
//! writing it in the title's memory.
//!
//! Where the title keeps health (build 1.0.2.1), found with the health search
//! and by reading the running game from outside (`docs/mod-menu.md`): a
//! health block of two function pointers (`+0x8dcc90` at +0x00, `+0x8dd160` at
//! +0x10), then 100, full health (+0x20), 200, and health (+0x28). It lies
//! inside larger objects (at +0x68 of one with the table `+0x65c3748`, at
//! +0xf0 of one with `+0x6401a80`), so it is found by its two pointers, not
//! by an object's table. Holding it at full refilled the health bar and kept
//! refilling it after hits. Two other places that follow health are copies the
//! title writes from it: holding them did nothing (a character object's +0x1414,
//! and a table entry named `health`).
//!
//! Switched on, godmode
//! 1. finds every health block: the title's memory is read once (below 64 GiB
//!    first, where the title's memory lies; all of it if nothing is found
//!    there) for the two pointers;
//! 2. watches their health every 50 ms until the player is hurt (0.3 s after
//!    the first drop it compares everything with how it stood before): the one
//!    block whose health dropped is the player's; with several at once (a
//!    fight) it waits for the next hit;
//! 3. holds full health and health at 5,000 every 8 ms while the switch is
//!    on, unless health is already 0 (a character the title has taken for dead
//!    is left alone). Holding them at the player's own full health (170) kept
//!    refilling health after hits but an explosion still killed: more damage
//!    in one frame than 170. Switched off, full health goes back to what it
//!    was (and health to at most that).
//!
//! The block is checked before each write (its pointers still in place); once
//! gone (death, a new character), it starts again from 1.
//!
//! The menu's Heal fills the found block once, with godmode on or off; before a
//! block is found it says that godmode has to find it first. The godmode line
//! of the menu shows the state ("Searching", "Waiting for a hit", "Holding").

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use victory_gpu::modmenu::{set_godmode_note, set_health_known, set_status, take_heal};

/// A kind of block that holds health: the code address (offset in the image)
/// its first word holds, a second word that must hold another (offset in the
/// block, code offset), and where health and full health are in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    pub name: &'static str,
    pub table: usize,
    pub second: (usize, usize),
    pub health: usize,
    pub max: usize,
}

pub const KINDS: [Kind; 1] = [Kind { name: "health block", table: 0x8D_CC90, second: (0x10, 0x8D_D160), health: 0x28, max: 0x20 }];

/// An object found: where it is, its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub at: usize,
    pub kind: usize,
}

/// Full health and health while godmode holds them: more than any one hit.
pub const BIG: f32 = 5000.0;

/// What to write while holding (new full health, new health), from health
/// and full health now: both up to [`BIG`]; nothing for a dead character.
pub fn hold_plan(now: f32, max: f32) -> (Option<f32>, Option<f32>) {
    if now <= 0.0 || !now.is_finite() || !max.is_finite() {
        return (None, None);
    }
    ((max < BIG).then_some(BIG), (now < BIG).then_some(BIG))
}

/// What to write when godmode lets go (new full health, new health): full
/// health back to `original`, health down to it if above.
pub fn restore_plan(now: f32, max: f32, original: f32) -> (Option<f32>, Option<f32>) {
    ((max != original).then_some(original), (now > original).then_some(original))
}

/// Whether a health and full health read from an object look like ones.
pub fn plausible(health: f32, max: f32) -> bool {
    max.is_finite() && (1.0..=100_000.0).contains(&max) && health.is_finite() && health > 0.0 && health <= max * 1.01
}

/// One reading of an object: its health and full health.
pub type Reading = Option<(f32, f32)>;

/// The objects whose health dropped between two readings (`None`: not
/// readable), if they are few enough to be one character's (1 to 4). Only
/// readings that look like health count, before and after, with the same
/// full health: memory of an object the title has freed keeps its table but
/// not its health (in the first try, such a one changed and was taken for the
/// player's).
pub fn hurt(before: &[Reading], after: &[Reading]) -> Option<Vec<usize>> {
    let dropped: Vec<usize> = before
        .iter()
        .zip(after)
        .enumerate()
        .filter_map(|(i, (b, a))| match (b, a) {
            (Some((bh, bm)), Some((ah, am)))
                if plausible(*bh, *bm) && plausible(*ah, *am) && bm == am && ah < bh =>
            {
                Some(i)
            }
            _ => None,
        })
        .collect();
    (1..=4).contains(&dropped.len()).then_some(dropped)
}

/// Of the blocks that dropped (`dropped`, indices into `kinds` and `after`),
/// the player's: exactly one health block. `None` when several dropped at
/// once (a fight) or none.
pub fn choose(kinds: &[usize], after: &[Reading], dropped: &[usize]) -> Option<Vec<usize>> {
    let blocks: Vec<usize> = dropped.iter().copied().filter(|&i| kinds[i] == 0 && after[i].is_some()).collect();
    (blocks.len() == 1).then_some(blocks)
}

/// The 8-byte-aligned places in `bytes` (read from `at`) that hold one of
/// `tables` with its second word (`seconds`: offset, value) also in place,
/// with which. A block whose second word lies past `bytes` is kept (checked
/// later).
pub fn find_tables(at: usize, bytes: &[u8], tables: &[u64], seconds: &[(usize, u64)], out: &mut Vec<Found>) {
    let word = |o: usize| bytes.get(o..o + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()));
    for (i, q) in bytes.chunks_exact(8).enumerate() {
        let q = u64::from_le_bytes([q[0], q[1], q[2], q[3], q[4], q[5], q[6], q[7]]);
        if let Some(kind) = tables.iter().position(|&t| t == q) {
            let (off, want) = seconds[kind];
            if word(i * 8 + off).is_none_or(|w| w == want) {
                out.push(Found { at: at + i * 8, kind });
            }
        }
    }
}

struct Image {
    base: usize,
}

static IMAGE: OnceLock<Image> = OnceLock::new();

/// Sets godmode up for the image mapped at `base` (`size` bytes), with the
/// mod menu on.
///
/// # Safety
///
/// `base` starts the title's image, mapped for `size` bytes.
#[cfg(windows)]
pub unsafe fn install(base: usize, size: usize) {
    if !victory_gpu::modmenu::enabled() {
        return;
    }
    // SAFETY: the caller's contract; the first page holds the headers.
    let Some(headers) = (unsafe { victory_loader::image_bytes(base, 0x1000.min(size)) }) else {
        eprintln!("godmode        the image's headers cannot be read; off");
        return;
    };
    let Some(text) = super::healthscan::section(headers, base, b".text") else {
        eprintln!("godmode        no .text section; off");
        return;
    };
    if KINDS.iter().any(|k| !text.contains(&(base + k.table)) || !text.contains(&(base + k.second.1))) {
        eprintln!("godmode        this build's tables are not where 1.0.2.1 has them; off");
        return;
    }
    let _ = IMAGE.set(Image { base });
    match std::thread::Builder::new().name("victory godmode".into()).spawn(run) {
        Ok(_) => eprintln!("godmode        ready: the menu's Godmode switch finds and holds the player's health"),
        Err(e) => eprintln!("godmode        no thread ({e}); off"),
    }
}

#[cfg(windows)]
fn read_f32(at: usize) -> Option<f32> {
    let mut b = [0u8; 4];
    (super::healthscan::read(at, &mut b) == 4).then(|| f32::from_le_bytes(b))
}

#[cfg(windows)]
fn read_u64(at: usize) -> Option<u64> {
    let mut b = [0u8; 8];
    (super::healthscan::read(at, &mut b) == 8).then(|| u64::from_le_bytes(b))
}

/// Whether the object is still there: its table in place, and its health and
/// full health still like ones.
#[cfg(windows)]
fn alive(img: &Image, f: &Found) -> bool {
    let k = KINDS[f.kind];
    read_u64(f.at) == Some((img.base + k.table) as u64)
        && read_u64(f.at + k.second.0) == Some((img.base + k.second.1) as u64)
        && matches!(reading(f), Some((h, m)) if plausible(h.max(1.0), m))
}

#[cfg(windows)]
fn reading(f: &Found) -> Reading {
    let k = KINDS[f.kind];
    Some((read_f32(f.at + k.health)?, read_f32(f.at + k.max)?))
}

/// Which 4 KiB pages from `from` (`pages` of them) are in memory now: the
/// search reads only those, so it does not page the rest back in and push
/// the game's own pages out (on a 16 GB PC a search of everything starved the
/// game: 42,000 page faults a second, frames twice as long).
#[cfg(windows)]
fn resident(from: usize, pages: usize) -> Vec<bool> {
    use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // PSAPI_WORKING_SET_EX_INFORMATION: an address, then its attributes (bit 0: valid).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Entry {
        address: usize,
        attributes: usize,
    }
    let mut entries: Vec<Entry> = (0..pages).map(|i| Entry { address: from + i * 0x1000, attributes: 0 }).collect();
    // SAFETY: a query about our own process into our own buffer.
    let ok = unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), entries.as_mut_ptr().cast(), (pages * size_of::<Entry>()) as u32) };
    if ok == 0 {
        return vec![false; pages];
    }
    entries.iter().map(|e| e.attributes & 1 != 0).collect()
}

/// Every object of the kinds, below 64 GiB first: only in pages that are in
/// memory (`resident`).
#[cfg(windows)]
fn find_all(img: &Image) -> Vec<Found> {
    let tables: Vec<u64> = KINDS.iter().map(|k| (img.base + k.table) as u64).collect();
    let seconds: Vec<(usize, u64)> = KINDS.iter().map(|k| (k.second.0, (img.base + k.second.1) as u64)).collect();
    let all = super::healthscan::ranges();
    let low: Vec<_> = all.iter().filter(|r| r.start < 1 << 36).cloned().collect();
    let mut buf = vec![0u8; 1 << 22];
    for (pass, ranges) in [low, all].into_iter().enumerate() {
        let mut out = Vec::new();
        for r in ranges {
            let mut from = r.start & !0xFFF;
            while from < r.end {
                let len = (r.end - from).min(buf.len());
                // Runs of pages in memory only.
                let flags = resident(from, len.div_ceil(0x1000));
                let mut i = 0;
                while i < flags.len() {
                    if !flags[i] {
                        i += 1;
                        continue;
                    }
                    let run = flags[i..].iter().take_while(|&&f| f).count();
                    let at = from + i * 0x1000;
                    let n = (run * 0x1000).min(r.end.saturating_sub(at));
                    let got = super::healthscan::read(at, &mut buf[..n]);
                    if got > 0 {
                        find_tables(at, &buf[..got & !7], &tables, &seconds, &mut out);
                    }
                    i += run;
                }
                from += len;
            }
        }
        // Only objects whose health and full health look like ones.
        out.retain(|f| {
            let k = KINDS[f.kind];
            matches!((read_f32(f.at + k.health), read_f32(f.at + k.max)), (Some(h), Some(m)) if plausible(h, m))
        });
        eprintln!("godmode        found {} objects (pass {})", out.len(), pass + 1);
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

/// How much of the player's character object is looked through for its
/// health block (in it, or pointed to from it).
pub const PLAYER_SPAN: usize = 0x4000;

/// Where the player's health block was in the run of 2026-11-30 (read from
/// outside after godmode had found it by a hit): the character's +0xd8, that
/// object's +0x88 (the frame data the skeletons use), and the block at +0x1f8
/// of it. Checked by the block's two pointers before it is used.
pub const PLAYER_BLOCK_PATH: ([usize; 2], usize) = ([0xD8, 0x88], 0x1F8);

/// Health blocks in or pointed to from `object` (its first bytes `bytes`):
/// those in it first, then those its 8-byte words point to; `is_block(at)`
/// says whether a block of a kind starts at `at` (and which kind).
pub fn blocks_of(object: usize, bytes: &[u8], tables: &[u64], seconds: &[(usize, u64)], is_block: impl Fn(usize) -> Option<usize>) -> Vec<Found> {
    let mut out = Vec::new();
    find_tables(object, &bytes[..bytes.len() & !7], tables, seconds, &mut out);
    for word in bytes.chunks_exact(8) {
        let v = u64::from_le_bytes(word.try_into().unwrap_or_default()) as usize;
        // A pointer into the title's memory, aligned, not into the object itself.
        if v < 0x10000 || v % 8 != 0 || (object..object + bytes.len()).contains(&v) || out.iter().any(|f| f.at == v) {
            continue;
        }
        if let Some(kind) = is_block(v) {
            out.push(Found { at: v, kind });
        }
    }
    out
}

/// The player's own health block, found from the player's character (the
/// pointer the title's vehicle cheats read; `spawn::player`): no search of
/// all memory and no hit needed. The first one with health that looks like
/// health.
#[cfg(windows)]
fn player_block(img: &Image) -> Option<Found> {
    let player = super::spawn::player()?;
    let tables: Vec<u64> = KINDS.iter().map(|k| (img.base + k.table) as u64).collect();
    let seconds: Vec<(usize, u64)> = KINDS.iter().map(|k| (k.second.0, (img.base + k.second.1) as u64)).collect();
    let mut bytes = vec![0u8; PLAYER_SPAN];
    let got = super::healthscan::read(player, &mut bytes);
    if got < 0x100 {
        return None;
    }
    let is_block = |at: usize| {
        KINDS.iter().position(|k| {
            read_u64(at) == Some((img.base + k.table) as u64) && read_u64(at + k.second.0) == Some((img.base + k.second.1) as u64)
        })
    };
    // First the place the run of 2026-11-30 found it, two hops from the
    // character; then anything in or one hop from the character.
    let along = PLAYER_BLOCK_PATH.0.iter().try_fold(player, |at, &off| read_u64(at + off).map(|v| v as usize).filter(|&v| v > 0x10000));
    if let Some(at) = along.map(|o| o + PLAYER_BLOCK_PATH.1) {
        if let Some(kind) = is_block(at) {
            let f = Found { at, kind };
            if matches!(reading(&f), Some((h, m)) if plausible(h, m)) {
                eprintln!("godmode        the player's health block, two hops from its character {player:#x}: {at:#x}");
                return Some(f);
            }
        }
    }
    let found = blocks_of(player, &bytes[..got], &tables, &seconds, is_block);
    let picked = found.iter().copied().find(|f| matches!(reading(f), Some((h, m)) if plausible(h, m)));
    if let Some(f) = picked {
        eprintln!(
            "godmode        the player's health block from its character {player:#x}: {:#x} (+{:#x}), {} candidates",
            f.at,
            f.at.wrapping_sub(player),
            found.len()
        );
    }
    picked
}

/// Writes `value` at `at` if its page is committed and writable, after the
/// loader opens a page it guards (as for the title's kernel calls).
#[cfg(windows)]
fn write_f32(at: usize, value: f32) {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualQuery};
    victory_gpu::kernel_will_write(at, 4);
    // SAFETY: a query; then a write of 4 bytes to a committed, writable page
    // inside a block of the title's that is still there.
    unsafe {
        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        if VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) != 0
            && info.State == MEM_COMMIT
            && info.Protect & (PAGE_READWRITE | PAGE_EXECUTE_READWRITE) != 0
        {
            std::ptr::write_volatile(at as *mut f32, value);
        }
    }
}

/// Applies a plan (new full health, new health) to a block.
#[cfg(windows)]
fn apply(f: &Found, plan: (Option<f32>, Option<f32>)) {
    let k = KINDS[f.kind];
    if let Some(max) = plan.0 {
        write_f32(f.at + k.max, max);
    }
    if let Some(health) = plan.1 {
        write_f32(f.at + k.health, health);
    }
}

/// Holds a block at [`BIG`], if it is still a health block right before the
/// write (its two pointers and plausible health: [`alive`]).
#[cfg(windows)]
fn hold(img: &Image, f: &Found) {
    if alive(img, f)
        && let Some((now, max)) = reading(f)
    {
        apply(f, hold_plan(now, max));
    }
}

/// Fills a block's health to `original` full health (the menu's Heal).
#[cfg(windows)]
fn heal(f: &Found, original: f32) {
    if let Some((now, _)) = reading(f) {
        if now > 0.0 && now < original {
            write_f32(f.at + KINDS[f.kind].health, original);
        }
    }
}

/// Lets go of a block: full health back to `original`.
#[cfg(windows)]
fn restore(f: &Found, original: f32) {
    if let Some((now, max)) = reading(f) {
        apply(f, restore_plan(now, max, original));
    }
}

/// Takes the player's own block as the one held, if it is found.
#[cfg(windows)]
fn take_player(img: &Image, mine: &mut Vec<Found>, originals: &mut Vec<f32>) -> bool {
    let Some(f) = player_block(img) else { return false };
    originals.clear();
    originals.push(reading(&f).map_or(100.0, |(_, max)| max));
    mine.clear();
    mine.push(f);
    true
}

#[cfg(windows)]
fn run() {
    let Some(img) = IMAGE.get() else { return };
    let mut objects: Vec<Found> = Vec::new();
    let mut last: Vec<Reading> = Vec::new();
    let mut mine: Vec<Found> = Vec::new();
    // The full health each of `mine` had when it was taken.
    let mut originals: Vec<f32> = Vec::new();
    let mut was_on = false;
    let mut last_poll = Instant::now();
    // When `last` (the readings compared with) was taken, and when a drop
    // was first seen since (`None`: none yet).
    let mut taken = Instant::now();
    let mut first_drop: Option<Instant> = None;
    // When the player's own block was last looked for (it is tried before
    // the search of all memory, and again now and then while waiting).
    let mut tried_player: Option<Instant> = None;
    loop {
        // The menu's Heal is godmode's to do (no script commands). Its own
        // counter: the other picks stay in the shared queue for the script
        // commands' executor (taking them all here lost them).
        if take_heal() {
            if mine.is_empty() || !mine.iter().all(|f| alive(img, f)) {
                tried_player = Some(Instant::now());
                if take_player(img, &mut mine, &mut originals) {
                    objects.clear();
                }
            }
            if !mine.is_empty() && mine.iter().all(|f| alive(img, f)) {
                for (f, &original) in mine.iter().zip(&originals) {
                    heal(f, original);
                }
                set_status("Healed");
            } else {
                set_status("Heal: switch Godmode on and get hurt once, so it finds your health");
            }
        }
        set_health_known(!mine.is_empty());
        let on = victory_gpu::modmenu::godmode();
        if !on {
            if was_on {
                for (f, &original) in mine.iter().zip(&originals) {
                    if alive(img, f) {
                        restore(f, original);
                    }
                }
                set_status(if mine.is_empty() { "Godmode off" } else { "Godmode off (your health stays known)" });
                set_godmode_note("");
            }
            was_on = false;
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        was_on = true;
        // Held: write full health; if an object is gone, find them again.
        if !mine.is_empty() {
            if mine.iter().all(|f| alive(img, f)) {
                set_godmode_note("Holding");
                for f in &mine {
                    hold(img, f);
                }
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
            eprintln!("godmode        the player's objects are gone; finding them again");
            mine.clear();
            originals.clear();
            objects.clear();
        }
        // The player's own block, from its character: at once, no hit needed
        // (tried again every second while the search waits for a hit).
        if tried_player.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            tried_player = Some(Instant::now());
            if take_player(img, &mut mine, &mut originals) {
                objects.clear();
                set_status("Godmode on: your health is held");
                continue;
            }
        }
        if objects.is_empty() {
            set_status("Godmode: finding health in memory (a minute or two)...");
            set_godmode_note("Searching");
            let began = Instant::now();
            objects = find_all(img);
            eprintln!("godmode        search took {:.0} s", began.elapsed().as_secs_f64());
            if objects.is_empty() {
                set_status("Godmode: no health found in memory; switch it off and on to try again");
                // Wait for the switch to be turned off and on again.
                while victory_gpu::modmenu::godmode() {
                    std::thread::sleep(Duration::from_millis(100));
                }
                continue;
            }
            last = objects.iter().map(reading).collect();
            set_status("Godmode armed: the next time you get hurt it takes your health and holds it");
            set_godmode_note("Waiting for a hit");
            last_poll = Instant::now();
            taken = Instant::now();
            first_drop = None;
        }
        if last_poll.elapsed() >= Duration::from_millis(50) {
            last_poll = Instant::now();
            let now: Vec<Reading> = objects.iter().map(reading).collect();
            let any_drop = last.iter().zip(&now).any(|(b, a)| {
                matches!((b, a), (Some((bh, bm)), Some((ah, am))) if plausible(*bh, *bm) && plausible(*ah, *am) && bm == am && ah < bh)
            });
            if first_drop.is_none() && any_drop {
                first_drop = Some(Instant::now());
            }
            let settled = first_drop.is_some_and(|t| t.elapsed() >= Duration::from_millis(300));
            if !settled {
                // Nothing to judge yet; follow healing and the like slowly.
                if first_drop.is_none() && taken.elapsed() >= Duration::from_secs(2) {
                    last = now;
                    taken = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            first_drop = None;
            let kinds: Vec<usize> = objects.iter().map(|f| f.kind).collect();
            if let Some(which) = hurt(&last, &now).and_then(|d| choose(&kinds, &now, &d)) {
                mine = which.iter().map(|&i| objects[i]).collect();
                originals = mine.iter().map(|f| reading(f).map_or(100.0, |(_, max)| max)).collect();
                for f in &mine {
                    eprintln!(
                        "godmode        yours: {} at {:#x}, health {:?} of {:?}",
                        KINDS[f.kind].name,
                        f.at,
                        read_f32(f.at + KINDS[f.kind].health),
                        read_f32(f.at + KINDS[f.kind].max)
                    );
                }
                set_status(&format!("Godmode on ({} health values held)", mine.len()));
                continue;
            }
            eprintln!("godmode        a drop that was not one character's; waiting for the next hit");
            last = now;
            taken = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The search's kinds, by name (for the log and tests).
pub fn kind_names() -> Vec<&'static str> {
    KINDS.iter().map(|k| k.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_players_block_is_found_in_its_character_or_pointed_to() {
        let base = 0x7ff0_0000_0000u64;
        let (table, second) = (base + KINDS[0].table as u64, base + KINDS[0].second.1 as u64);
        let tables = [table];
        let seconds = [(KINDS[0].second.0, second)];
        let object = 0x10_0000usize;
        // A block embedded at +0x68, and a pointer at +0x200 to another.
        let mut bytes = vec![0u8; 0x400];
        bytes[0x68..0x70].copy_from_slice(&table.to_le_bytes());
        bytes[0x78..0x80].copy_from_slice(&second.to_le_bytes());
        bytes[0x200..0x208].copy_from_slice(&0x55_0000u64.to_le_bytes());
        // Pointers that are not to blocks, odd ones and into the object are skipped.
        bytes[0x208..0x210].copy_from_slice(&0x66_0000u64.to_le_bytes());
        bytes[0x210..0x218].copy_from_slice(&0x55_0001u64.to_le_bytes());
        bytes[0x218..0x220].copy_from_slice(&((object + 0x68) as u64).to_le_bytes());
        let is_block = |at: usize| (at == 0x55_0000).then_some(0);
        let found = blocks_of(object, &bytes, &tables, &seconds, is_block);
        assert_eq!(found, vec![Found { at: object + 0x68, kind: 0 }, Found { at: 0x55_0000, kind: 0 }]);
    }

    #[test]
    fn health_and_full_health_must_look_like_ones() {
        assert!(plausible(149.9, 170.0));
        assert!(plausible(170.0, 170.0));
        assert!(!plausible(0.0, 170.0), "dead is not held");
        assert!(!plausible(200.0, 170.0));
        assert!(!plausible(1.0, 0.5));
        assert!(!plausible(f32::NAN, 170.0));
        assert!(!plausible(10.0, 1e9));
    }

    #[test]
    fn one_hit_names_the_players_objects() {
        let before = vec![Some((170.0, 170.0)), Some((200.0, 200.0)), Some((170.0, 170.0)), None, Some((50.0, 200.0))];
        let after = vec![Some((150.0, 170.0)), Some((200.0, 200.0)), Some((150.0, 170.0)), Some((1.0, 200.0)), Some((50.0, 200.0))];
        assert_eq!(hurt(&before, &after), Some(vec![0, 2]));
        // Nothing dropped, or too many at once (a fight): no answer yet.
        assert_eq!(hurt(&before, &before), None);
        let many_before = vec![Some((100.0, 200.0)); 6];
        let many_after = vec![Some((90.0, 200.0)); 6];
        assert_eq!(hurt(&many_before, &many_after), None);
        // A drop to 0 (a death, or a freed object) is not a hit.
        assert_eq!(hurt(&[Some((100.0, 200.0))], &[Some((0.0, 200.0))]), None);
    }

    #[test]
    fn the_player_is_the_one_block_that_dropped() {
        let kinds = [0, 0, 0];
        let after = [Some((149.9, 170.0)), Some((80.0, 200.0)), None];
        assert_eq!(choose(&kinds, &after, &[0]), Some(vec![0]));
        // Two blocks hurt at once (a fight): no answer yet.
        assert_eq!(choose(&kinds, &after, &[0, 1]), None);
        // Nothing, or only an unreadable one: no answer.
        assert_eq!(choose(&kinds, &after, &[]), None);
        assert_eq!(choose(&kinds, &after, &[2]), None);
    }

    #[test]
    fn freed_memory_that_changes_is_not_a_hit() {
        // What the first try took for the player: tiny values left in freed memory.
        let before = vec![Some((3.1e-38, 9.757_524e-38)), Some((170.0, 170.0))];
        let after = vec![Some((2.389_461e-38, 9.757_524e-38)), Some((170.0, 170.0))];
        assert_eq!(hurt(&before, &after), None);
        // Full health that changed with it (memory reused) is not one either.
        assert_eq!(hurt(&[Some((170.0, 170.0))], &[Some((120.0, 900.0))]), None);
    }

    #[test]
    fn blocks_are_found_by_both_words_on_8_byte_places() {
        let (first, second) = (0x7FF0_0000_1234_u64, 0x7FF0_0000_5678_u64);
        let mut bytes = vec![0u8; 96];
        // A block: both words.
        bytes[8..16].copy_from_slice(&first.to_le_bytes());
        bytes[24..32].copy_from_slice(&second.to_le_bytes());
        // The first word alone, its second wrong: not a block.
        bytes[40..48].copy_from_slice(&first.to_le_bytes());
        // Not on an 8-byte place.
        bytes[60..68].copy_from_slice(&first.to_le_bytes());
        // Its second word past the end of what was read: kept for later.
        bytes[88..96].copy_from_slice(&first.to_le_bytes());
        let mut out = Vec::new();
        find_tables(0x1000, &bytes, &[first], &[(0x10, second)], &mut out);
        assert_eq!(out, vec![Found { at: 0x1008, kind: 0 }, Found { at: 0x1058, kind: 0 }]);
    }

    #[test]
    fn holding_raises_both_and_letting_go_puts_full_health_back() {
        assert_eq!(hold_plan(120.0, 170.0), (Some(BIG), Some(BIG)));
        assert_eq!(hold_plan(BIG, BIG), (None, None), "already held");
        assert_eq!(hold_plan(4000.0, BIG), (None, Some(BIG)), "after a hit");
        assert_eq!(hold_plan(0.0, 170.0), (None, None), "dead: left alone");
        assert_eq!(hold_plan(f32::NAN, 170.0), (None, None));
        assert_eq!(restore_plan(BIG, BIG, 170.0), (Some(170.0), Some(170.0)));
        assert_eq!(restore_plan(100.0, BIG, 170.0), (Some(170.0), None), "health under the old full stays");
        assert_eq!(restore_plan(150.0, 170.0, 170.0), (None, None));
    }

    #[test]
    fn the_kinds_are_the_ones_the_search_found() {
        assert_eq!(kind_names(), vec!["health block"]);
        let k = KINDS[0];
        assert_eq!((k.table, k.second, k.health, k.max), (0x8D_CC90, (0x10, 0x8D_D160), 0x28, 0x20));
    }
}
