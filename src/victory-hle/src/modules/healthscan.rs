//! The health search (`VICTORY_HEALTH_SCAN=1`, with the mod menu on;
//! `docs/mod-menu.md`): finds the player's health in the title's memory the
//! way a memory scanner does, driven from the menu's "Find health" page.
//!
//! - **Start** (at full health): every 4-byte float in the process's readable
//!   private memory that is a whole number from 20 to 5,000 (health in the
//!   engine's earlier titles), or exactly 1.0 (health as a share of full), is
//!   noted with its value.
//! - **I lost / I gained / didn't change**: only the noted values that went
//!   down (and are above 0), up, or stayed the same since the last step are
//!   kept.
//! - **Lock**: with at most 32 left, each is written back to its value at the
//!   start every 8 ms (the menu's godmode switch does the same while on). With
//!   250 locked in the first try, one of them was something else the game
//!   needed and the process crashed; health was not among them.
//! - **Save**: `healthscan.txt` in `VICTORY_HEALTH_SCAN_DIR` (else the
//!   working folder): each value's address, value now and at the start, the
//!   512 bytes around it with the 8-byte values that point into the title's
//!   image named by offset, the likely start of the object it is in (the
//!   nearest table pointer before it), and the title's global variables that
//!   point at that object (a path to it that holds in every run).
//!
//! Memory is read through `ReadProcessMemory`, so a range freed meanwhile
//! fails instead of faulting. Read-only pages are read too: the loader keeps
//! much of the title's memory read-only between the title's writes (its write
//! guards, `victory-gpu` `watch`), and in the second try the player's health
//! was not found while only writable pages were read (a copy of it, the
//! share of full health at +0x170 of an object with table +0x62f8b00, was;
//! holding that one did not stop health falling). Views of files are left
//! out. Before a write, the loader is told (`kernel_will_write`), which opens
//! a guarded page as for the title's own kernel calls.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use victory_gpu::modmenu::{ScanStep, set_status};

/// Whether a value could be full health: a whole number from 20 to 5,000,
/// or exactly 1.0 (a share of full health).
pub fn plausible(v: f32) -> bool {
    v == 1.0 || (v.is_finite() && (20.0..=5000.0).contains(&v) && v.fract() == 0.0)
}

/// The values being followed: addresses (ascending), value at the last
/// step, value at the start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Candidates {
    pub at: Vec<usize>,
    pub now: Vec<f32>,
    pub start: Vec<f32>,
}

impl Candidates {
    pub fn len(&self) -> usize {
        self.at.len()
    }

    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }

    /// Keeps those whose value read now (`None`: could not be read) fits
    /// `step` against the last one; their value now becomes the last.
    pub fn filter(&mut self, read: &[Option<f32>], step: ScanStep) {
        let mut keep = Candidates::default();
        for i in 0..self.at.len() {
            let Some(v) = read.get(i).copied().flatten() else { continue };
            let was = self.now[i];
            let fits = match step {
                ScanStep::Lost => v < was && v > 0.0,
                ScanStep::Gained => v > was,
                ScanStep::Same => v == was,
                _ => true,
            };
            if fits && v.is_finite() {
                keep.at.push(self.at[i]);
                keep.now.push(v);
                keep.start.push(self.start[i]);
            }
        }
        *self = keep;
    }
}

/// The plausible floats in `bytes` (read from `at`, 4-byte aligned).
pub fn collect(at: usize, bytes: &[u8], out: &mut Candidates, cap: usize) {
    for (i, chunk) in bytes.chunks_exact(4).enumerate() {
        let bits = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        // Quick refusal of zero, tiny, huge and negative values.
        let exp = (bits >> 23) & 0xFF;
        if bits != 0x3F80_0000 && (bits >> 31 != 0 || !(131..=139).contains(&exp)) {
            continue;
        }
        let v = f32::from_bits(bits);
        if plausible(v) && out.at.len() < cap {
            out.at.push(at + i * 4);
            out.now.push(v);
            out.start.push(v);
        }
    }
}

/// Most values the start step keeps (16 bytes each).
const CAP: usize = 48_000_000;
/// Most values Lock writes.
pub const LOCK_MAX: usize = 32;
/// At most this many left, each step saves them (`healthscan.txt`).
pub const SAVE_MAX: usize = 256;

struct Image {
    base: usize,
    size: usize,
    data: std::ops::Range<usize>,
    rdata: std::ops::Range<usize>,
}

