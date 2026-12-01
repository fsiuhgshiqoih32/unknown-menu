//! `kernel_will_write` without the loader's own: before the menu writes title memory, each page it will
//! write is touched the way the title writes (a byte read and written back). A loader that keeps title
//! memory read-only between its own writes (its write guards) catches that write in its exception handler,
//! opens the page and notes it, exactly as for the title's own writes, so what the menu writes reaches the
//! card too. A page nobody opens stays as it was: the write is skipped (our own handler, added after the
//! loader's, resumes past it) and the menu's own check that the page is writable then leaves it alone.

use std::sync::Once;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{AddVectoredExceptionHandler, EXCEPTION_POINTERS};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, VirtualQuery,
};

const CONTINUE_EXECUTION: i32 = -1;
const CONTINUE_SEARCH: i32 = 0;
const PAGE: usize = 0x1000;

/// The title's image: never touched (its code and constants are patched with `write_image` instead).
static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static TITLE_END: AtomicUsize = AtomicUsize::new(0);

pub fn set_title_image(base: usize, size: usize) {
    TITLE_BASE.store(base, Ordering::Relaxed);
    TITLE_END.store(base + size, Ordering::Relaxed);
}

// `unknown_menu_touch(at)`: reads the byte at `at` and writes it back; 1 if written, 0 if the write faulted
// and nobody opened the page (our handler moves on to `unknown_menu_touch_done` with eax = 0).
core::arch::global_asm!(
    ".globl unknown_menu_touch",
    "unknown_menu_touch:",
    "    mov eax, 1",
    "    movzx edx, byte ptr [rcx]",
    ".globl unknown_menu_touch_write",
    "unknown_menu_touch_write:",
    "    mov byte ptr [rcx], dl",
    ".globl unknown_menu_touch_done",
    "unknown_menu_touch_done:",
    "    ret",
);

unsafe extern "C" {
    fn unknown_menu_touch(at: *mut u8) -> u32;
    static unknown_menu_touch_write: u8;
    static unknown_menu_touch_done: u8;
}

/// Ours, after the loader's handlers: a fault at our write that none of them took is skipped.
unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: Windows passes a valid record and context.
    unsafe {
        let record = &*(*info).ExceptionRecord;
        let context = &mut *(*info).ContextRecord;
        if record.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
            && context.Rip as usize == &raw const unknown_menu_touch_write as usize
        {
            context.Rip = &raw const unknown_menu_touch_done as u64;
            context.Rax = 0;
            return CONTINUE_EXECUTION;
        }
    }
    CONTINUE_SEARCH
}

/// Opens, through the loader's write guards if it has them, the pages of `len` bytes from `at` that the
/// menu is about to write.
pub fn kernel_will_write(at: usize, len: usize) {
    if len == 0 {
        return;
    }
    // Added at the first write, long after the loader added its own: it comes after them.
    static HANDLER: Once = Once::new();
    // SAFETY: a plain registration of a handler that lives as long as the process.
    HANDLER.call_once(|| unsafe {
        AddVectoredExceptionHandler(0, Some(on_fault));
    });
    let (image, end_of_image) = (TITLE_BASE.load(Ordering::Relaxed), TITLE_END.load(Ordering::Relaxed));
    let end = at.saturating_add(len);
    let mut page = at & !(PAGE - 1);
    while page < end {
        let first = page.max(at);
        if !(image..end_of_image).contains(&first) {
            // SAFETY: a query about our own address space.
            let mut info = unsafe { std::mem::zeroed::<MEMORY_BASIC_INFORMATION>() };
            let got = unsafe { VirtualQuery(first as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
            let readable_only = matches!(info.Protect & 0xFF, PAGE_READONLY | PAGE_EXECUTE_READ)
                && info.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0;
            if got != 0 && info.State == MEM_COMMIT && readable_only {
                // SAFETY: a committed, readable byte, written back as it was; a fault nobody takes is
                // skipped by `on_fault`.
                unsafe { unknown_menu_touch(first as *mut u8) };
            }
        }
        page += PAGE;
    }
}
