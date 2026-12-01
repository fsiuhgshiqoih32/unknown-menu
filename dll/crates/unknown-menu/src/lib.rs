//! Unknown Menu as a DLL: `xinput1_4.dll` beside a VIctory-family loader's `victory.exe`.
//!
//! victory.exe imports the XInput DLL, and Windows looks for it in victory.exe's own folder first, so this one
//! loads with any loader of the family (VIctory, foxhound, cool_fox and their forks). Every XInput call goes
//! on to Windows' own (`xinput`). A thread of ours (`boot`) brings the menu in, doing what the loader patch
//! does inside a loader:
//! - waits for the loader to map the title's image and bind its imports (`title`);
//! - hooks the title's `QueryPerformanceCounter` import: the title calls it on its own threads all the time,
//!   and the menu's game side posts its work from one of them (`spawn::on_title_thread`);
//! - runs the game side's set-up (`modmenu`, `healthscan`, `godmode`, `spawn` `install`);
//! - hooks victory.exe's `GetAsyncKeyState` import, so the menu's keys do not reach the game while it is open;
//! - finds the game's window for the menu's own window to sit over, and watches the pad's jump button.
//!
//! It stays out of a victory.exe that has Unknown Menu built in, of programs not named `victory*.exe`
//! (`UNKNOWN_MENU=1` lets it in anyway), and of every run with `VICTORY_MOD_MENU=0`.

#![allow(non_snake_case)]

mod title;
mod xinput;

use std::ffi::c_void;

const DLL_PROCESS_ATTACH: u32 = 1;

/// The DLL's entry: on load, starts `boot` (its thread runs once the loader lock is released).
#[unsafe(no_mangle)]
pub extern "system" fn DllMain(_module: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        let _ = std::thread::Builder::new().name("unknown menu".into()).spawn(boot);
    }
    1
}

fn boot() {
    if !title::is_loader() {
        return;
    }
    if !victory_gpu::modmenu::enabled() {
        eprintln!("unknown menu   VICTORY_MOD_MENU=0: off");
        return;
    }
    if title::exe_has_menu() {
        eprintln!("unknown menu   this victory.exe has Unknown Menu built in: the DLL stays out");
        return;
    }
    eprintln!("unknown menu   {} (DLL) loaded; waiting for the title", env!("CARGO_PKG_VERSION"));
    if !title::hook_keys() {
        eprintln!("unknown menu   victory.exe imports no GetAsyncKeyState: the game also sees the menu's keys");
    }
    let image = title::wait_for_image();
    eprintln!("unknown menu   the title's image at {:#x} ({} MB)", image.base, image.size >> 20);
    let Some(slot) = title::wait_for_import(&image, b"QueryPerformanceCounter") else {
        eprintln!("unknown menu   the title imports no QueryPerformanceCounter: off");
        return;
    };
    title::hook_title_clock(slot);
    victory_gpu::set_title_image(image.base, image.size);
    // SAFETY: the title's image, mapped for its size and with its imports bound; as a loader runs these.
    unsafe {
        victory_hle::modules::modmenu::install(image.base, image.size);
        victory_hle::modules::healthscan::install(image.base, image.size);
        victory_hle::modules::godmode::install(image.base, image.size);
        victory_hle::modules::spawn::install(image.base, image.size);
    }
    if let Err(e) = std::thread::Builder::new().name("unknown menu pad".into()).spawn(xinput::watch_jump) {
        eprintln!("unknown menu   no thread for the jump button ({e}): super jump starts only on the rise");
    }
    title::follow_window();
}