static IMAGE: OnceLock<Image> = OnceLock::new();
static STATE: Mutex<Candidates> = Mutex::new(Candidates { at: Vec::new(), now: Vec::new(), start: Vec::new() });
static TEST_LOCK: AtomicBool = AtomicBool::new(false);

/// A section's range in the image mapped at `base`, from its headers.
pub(crate) fn section(headers: &[u8], base: usize, name: &[u8]) -> Option<std::ops::Range<usize>> {
    let pe = u32::from_le_bytes(headers.get(0x3C..0x40)?.try_into().ok()?) as usize;
    let count = u16::from_le_bytes(headers.get(pe + 6..pe + 8)?.try_into().ok()?) as usize;
    let optional = u16::from_le_bytes(headers.get(pe + 20..pe + 22)?.try_into().ok()?) as usize;
    let first = pe + 24 + optional;
    for i in 0..count {
        let s = headers.get(first + i * 40..first + i * 40 + 40)?;
        if s[..8].starts_with(name) && s.get(name.len()).is_none_or(|&b| b == 0) {
            let size = u32::from_le_bytes(s[8..12].try_into().ok()?) as usize;
            let rva = u32::from_le_bytes(s[12..16].try_into().ok()?) as usize;
            return Some(base + rva..base + rva + size);
        }
    }
    None
}

/// Starts the search's thread (with `VICTORY_HEALTH_SCAN=1` and the menu on).
///
/// # Safety
///
/// `base` starts the title's image, mapped for `size` bytes.
#[cfg(windows)]
pub unsafe fn install(base: usize, size: usize) {
    if !victory_gpu::modmenu::enabled() || !victory_gpu::modmenu::scan_enabled() {
        return;
    }
    // SAFETY: the caller's contract; the first page holds the headers.
    let Some(headers) = (unsafe { victory_loader::image_bytes(base, 0x1000.min(size)) }) else {
        eprintln!("health scan    the image's headers cannot be read; off");
        return;
    };
    let (Some(data), Some(rdata)) = (section(headers, base, b".data"), section(headers, base, b".rdata")) else {
        eprintln!("health scan    no .data or .rdata section; off");
        return;
    };
    let _ = IMAGE.set(Image { base, size, data, rdata });
    let started = std::thread::Builder::new().name("victory health scan".into()).spawn(|| {
        set_status("Health scan ready: open Find health");
        loop {
            for step in victory_gpu::modmenu::take_scan_steps() {
                let _ = std::panic::catch_unwind(|| run_step(step));
            }
            hold();
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    });
    match started {
        Ok(_) => eprintln!("health scan    on: the menu's Find health page drives it"),
        Err(e) => eprintln!("health scan    no thread ({e}); off"),
    }
}

#[cfg(windows)]
pub(crate) fn read(at: usize, into: &mut [u8]) -> usize {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut got = 0usize;
    // SAFETY: our own buffer; an unreadable range fails.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const _, into.as_mut_ptr().cast(), into.len(), &mut got) };
    if ok == 0 { 0 } else { got }
}

/// The readable committed ranges of the process that are not images or
/// views of files.
#[cfg(windows)]
pub(crate) fn ranges() -> Vec<std::ops::Range<usize>> {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_GUARD, PAGE_NOACCESS,
        PAGE_NOCACHE, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOMBINE, PAGE_WRITECOPY, VirtualQuery,
    };
    use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut out = Vec::new();
    let mut at = 0x10000usize;
    while at < 0x7FFF_FFFF_0000 {
        // SAFETY: a query about our own address space.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let start = info.BaseAddress as usize;
        let end = start + info.RegionSize;
        let wanted = info.State == MEM_COMMIT
            && info.Type != MEM_IMAGE
            && info.Protect & (PAGE_GUARD | PAGE_NOACCESS | PAGE_NOCACHE | PAGE_WRITECOMBINE) == 0
            && info.Protect & (PAGE_READWRITE | PAGE_EXECUTE_READWRITE | PAGE_READONLY | PAGE_WRITECOPY) != 0;
        // A view of a file (the game's archives, for one) is not the title's
        // memory; a view of memory has no file name.
        let file = wanted && info.Type == MEM_MAPPED && {
            let mut name = [0u16; 8];
            // SAFETY: a query into our buffer.
            unsafe { K32GetMappedFileNameW(GetCurrentProcess(), start as *const _, name.as_mut_ptr(), name.len() as u32) != 0 }
        };
        if wanted && !file {
            out.push(start..end);
        }
        at = end;
    }
    out
}

