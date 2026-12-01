//! Stands in for a loader's `victory-loader` when Unknown Menu is a DLL: the two image helpers its game
//! side uses (the same ones the loader patch adds to `victory-loader/src/lib.rs`).

/// The `size` bytes of an image mapped at `base`, to look through for a place to patch: `None` unless every
/// page of them is committed and can be read (a page that cannot would fault under the search).
///
/// # Safety
///
/// `base` starts an image mapped in this process for the rest of its run.
pub unsafe fn image_bytes(base: usize, size: usize) -> Option<&'static [u8]> {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
    };
    let end = base.checked_add(size)?;
    let mut at = base;
    while at < end {
        // SAFETY: a query about our own address space; `info` is ours.
        let mut info = unsafe { std::mem::zeroed::<MEMORY_BASIC_INFORMATION>() };
        let got = unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
        if got == 0 || info.State != MEM_COMMIT || info.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0 || info.Protect == 0
        {
            return None;
        }
        at = (info.BaseAddress as usize).checked_add(info.RegionSize)?;
    }
    // SAFETY: every page from `base` to `end` is committed and readable, and the caller keeps it mapped.
    Some(unsafe { std::slice::from_raw_parts(base as *const u8, size) })
}

/// Writes `bytes` at `at`, inside a mapped image, whatever its pages' protection is, and leaves that
/// protection as it was. False if a page cannot be made writable (what lies before that page is written).
///
/// # Safety
///
/// `at` and the `bytes.len()` bytes from it lie inside an image mapped in this process, and no thread runs
/// them while they change.
pub unsafe fn write_image(at: usize, bytes: &[u8]) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // A page at a time: pages of the range may differ in protection.
    const PAGE: usize = 0x1000;
    let mut done = 0;
    while done < bytes.len() {
        let to = at + done;
        let len = (PAGE - to % PAGE).min(bytes.len() - done);
        let mut before = 0u32;
        // SAFETY: the caller's contract; the protection is put back.
        unsafe {
            if VirtualProtect(to as *const _, len, PAGE_EXECUTE_READWRITE, &mut before) == 0 {
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes[done..].as_ptr(), to as *mut u8, len);
            VirtualProtect(to as *const _, len, before, &mut before);
        }
        done += len;
    }
    // SAFETY: a flush of what was written, in this process.
    unsafe { FlushInstructionCache(GetCurrentProcess(), at as *const _, bytes.len()) };
    true
}
