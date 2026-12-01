//! Unknown Menu's game side (the files in ../src/victory-hle/src/modules, unchanged).

/// The script side (only with a natives file; does nothing without one).
#[path = "../../../../../src/victory-hle/src/modules/modmenu.rs"]
pub mod modmenu;
/// The health search (`VICTORY_HEALTH_SCAN=1`).
#[path = "../../../../../src/victory-hle/src/modules/healthscan.rs"]
pub mod healthscan;
/// Godmode, by the player's health in memory.
#[path = "../../../../../src/victory-hle/src/modules/godmode.rs"]
pub mod godmode;
/// Spawn vehicle, movement and wallhack, by the title's own routines.
#[path = "../../../../../src/victory-hle/src/modules/spawn.rs"]
pub mod spawn;
