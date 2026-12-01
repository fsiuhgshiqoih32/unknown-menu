//! The `VICTORY_*` on/off switches, as a loader reads them (set and not `0`), except the menu's own: the
//! DLL being beside victory.exe turns the menu on, and `VICTORY_MOD_MENU=0` turns it off.

pub(crate) fn on(name: &str) -> bool {
    let value = std::env::var_os(name);
    if name == "VICTORY_MOD_MENU" {
        return value.is_none_or(|v| v != "0");
    }
    value.is_some_and(|v| v != "0")
}
