//! Finding the title in a loader's process and hooking it: its image, its imports (bound by the loader),
//! victory.exe's key reads, and the game's window.
//!
//! Loaders map the title in different ways: foxhound and its kin write a prepared copy (`victory-image-*.dll`,
//! its import directory emptied, as the loader binds the imports itself) and load it as a module; others map
//! it by hand. What they share: victory.exe is started with the title's executable (or its folder) on its
//! command line. So the title is the image in memory with that file's size and build stamp, and its import
//! slots are where that file's import table says.

use std::cell::Cell;
use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicIsize, AtomicUsize, Ordering};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
    GetModuleHandleExW, GetModuleHandleW,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_MAPPED, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, PAGE_READWRITE, VirtualProtect,
    VirtualQuery,
};
use windows_sys::Win32::System::Performance::QueryPerformanceFrequency;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetClientRect, GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible,
};

/// The title's image as the loader mapped it, and the executable it came from (when the command line
/// names it).
pub struct Image {
    pub base: usize,
    pub size: usize,
    file: Option<PathBuf>,
}

/// victory*.exe (the loaders' program), or any program with `UNKNOWN_MENU=1`.
pub fn is_loader() -> bool {
    if std::env::var_os("UNKNOWN_MENU").is_some_and(|v| v == "1") {
        return true;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
        .is_some_and(|n| n.starts_with("victory"))
}

/// Reads our own memory without faulting: false where a page cannot be read.
fn read(at: usize, into: &mut [u8]) -> bool {
    let mut got = 0usize;
    // SAFETY: a read of our own process into our buffer.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const c_void, into.as_mut_ptr().cast(), into.len(), &mut got) };
    ok != 0 && got == into.len()
}

fn read_u64(at: usize) -> Option<u64> {
    let mut b = [0u8; 8];
    read(at, &mut b).then(|| u64::from_le_bytes(b))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// An x64 PE's headers (the first 4 KB): its SizeOfImage, build stamp and where its optional header starts.
struct Headers {
    size: usize,
    stamp: u32,
    optional: usize,
}

fn headers(h: &[u8]) -> Option<Headers> {
    if u16_at(h, 0)? != 0x5A4D {
        return None;
    }
    let nt = u32_at(h, 0x3C)? as usize;
    if nt > 0x800 || u32_at(h, nt)? != 0x4550 || u16_at(h, nt + 4)? != 0x8664 || u16_at(h, nt + 24)? != 0x20B {
        return None;
    }
    Some(Headers { size: u32_at(h, nt + 24 + 56)? as usize, stamp: u32_at(h, nt + 8)?, optional: nt + 24 })
}

fn headers_at(base: usize) -> Option<Headers> {
    let mut h = vec![0u8; 0x1000];
    read(base, &mut h).then(|| headers(&h)).flatten()
}

fn file_headers(path: &Path) -> Option<(Headers, Vec<u8>)> {
    let mut h = vec![0u8; 0x1000];
    File::open(path).ok()?.read_exact(&mut h).ok()?;
    Some((headers(&h)?, h))
}

/// Whether the victory.exe this runs in has Unknown Menu built in (the loader patch): its window title, in
/// UTF-16, is in the program.
pub fn exe_has_menu() -> bool {
    // SAFETY: a plain query for our own program.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let Some(h) = headers_at(base) else { return false };
    // SAFETY: our own program, mapped for the whole run.
    let Some(bytes) = (unsafe { victory_loader::image_bytes(base, h.size) }) else { return false };
    let marker: Vec<u8> = "Unknown Menu".encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(marker.len()).any(|w| w == marker.as_slice())
}

/// The executables the command line names (a file, or the .exe files of a folder), with their headers.
fn named_executables() -> Vec<(PathBuf, Headers)> {
    let me = std::env::current_exe().ok();
    let is_exe = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && me.as_deref() != Some(p);
    let mut out = Vec::new();
    for arg in std::env::args_os().skip(1) {
        let p = PathBuf::from(arg);
        let files: Vec<PathBuf> = if p.is_dir() {
            std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| is_exe(f)).collect()
        } else if p.is_file() && is_exe(&p) {
            vec![p]
        } else {
            Vec::new()
        };
        out.extend(files.into_iter().filter_map(|f| file_headers(&f).map(|(h, _)| (f, h))));
    }
    out
}

/// A module's file name, lower case.
fn module_name(base: usize) -> Option<String> {
    let mut module = std::ptr::null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: plain queries; with FROM_ADDRESS the name is an address.
    if unsafe { GetModuleHandleExW(flags, base as *const u16, &mut module) } == 0 {
        return None;
    }
    let mut name = [0u16; 520];
    let n = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    let path = PathBuf::from(String::from_utf16_lossy(&name[..n.min(name.len())]));
    Some(path.file_name()?.to_string_lossy().to_ascii_lowercase())
}

/// The title's image: the image in memory (not a plain view of a file) with the size and build stamp of an
/// executable the command line names; without one named, a prepared image (`victory-image-*.dll`) or an
/// image of 64 MB or more that no module holds.
fn find_image(named: &[(PathBuf, Headers)]) -> Option<Image> {
    let mut at = 0x10000usize;
    while at < 0x7FFF_FFFF_0000 {
        // SAFETY: a query about our own address space.
        let mut info = unsafe { std::mem::zeroed::<MEMORY_BASIC_INFORMATION>() };
        if unsafe { VirtualQuery(at as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let base = info.BaseAddress as usize;
        let readable = info.Protect != 0 && info.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0;
        if info.State == MEM_COMMIT
            && info.AllocationBase as usize == base
            && info.Type != MEM_MAPPED
            && readable
            && let Some(h) = headers_at(base)
        {
            if let Some((file, _)) = named.iter().find(|(_, n)| n.size == h.size && n.stamp == h.stamp) {
                return Some(Image { base, size: h.size, file: Some(file.clone()) });
            }
            if named.is_empty() && h.size >= 64 << 20 {
                let name = module_name(base);
                if name.as_deref().is_none_or(|n| n.starts_with("victory-image")) {
                    return Some(Image { base, size: h.size, file: None });
                }
            }
        }
        at = (base + info.RegionSize).max(at + 0x1000);
    }
    None
}

pub fn wait_for_image() -> Image {
    let named = named_executables();
    loop {
        if let Some(image) = find_image(&named) {
            return image;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Walks an import table to function `name`: the RVA of its slot and the value the file has there. `bytes`
/// reads `len` bytes at an RVA.
fn walk_imports(directory: usize, name: &[u8], bytes: &dyn Fn(usize, usize) -> Option<Vec<u8>>) -> Option<(usize, u64)> {
    if directory == 0 {
        return None;
    }
    let mut want = name.to_vec();
    want.push(0);
    for d in 0..4096 {
        let entry = bytes(directory + d * 20, 20)?;
        let (lookup, first) = (u32_at(&entry, 0)? as usize, u32_at(&entry, 16)? as usize);
        if lookup == 0 && first == 0 {
            break;
        }
        let names = if lookup != 0 { lookup } else { first };
        for i in 0..8192 {
            let thunk = u64::from_le_bytes(bytes(names + i * 8, 8)?.try_into().ok()?);
            if thunk == 0 {
                break;
            }
            if thunk >> 63 != 0 {
                continue;
            }
            if bytes(thunk as usize + 2, want.len()).is_some_and(|got| got == want) {
                return Some((first + i * 8, thunk));
            }
        }
    }
    None
}

/// The import directory's RVA: data directory 1 of a PE32+ optional header (which start at its byte 112).
fn import_directory(h: &[u8], optional: usize) -> usize {
    u32_at(h, optional + 112 + 8).unwrap_or(0) as usize
}

/// Function `name`'s import slot in an image in memory, by its own import table.
fn import_in_memory(base: usize, name: &[u8]) -> Option<(usize, u64)> {
    let mut h = vec![0u8; 0x1000];
    if !read(base, &mut h) {
        return None;
    }
    let optional = headers(&h)?.optional;
    let at = |rva: usize, len: usize| {
        let mut b = vec![0u8; len];
        read(base + rva, &mut b).then_some(b)
    };
    walk_imports(import_directory(&h, optional), name, &at).map(|(rva, thunk)| (base + rva, thunk))
}

/// Function `name`'s import slot by the import table of the executable on disk (RVAs read through its
/// section table).
fn import_in_file(path: &Path, name: &[u8]) -> Option<(usize, u64)> {
    let (headers, h) = file_headers(path)?;
    let nt = u32_at(&h, 0x3C)? as usize;
    let count = u16_at(&h, nt + 6)? as usize;
    let table = headers.optional + u16_at(&h, nt + 20)? as usize;
    let sections: Vec<(usize, usize, usize)> = (0..count)
        .filter_map(|i| {
            let s = table + i * 40;
            let (virtual_size, va, raw_size, raw) = (u32_at(&h, s + 8)?, u32_at(&h, s + 12)?, u32_at(&h, s + 16)?, u32_at(&h, s + 20)?);
            Some((va as usize, virtual_size.max(raw_size) as usize, raw as usize))
        })
        .collect();
    let file = std::cell::RefCell::new(File::open(path).ok()?);
    let at = |rva: usize, len: usize| {
        let &(va, _, raw) = sections.iter().find(|(va, size, _)| (*va..va + size).contains(&rva))?;
        let mut b = vec![0u8; len];
        let mut f = file.borrow_mut();
        f.seek(SeekFrom::Start((raw + rva - va) as u64)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    walk_imports(import_directory(&h, headers.optional), name, &at)
}

/// The slot of the title's import `name`, once the loader has bound it: by the image's own import table, or
/// (foxhound empties it) by the executable's.
pub fn wait_for_import(image: &Image, name: &[u8]) -> Option<usize> {
    let (slot, unbound) = import_in_memory(image.base, name)
        .or_else(|| image.file.as_deref().and_then(|f| import_in_file(f, name)).map(|(rva, thunk)| (image.base + rva, thunk)))?;
    loop {
        let now = read_u64(slot)?;
        if now != 0 && now != unbound && !(image.base..image.base + image.size).contains(&(now as usize)) {
            return Some(slot);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Puts `to` in an import slot in one 8-byte write (threads may be calling through it); the old value.
fn patch_slot(slot: usize, to: usize) -> usize {
    let mut before = 0u32;
    // SAFETY: an import slot of a mapped image; its protection is put back.
    unsafe {
        if VirtualProtect(slot as *const c_void, 8, PAGE_READWRITE, &mut before) == 0 {
            return 0;
        }
        let old = AtomicUsize::from_ptr(slot as *mut usize).swap(to, Ordering::SeqCst);
        VirtualProtect(slot as *const c_void, 8, before, &mut before);
        old
    }
}

static TITLE_CLOCK: AtomicUsize = AtomicUsize::new(0);
static CLOCK_LAST: AtomicI64 = AtomicI64::new(0);
static CLOCK_STEP: AtomicI64 = AtomicI64::new(i64::MAX);

thread_local! {
    static IN_CLOCK: Cell<bool> = const { Cell::new(false) };
}

/// The title's QueryPerformanceCounter, through us: at most every 10 ms, the thread that reads the clock
/// (one of the title's) posts the menu's work (`spawn::on_title_thread`, as a loader's input code does).
extern "system" fn title_clock(count: *mut i64) -> i32 {
    // SAFETY: the function the slot held, with its own signature.
    let real = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(*mut i64) -> i32>(TITLE_CLOCK.load(Ordering::Relaxed)) };
    let ok = unsafe { real(count) };
    if ok != 0 && !count.is_null() {
        // SAFETY: the caller's counter, just written.
        let now = unsafe { count.read() };
        let last = CLOCK_LAST.load(Ordering::Relaxed);
        if now.wrapping_sub(last) >= CLOCK_STEP.load(Ordering::Relaxed)
            && CLOCK_LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
            && !IN_CLOCK.with(|c| c.replace(true))
        {
            victory_hle::modules::spawn::on_title_thread();
            IN_CLOCK.with(|c| c.set(false));
        }
    }
    ok
}

pub fn hook_title_clock(slot: usize) {
    let mut frequency = 0i64;
    // SAFETY: a plain query.
    unsafe { QueryPerformanceFrequency(&mut frequency) };
    CLOCK_STEP.store((frequency / 100).max(1), Ordering::Relaxed);
    let Some(real) = read_u64(slot) else { return };
    TITLE_CLOCK.store(real as usize, Ordering::Relaxed);
    patch_slot(slot, title_clock as extern "system" fn(*mut i64) -> i32 as usize);
}

static REAL_KEYS: AtomicUsize = AtomicUsize::new(0);

/// victory.exe's GetAsyncKeyState, through us: the menu's keys read as up while they are the menu's.
extern "system" fn keys(key: i32) -> i16 {
    if (0..256).contains(&key) && victory_gpu::modmenu::swallows(key as u8) {
        return 0;
    }
    // SAFETY: the function the slot held, with its own signature.
    unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(i32) -> i16>(REAL_KEYS.load(Ordering::Relaxed))(key) }
}

/// Hooks victory.exe's own GetAsyncKeyState import (the keyboard its input code reads for the title).
pub fn hook_keys() -> bool {
    // SAFETY: a plain query for our own program.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let Some((slot, _)) = import_in_memory(base, b"GetAsyncKeyState") else { return false };
    let Some(real) = read_u64(slot) else { return false };
    REAL_KEYS.store(real as usize, Ordering::Relaxed);
    patch_slot(slot, keys as extern "system" fn(i32) -> i16 as usize) != 0
}

/// The menu's own windows, and consoles: never the game's.
const NOT_THE_GAME: [&str; 4] = ["VictoryModMenu", "victory mod marker", "ConsoleWindowClass", "PseudoConsoleWindow"];

struct Search {
    pid: u32,
    best: isize,
    area: i64,
}

unsafe extern "system" fn each_window(hwnd: HWND, search: LPARAM) -> i32 {
    // SAFETY: our `Search`, for the length of EnumWindows.
    let search = unsafe { &mut *(search as *mut Search) };
    let mut pid = 0u32;
    // SAFETY: plain queries about a window EnumWindows gave us.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid != search.pid || unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) } as usize;
    let class = String::from_utf16_lossy(&class[..n.min(class.len())]);
    if NOT_THE_GAME.contains(&class.as_str()) {
        return 1;
    }
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(hwnd, &mut r) };
    let area = i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
    if area > search.area {
        (search.best, search.area) = (hwnd as isize, area);
    }
    1
}

static GAME_WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Our process's largest visible window that is not the menu's or a console: the game's.
fn game_window() -> isize {
    // SAFETY: a plain query.
    let mut search = Search { pid: unsafe { GetCurrentProcessId() }, best: 0, area: 0 };
    // SAFETY: the callback reads `search` only during the call.
    unsafe { EnumWindows(Some(each_window), &mut search as *mut Search as LPARAM) };
    search.best
}

pub fn game_in_front() -> bool {
    let game = GAME_WINDOW.load(Ordering::Relaxed);
    // SAFETY: a plain query.
    game != 0 && unsafe { GetForegroundWindow() } as isize == game
}

/// Hands the game's window to the menu, and again whenever it changes (a new window after a display mode
/// change): every half second, for the rest of the run.
pub fn follow_window() {
    loop {
        let found = game_window();
        if found != 0 && found != GAME_WINDOW.load(Ordering::Relaxed) {
            GAME_WINDOW.store(found, Ordering::Relaxed);
            victory_gpu::set_game_window(found);
            eprintln!("unknown menu   the game's window found; F8 opens the menu");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
