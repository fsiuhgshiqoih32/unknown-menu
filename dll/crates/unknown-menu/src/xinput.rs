//! The XInput calls victory.exe makes, passed on to Windows' own `xinput1_4.dll` (from the system folder),
//! with the menu's held buttons and sticks (Get in, the test channel) added to the first pad; and the pads'
//! and Space's jump watched for super jump (a loader's own input code calls `note_pad`).

use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SPACE};
use windows_sys::Win32::UI::Input::XboxController::XINPUT_STATE;

/// `ERROR_DEVICE_NOT_CONNECTED`.
const NOT_CONNECTED: u32 = 1167;

fn system_xinput() -> usize {
    static MODULE: OnceLock<usize> = OnceLock::new();
    *MODULE.get_or_init(|| {
        let mut dir = [0u16; 260];
        // SAFETY: room for the path.
        let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
        if n == 0 || n >= dir.len() {
            return 0;
        }
        let mut path: Vec<u16> = dir[..n].to_vec();
        path.extend("\\xinput1_4.dll".encode_utf16());
        path.push(0);
        // SAFETY: a NUL-terminated path.
        unsafe { LoadLibraryW(path.as_ptr()) as usize }
    })
}

/// Windows' own function `name` (NUL-terminated), if its DLL and the function are there.
fn system(name: &[u8]) -> Option<usize> {
    let module = system_xinput();
    if module == 0 {
        return None;
    }
    // SAFETY: a loaded module and a NUL-terminated name.
    unsafe { GetProcAddress(module as *mut c_void, name.as_ptr()) }.map(|f| f as usize)
}

/// Passes a call on to Windows' function of the same name, or answers `$otherwise` without it.
macro_rules! forward {
    ($name:literal, fn($($arg:ident: $ty:ty),*) -> $ret:ty, $otherwise:expr) => {{
        static F: OnceLock<Option<usize>> = OnceLock::new();
        match *F.get_or_init(|| system(concat!($name, "\0").as_bytes())) {
            // SAFETY: Windows' own function with this signature.
            Some(f) => unsafe { std::mem::transmute::<usize, unsafe extern "system" fn($($ty),*) -> $ret>(f)($($arg),*) },
            None => $otherwise,
        }
    }};
}