/// Reads each candidate's float now (`None` where it cannot be read).
#[cfg(windows)]
pub(crate) fn read_all(at: &[usize]) -> Vec<Option<f32>> {
    const WINDOW: usize = 1 << 16;
    let mut out = vec![None; at.len()];
    let mut buf = vec![0u8; WINDOW + 4];
    let mut i = 0;
    while i < at.len() {
        let from = at[i];
        let mut j = i;
        while j < at.len() && at[j] + 4 <= from + WINDOW {
            j += 1;
        }
        let len = at[j - 1] + 4 - from;
        let got = read(from, &mut buf[..len]);
        for k in i..j {
            let o = at[k] - from;
            if o + 4 <= got {
                out[k] = Some(f32::from_le_bytes(buf[o..o + 4].try_into().unwrap_or_default()));
            } else {
                // Part of the window was not readable: this one alone.
                let mut one = [0u8; 4];
                if read(at[k], &mut one) == 4 {
                    out[k] = Some(f32::from_le_bytes(one));
                }
            }
        }
        i = j;
    }
    out
}

#[cfg(windows)]
fn run_step(step: ScanStep) {
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    match step {
        ScanStep::Start => {
            TEST_LOCK.store(false, Ordering::Relaxed);
            set_status("Health scan: reading memory...");
            let began = std::time::Instant::now();
            let mut found = Candidates::default();
            let mut buf = vec![0u8; 1 << 22];
            let mut bytes = 0u64;
            for r in ranges() {
                let mut from = r.start;
                while from < r.end && found.len() < CAP {
                    let len = (r.end - from).min(buf.len());
                    let got = read(from, &mut buf[..len]);
                    if got == 0 {
                        break;
                    }
                    collect(from, &buf[..got], &mut found, CAP);
                    bytes += got as u64;
                    from += got;
                }
            }
            let full = found.len() >= CAP;
            eprintln!(
                "health scan    start: {} values in {} MB, {:.0} s{}",
                found.len(),
                bytes >> 20,
                began.elapsed().as_secs_f64(),
                if full { " (cap reached)" } else { "" }
            );
            *state = found;
            set_status(&format!("Health scan: {} values. Take some damage, then 'I lost health'", state.len()));
        }
        ScanStep::Lost | ScanStep::Gained | ScanStep::Same => {
            if state.is_empty() {
                set_status("Health scan: no values; pick Start at full health first");
                return;
            }
            let before = state.len();
            let now = read_all(&state.at);
            state.filter(&now, step);
            eprintln!("health scan    {step:?}: {before} -> {}", state.len());
            let hint = match state.len() {
                0 => "none left; pick Start again at full health".to_owned(),
                n if n <= LOCK_MAX => format!("{n} left: try 'Lock them' and take damage"),
                n => format!("{n} left; keep going (lose health, or stand still and pick 'didn't change')"),
            };
            set_status(&format!("Health scan: {hint}"));
            // Saved at once while few are left: a crash loses nothing.
            if !state.is_empty() && state.len() <= SAVE_MAX {
                save(&state);
            }
        }
        ScanStep::Lock => {
            if state.is_empty() || state.len() > LOCK_MAX {
                set_status(&format!("Health scan: {} values; narrow to {LOCK_MAX} or fewer to lock", state.len()));
                return;
            }
            let on = !TEST_LOCK.fetch_xor(true, Ordering::Relaxed);
            eprintln!("health scan    lock {} on {} values", if on { "on" } else { "off" }, state.len());
            set_status(&format!(
                "Health scan: {} values {}",
                state.len(),
                if on { "locked: take damage to test" } else { "unlocked" }
            ));
        }
        ScanStep::Save => {
            if save(&state) {
                set_status(&format!("Health scan: {} values saved", state.len()));
            } else {
                set_status("Health scan: not saved");
            }
        }
    }
}

/// Writes `describe`'s text to `healthscan.txt`; whether it was written.
#[cfg(windows)]
fn save(state: &Candidates) -> bool {
    let dir = std::env::var_os("VICTORY_HEALTH_SCAN_DIR").map(std::path::PathBuf::from).unwrap_or_default();
    let path = dir.join("healthscan.txt");
    let ok = std::fs::write(&path, describe(state)).is_ok();
    eprintln!("health scan    saved {} values to {} ({})", state.len(), path.display(), if ok { "ok" } else { "failed" });
    ok
}

