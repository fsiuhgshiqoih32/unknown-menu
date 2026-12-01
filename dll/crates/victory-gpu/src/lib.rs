//! Stands in for a loader's `victory-gpu` when Unknown Menu is a DLL: the menu's window and keys
//! (`modmenu.rs`, the same file the loader patch adds) and the two things that file and the game side take
//! from the loader crate: `switch::on` and `kernel_will_write`.

mod switch;
mod touch;

#[path = "../../../../src/victory-gpu/src/modmenu.rs"]
pub mod modmenu;

pub use touch::{kernel_will_write, set_title_image};

/// The game's window, for the menu's own window to sit over (a loader's host calls this once it has made
/// the window; the DLL calls it once it has found it).
pub fn set_game_window(hwnd: isize) {
    modmenu::set_game_window(hwnd);
}

#[cfg(test)]
mod tests {
    /// `UNKNOWN_MENU_LIST_CHECK=<list file>`: the setup's list reads as the menu reads it.
    #[test]
    #[ignore = "needs UNKNOWN_MENU_LIST_CHECK"]
    fn a_setup_list_reads() {
        let path = std::env::var("UNKNOWN_MENU_LIST_CHECK").expect("UNKNOWN_MENU_LIST_CHECK");
        let lists = super::modmenu::Lists::parse(&std::fs::read_to_string(path).unwrap());
        let with_id = lists.vehicles.iter().filter(|e| e.id.is_some()).count();
        let named = lists.vehicles.iter().filter(|e| !e.label.starts_with("0x")).count();
        let first = &lists.vehicles[0];
        println!("{} vehicles, {with_id} with an id, {named} named; first: {:?} {:#x} {:?}", lists.vehicles.len(), first.label, first.hash, first.id);
        assert!(with_id > 200 && with_id == lists.vehicles.len() && named == with_id);
    }
}