fn real_state(user: u32, state: *mut XINPUT_STATE) -> u32 {
    forward!("XInputGetState", fn(user: u32, state: *mut XINPUT_STATE) -> u32, NOT_CONNECTED)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn XInputGetState(user: u32, state: *mut XINPUT_STATE) -> u32 {
    let got = real_state(user, state);
    if user != 0 || state.is_null() {
        return got;
    }
    // SAFETY: the caller's state.
    add_menu(got, unsafe { &mut *state })
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn XInputSetState(user: u32, vibration: *mut c_void) -> u32 {
    forward!("XInputSetState", fn(user: u32, vibration: *mut c_void) -> u32, NOT_CONNECTED)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn XInputGetCapabilities(user: u32, flags: u32, capabilities: *mut c_void) -> u32 {
    forward!("XInputGetCapabilities", fn(user: u32, flags: u32, capabilities: *mut c_void) -> u32, NOT_CONNECTED)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn XInputEnable(enable: i32) {
    forward!("XInputEnable", fn(enable: i32) -> (), ())
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn XInputGetBatteryInformation(user: u32, kind: u8, information: *mut c_void) -> u32 {
    forward!("XInputGetBatteryInformation", fn(user: u32, kind: u8, information: *mut c_void) -> u32, NOT_CONNECTED)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn XInputGetKeystroke(user: u32, reserved: u32, keystroke: *mut c_void) -> u32 {
    forward!("XInputGetKeystroke", fn(user: u32, reserved: u32, keystroke: *mut c_void) -> u32, NOT_CONNECTED)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn XInputGetAudioDeviceIds(
    user: u32,
    render: *mut u16,
    render_count: *mut u32,
    capture: *mut u16,
    capture_count: *mut u32,
) -> u32 {
    forward!(
        "XInputGetAudioDeviceIds",
        fn(user: u32, render: *mut u16, render_count: *mut u32, capture: *mut u16, capture_count: *mut u32) -> u32,
        NOT_CONNECTED
    )
}

/// GameInput's gamepad bits (what the menu holds) and XInput's for the same buttons.
const BUTTONS: [(u32, u16); 14] = [
    (0x0001, 0x0010), // Menu / Start
    (0x0002, 0x0020), // View / Back
    (0x0004, 0x1000), // A
    (0x0008, 0x2000), // B
    (0x0010, 0x4000), // X
    (0x0020, 0x8000), // Y
    (0x0040, 0x0001), // D-pad up
    (0x0080, 0x0002), // D-pad down
    (0x0100, 0x0004), // D-pad left
    (0x0200, 0x0008), // D-pad right
    (0x0400, 0x0100), // left shoulder
    (0x0800, 0x0200), // right shoulder
    (0x1000, 0x0040), // left stick press
    (0x2000, 0x0080), // right stick press
];

pub fn xinput_buttons(gameinput: u32) -> u16 {
    BUTTONS.iter().filter(|(g, _)| gameinput & g != 0).fold(0, |b, (_, x)| b | x)
}

pub fn gameinput_buttons(xinput: u16) -> u32 {
    BUTTONS.iter().filter(|(_, x)| xinput & x != 0).fold(0, |b, (g, _)| b | g)
}

fn axis(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// The menu's held buttons and sticks on the first pad; with no pad there, one stands in while they are held.
fn add_menu(got: u32, state: &mut XINPUT_STATE) -> u32 {
    let held = victory_gpu::modmenu::injected_buttons();
    let sticks = victory_gpu::modmenu::injected_sticks();
    if held == 0 && sticks.is_none() {
        return got;
    }
    let mut got = got;
    if got != 0 {
        // SAFETY: a plain struct of numbers.
        *state = unsafe { std::mem::zeroed() };
        state.dwPacketNumber = 1;
        got = 0;
    }
    state.Gamepad.wButtons |= xinput_buttons(held);
    if let Some([lx, ly, rx, ry]) = sticks {
        (state.Gamepad.sThumbLX, state.Gamepad.sThumbLY) = (axis(lx), axis(ly));
        (state.Gamepad.sThumbRX, state.Gamepad.sThumbRY) = (axis(rx), axis(ry));
    }
    got
}

/// Every 8 ms: the pads' buttons and Space (as A, while the game is in front) for the menu's super jump.
pub fn watch_jump() {
    let mut connected = [false; 4];
    let mut scanned: Option<Instant> = None;
    loop {
        if scanned.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            for (slot, c) in connected.iter_mut().enumerate() {
                // SAFETY: a plain struct of numbers.
                let mut s = unsafe { std::mem::zeroed::<XINPUT_STATE>() };
                *c = real_state(slot as u32, &mut s) == 0;
            }
            scanned = Some(Instant::now());
        }
        let mut buttons = 0u32;
        for (slot, c) in connected.iter_mut().enumerate().filter(|(_, c)| **c) {
            // SAFETY: as above.
            let mut s = unsafe { std::mem::zeroed::<XINPUT_STATE>() };
            if real_state(slot as u32, &mut s) == 0 {
                buttons |= gameinput_buttons(s.Gamepad.wButtons);
            } else {
                *c = false;
            }
        }
        // SAFETY: a plain query.
        if crate::title::game_in_front() && unsafe { GetAsyncKeyState(i32::from(VK_SPACE)) } < 0 {
            buttons |= victory_gpu::modmenu::JUMP;
        }
        victory_gpu::modmenu::note_pad(buttons);
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_go_both_ways() {
        for (g, x) in BUTTONS {
            assert_eq!(xinput_buttons(g), x);
            assert_eq!(gameinput_buttons(x), g);
        }
        assert_eq!(xinput_buttons(victory_gpu::modmenu::ENTER_VEHICLE), 0x8000, "Get in holds Y");
        assert_eq!(gameinput_buttons(0x1000), victory_gpu::modmenu::JUMP, "A jumps");
        assert_eq!(gameinput_buttons(xinput_buttons(0x3FFF)), 0x3FFF);
        assert_eq!((axis(1.0), axis(-1.0), axis(0.0), axis(3.0)), (32767, -32767, 0, 32767));
    }
}