/// Writes the values back to their start values while locked ("Lock them"),
/// on writable pages only, and only where the value there still looks like
/// health ([`still_health`]).
///
/// It used to hold them whenever the menu's godmode was on as well: the
/// places of an earlier scan, never looked at again, written every 8 ms;
/// once their objects are freed and the memory used for something else,
/// that writes into it (a lock of 250 values crashed the game). Godmode
/// holds health its own way now (`modules::godmode`).
#[cfg(windows)]
fn hold() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualQuery};
    if !TEST_LOCK.load(Ordering::Relaxed) {
        return;
    }
    let Ok(state) = STATE.try_lock() else { return };
    if state.is_empty() || state.len() > LOCK_MAX {
        return;
    }
    for (&at, &v) in state.at.iter().zip(&state.start) {
        // A page the loader guards is opened as for the title's kernel calls.
        victory_gpu::kernel_will_write(at, 4);
        // SAFETY: a query; then a write of 4 bytes to a committed, writable page.
        unsafe {
            let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            if VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
                continue;
            }
            if info.State == MEM_COMMIT
                && info.Protect & (PAGE_READWRITE | PAGE_EXECUTE_READWRITE) != 0
                && still_health(std::ptr::read_volatile(at as *const f32), v)
            {
                std::ptr::write_volatile(at as *mut f32, v);
            }
        }
    }
}

/// Whether a locked place's value `now` still looks like the health it was
/// locked at (`start`): a number from 1 to the most a health of the scan
/// could be (5,000; the scan took whole numbers from 20 and exactly 1.0), or
/// its start value. Memory freed and used for something else reads as
/// pointers, flags or tiny and huge floats.
pub fn still_health(now: f32, start: f32) -> bool {
    now == start || (now.is_finite() && (1.0..=5000.0).contains(&now))
}

/// The text `Save` writes.
#[cfg(windows)]
fn describe(state: &Candidates) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let Some(img) = IMAGE.get() else { return out };
    let _ = writeln!(out, "# {} values; image at {:#x}", state.len(), img.base);
    let name = |q: u64| -> String {
        let q = q as usize;
        if (img.base..img.base + img.size).contains(&q) { format!("+{:x}", q - img.base) } else { format!("{q:x}") }
    };
    let mut bases = Vec::new();
    for (i, &at) in state.at.iter().enumerate().take(SAVE_MAX) {
        let _ = writeln!(out, "value {at:#x} now {} start {}", state.now[i], state.start[i]);
        let from = (at & !7).saturating_sub(0x100);
        let mut around = [0u8; 0x200];
        let got = read(from, &mut around);
        for (k, q) in around[..got].chunks_exact(8).enumerate() {
            let q = u64::from_le_bytes(q.try_into().unwrap_or_default());
            let _ = writeln!(out, "  {:#x} {}", from + k * 8, name(q));
        }
        // The object's likely start: the nearest pointer into .rdata (its
        // table of functions) at or before the value, within 0x2000.
        let mut back = [0u8; 0x2000];
        let start = (at & !7).saturating_sub(0x2000 - 8);
        let got = read(start, &mut back);
        let mut base = None;
        for k in (0..got / 8).rev() {
            let q = u64::from_le_bytes(back[k * 8..k * 8 + 8].try_into().unwrap_or_default()) as usize;
            if img.rdata.contains(&q) {
                base = Some((start + k * 8, q));
                break;
            }
        }
        if let Some((b, table)) = base {
            let _ = writeln!(out, "  object at {b:#x} (value at +{:#x}), table +{:x}", at - b, table - img.base);
            bases.push(b);
        }
    }
    // Globals of the title that point at those objects, or at most 0x400
    // before them (a structure that holds the object).
    let len = img.data.end - img.data.start;
    let mut data = vec![0u8; len];
    let got = read(img.data.start, &mut data);
    for b in bases {
        for (k, q) in data[..got].chunks_exact(8).enumerate() {
            let q = u64::from_le_bytes(q.try_into().unwrap_or_default()) as usize;
            if q == b {
                let _ = writeln!(out, "global +{:x} -> object {b:#x}", img.data.start + k * 8 - img.base);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A locked place is written only while its value still looks like a
    /// health: not where the memory now holds something else.
    #[test]
    fn a_lock_writes_only_where_health_still_is() {
        for now in [170.0, 1.0, 5000.0, 42.5] {
            assert!(still_health(now, 170.0), "{now}");
        }
        assert!(still_health(9000.0, 9000.0), "its own start value");
        for now in [0.0, 0.5, 1e-40, -170.0, 5000.5, 1e30, f32::NAN, f32::INFINITY, f32::from_bits(0x0000_0009)] {
            assert!(!still_health(now, 170.0), "{now}");
        }
    }

    #[test]
    fn plausible_values_are_whole_and_in_range() {
        for v in [1.0, 20.0, 100.0, 200.0, 328.0, 5000.0] {
            assert!(plausible(v), "{v}");
        }
        for v in [0.0, 0.5, 2.0, 19.0, 200.5, -200.0, -1.0, 5001.0, f32::NAN, f32::INFINITY] {
            assert!(!plausible(v), "{v}");
        }
    }

    #[test]
    fn collect_takes_aligned_plausible_floats_and_keeps_to_the_cap() {
        let values = [0.0f32, 200.0, 1.5, 328.0, -200.0, 1e9, 100.0, 1.0];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut c = Candidates::default();
        collect(0x1000, &bytes, &mut c, 10);
        assert_eq!(c.at, vec![0x1004, 0x100C, 0x1018, 0x101C]);
        assert_eq!(c.now, vec![200.0, 328.0, 100.0, 1.0]);
        let mut c = Candidates::default();
        collect(0x1000, &bytes, &mut c, 2);
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn the_quick_refusal_keeps_every_plausible_value() {
        // Every whole number in range passes the exponent check.
        for n in 20..=5000 {
            let mut c = Candidates::default();
            collect(0, &(n as f32).to_le_bytes(), &mut c, 1);
            assert_eq!(c.len(), 1, "{n}");
        }
    }

    #[test]
    fn steps_narrow_the_values_down() {
        let mut c = Candidates { at: vec![1, 2, 3, 4, 5], now: vec![200.0; 5], start: vec![200.0; 5] };
        c.filter(&[Some(150.0), Some(200.0), Some(250.0), None, Some(0.0)], ScanStep::Lost);
        assert_eq!((c.at.clone(), c.now.clone()), (vec![1], vec![150.0]));
        assert_eq!(c.start, vec![200.0], "the start value stays");
        let mut c = Candidates { at: vec![1, 2, 3], now: vec![100.0; 3], start: vec![200.0; 3] };
        c.filter(&[Some(100.0), Some(120.0), Some(90.0)], ScanStep::Same);
        assert_eq!(c.at, vec![1]);
        let mut c = Candidates { at: vec![1, 2, 3], now: vec![100.0; 3], start: vec![200.0; 3] };
        c.filter(&[Some(100.0), Some(120.0), Some(90.0)], ScanStep::Gained);
        assert_eq!((c.at, c.now), (vec![2], vec![120.0]));
    }

    #[test]
    fn sections_are_found_by_exact_name() {
        let mut image = vec![0u8; 0x400];
        image[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        image[0x86..0x88].copy_from_slice(&2u16.to_le_bytes());
        image[0x94..0x96].copy_from_slice(&0xF0u16.to_le_bytes());
        let first = 0x80 + 24 + 0xF0;
        image[first..first + 6].copy_from_slice(b".rdata");
        image[first + 8..first + 12].copy_from_slice(&0x100u32.to_le_bytes());
        image[first + 12..first + 16].copy_from_slice(&0x2000u32.to_le_bytes());
        let second = first + 40;
        image[second..second + 5].copy_from_slice(b".data");
        image[second + 8..second + 12].copy_from_slice(&0x300u32.to_le_bytes());
        image[second + 12..second + 16].copy_from_slice(&0x5000u32.to_le_bytes());
        assert_eq!(section(&image, 0x1000_0000, b".data"), Some(0x1000_5000..0x1000_5300));
        assert_eq!(section(&image, 0x1000_0000, b".rdata"), Some(0x1000_2000..0x1000_2100));
        assert_eq!(section(&image, 0x1000_0000, b".text"), None);
    }

    /// The candidates' values are read back from memory of our own.
    #[cfg(windows)]
    #[test]
    fn values_are_read_back_from_memory() {
        let values: Vec<f32> = (0..20_000).map(|i| i as f32).collect();
        let at: Vec<usize> = [0usize, 7, 5000, 19_999].iter().map(|&i| values.as_ptr() as usize + i * 4).collect();
        assert_eq!(read_all(&at), vec![Some(0.0), Some(7.0), Some(5000.0), Some(19_999.0)]);
        assert_eq!(read_all(&[8]), vec![None], "an address nothing is mapped at");
    }
}
