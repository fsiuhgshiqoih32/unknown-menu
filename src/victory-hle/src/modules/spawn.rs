//! Spawning any vehicle with the game's own code (`docs/mod-menu.md`,
//! "Spawning"): the menu's Spawn vehicle runs the routine the title's vehicle
//! cheats run, with the model the player picked.
//!
//! What the title has (build 1.0.2.1), read from its code:
//! - a table of cheat functions (`+0x63b6d10`, ids 0 to 15); ids 7 to 15 each
//!   call one routine (`SPAWN_RVA`) with a 64-bit model id, e.g.
//!   `mov rcx, 3B9B283A5603D341h; call SPAWN`. The routine looks the model up
//!   (`+0xbf810`), says once a session that cheats were used (`+0x30119a0`:
//!   saving and achievements go off), checks there is room for 5 vehicles, loads
//!   the model (waiting for it), and makes the vehicle a few metres in front of
//!   the player;
//! - a cheat runs on the title's thread 4: it is posted there through the
//!   title's thread messages (`POST_RVA`, `post(thread, delegate)`; a lock-free
//!   queue per thread; a delegate is {payload, invoke(payload),
//!   copy(dst, payload), destroy(payload)}, the payload copied into the queue);
//!   from a thread outside the title's set it runs at once on the caller.
//!
//! The 64-bit ids are not hashes of the names (no common 64-bit hash matched):
//! the title's own tables (`packs.rpf`) pair each model's name hash with its
//! id, and the menu reads them from its list file (`vehicle <name> <id>`), kept
//! outside the repository like all data taken from the game.
//!
//! The menu queues the pick ([`victory_gpu::modmenu::take_spawns`]); the next
//! time the title reads its gamepad (`gameinput` `current_reading`, on a thread
//! of its own) it is posted to thread 4 like a cheat. Before it runs, the
//! "cheats were used" mark is set as already given for this session, so saving
//! stays on.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The routine the vehicle cheats call, its first bytes (`push rsi; sub rsp,
/// 7E0h`).
pub const SPAWN_RVA: usize = 0x301_1D30;
pub const SPAWN_BYTES: [u8; 8] = [0x56, 0x48, 0x81, 0xEC, 0xE0, 0x07, 0x00, 0x00];
/// A vehicle cheat (id 8): `sub rsp,28h; mov rcx, imm64; call SPAWN`.
pub const CHEAT8_RVA: usize = 0x301_3300;
/// The thread messages' post, its first bytes (`push r14; push rsi; push rdi;
/// push rbx; sub rsp,48h`).
pub const POST_RVA: usize = 0x2E_5B80;
pub const POST_BYTES: [u8; 9] = [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x48];
/// The "cheats were used" mark (`+0x30119a0`): it runs once for each value of a
/// session counter, remembered beside it.
pub const MARK_RVA: usize = 0x301_19A0;
pub const SESSION_RVA: usize = 0xA94_378C;
pub const MARKED_RVA: usize = 0x7F0_28D8;
/// The title's thread its cheats run on.
pub const GAME_THREAD: i32 = 4;
/// The last cheat vehicle (an entity handle; low 17 bits 0x1ffff: none). The
/// routine reads it at +0x3b and hands that vehicle to `+0x9ea7e0`, which flags
/// it and queues it to be removed, so the game keeps one cheat car at a time;
/// the finishing callback writes the new vehicle's handle there once it is
/// made. Before each vehicle the module clears it (earlier cars stay), and its
/// change says the new car exists (Get in after spawning).
pub const LAST_VEHICLE_RVA: usize = 0x6A9_3230;
pub const LAST_VEHICLE_LOAD_AT: usize = 0x3B;
pub const NO_VEHICLE: u32 = 0x1_FFFF;
/// Get in: how long to wait for the car at most, how long after it exists
/// before Y is pressed (it is made 2 m up and drops), and how long Y is held:
/// a tap, since the game's enter button (`~INPUT_ENTER~` in its help texts)
/// does other things when held or tapped twice ("Hold ~INPUT_ENTER~ while
/// driving to fully stop", "Double tap ~INPUT_ENTER~ to jump out").
pub const GET_IN_WAIT_MS: u64 = 15_000;
/// Run of 10:30: a tap 0.9 s after the car existed did nothing (the car drops
/// from 2 m and was still falling, once landing on its roof), while a tap next
/// to a standing car walked the player to it and seated him (his frame data
/// changed: 2279 values to 2281). So the taps wait for the car to land, and
/// are tried again while the player neither moves nor changes frame data.
pub const GET_IN_AFTER_MS: u64 = 2500;
pub const GET_IN_HOLD_MS: u64 = 250;
pub const GET_IN_TRIES: u32 = 3;
pub const GET_IN_CHECK_MS: u64 = 2000;
/// Run of 2026-11-30 (full test): the player, just out of their own car, was
/// nearer to it than to the new one, and Y seated them in their own. So once
/// the new car stands still (its height read every `GET_IN_LAND_STEP_MS`, up
/// to `GET_IN_LAND_MS`), the player is put beside its driver's door first:
/// `GET_IN_SIDE` metres to the car's left, `GET_IN_AHEAD` forward and
/// `GET_IN_UP` up from its origin, held there `GET_IN_PLACE_MS`.
/// The car is found from its handle: the low 17 bits (`NO_VEHICLE`) are its
/// index in the vehicle pool (a Sultan's handle 0x84008e was item 142, a car).
pub const GET_IN_LAND_MS: u64 = 4000;
pub const GET_IN_LAND_STEP_MS: u64 = 100;
pub const GET_IN_SIDE: f32 = 1.7;
pub const GET_IN_AHEAD: f32 = 0.3;
pub const GET_IN_UP: f32 = 0.5;
pub const GET_IN_PLACE_MS: u64 = 400;
/// How far from the player the new car may be for the player to be put by it.
pub const GET_IN_REACH: f32 = 60.0;

/// Where the player is put to get in: beside the driver's door (the car's
/// left) of a car at `pos` with axes `forward` and `right`.
pub fn beside_driver_door(pos: [f32; 3], forward: [f32; 3], right: [f32; 3]) -> [f32; 3] {
    [
        pos[0] - right[0] * GET_IN_SIDE + forward[0] * GET_IN_AHEAD,
        pos[1] - right[1] * GET_IN_SIDE + forward[1] * GET_IN_AHEAD,
        pos[2] + GET_IN_UP,
    ]
}
/// The table of the title's cheat functions (ids 0 to 15), absolute
/// addresses in the image: id 7 is `+0x3011ce0` and id 8 `CHEAT8_RVA`.
pub const CHEAT_TABLE_RVA: usize = 0x63B_6D10;
pub const CHEAT_COUNT: usize = 16;
pub const CHEAT7_RVA: usize = 0x301_1CE0;
/// The player's character: the spawn routine reads it without a check
/// (`mov rax,[rip+x]` at +0x96 of it, then its position), so it is only run
/// while there is one (not on menus and loading screens).
pub const PLAYER_RVA: usize = 0xAB5_6E38;
pub const PLAYER_LOAD_AT: usize = 0x96;
/// Where the routine puts the car: the player's position plus a row of the
/// player's matrix times a distance, plus a height. In the routine (offsets
/// from its start): the row is the displacement byte of `vmovaps
/// xmm6,[rax+50h]` (+0xa8; the matrix's rows are at +0x40, +0x50, +0x60, its
/// position at +0x70, so +0x50 is taken for ahead and +0x40 for the side),
/// the distance is read by `vbroadcastss xmm0,[rip+x]` (+0xb2; 10 m) and the
/// height by `vaddss xmm1,xmm1,[rip+y]` (+0xd0; 2 m). At start the two reads
/// are pointed at two numbers of ours near the image; before each vehicle the
/// row and the distance are set from the menu's Spawn spot.
pub const ROW_LOAD_AT: usize = 0xA8;
pub const ROW_BYTES: [u8; 5] = [0xC5, 0xF8, 0x28, 0x70, 0x50];
pub const DISTANCE_LOAD_AT: usize = 0xB2;
pub const DISTANCE_BYTES: [u8; 5] = [0xC4, 0xE2, 0x79, 0x18, 0x05];
pub const HEIGHT_LOAD_AT: usize = 0xD0;
pub const HEIGHT_BYTES: [u8; 4] = [0xC5, 0xF2, 0x58, 0x0D];
pub const AHEAD_ROW: u8 = 0x50;
pub const SIDE_ROW: u8 = 0x40;
/// Metres up the car is made (the game's own: 2).
pub const HEIGHT: f32 = 2.0;

/// The routine's finishing callback (`+0x3011fa0`, run when the vehicle is
/// made) places it again: it tries the player's position plus row `+0x50`
/// times 10 m, then plus and minus row `+0x40` times 10 m, then minus row
/// `+0x50` times 10 m (2 m up), and keeps the first place with room. That is why
/// the game's cheat cars may appear beside the player. Its reads (offsets from
/// the callback's start): the distance `vbroadcastss xmm0,[rip+x]` (+0x14f),
/// the height `vmovss xmm6,[rip+y]` (+0x16a), the first row `vmulps
/// xmm1,xmm0,[rax+50h]` (+0x17c) and the other `vmulps xmm0,xmm0,[rax+40h]`
/// (+0x181). They are pointed at our numbers too, and the rows set so that its
/// first try is the menu's spot (the other three stay as fallbacks).
pub const PLACE_RVA: usize = 0x301_1FA0;
pub const PLACE_DISTANCE_LOAD_AT: usize = 0x14F;
pub const PLACE_HEIGHT_LOAD_AT: usize = 0x16A;
pub const PLACE_HEIGHT_BYTES: [u8; 4] = [0xC5, 0xFA, 0x10, 0x35];
pub const PLACE_FIRST_ROW_LOAD_AT: usize = 0x17C;
pub const PLACE_FIRST_ROW_BYTES: [u8; 5] = [0xC5, 0xF8, 0x59, 0x48, 0x50];
pub const PLACE_OTHER_ROW_LOAD_AT: usize = 0x181;
pub const PLACE_OTHER_ROW_BYTES: [u8; 5] = [0xC5, 0xF8, 0x59, 0x40, 0x40];

/// Both read the player's axes through one load of the player pointer (`mov
/// rax,[rip+x]`: the routine's at +0x96, the callback's at +0x148). "In front"
/// is meant as where the camera looks (the user's word: the cars did not appear
/// in front of them, because the game used the way the character faces): both
/// loads are pointed at a frame of ours whose rows +0x40 and +0x50 are set
/// before each vehicle, +0x50 the level direction from the player to the
/// menu's spot as the camera sees it, +0x40 its right.
pub const PLACE_PLAYER_LOAD_AT: usize = 0x148;
/// In our page: the pointer to the frame, and the frame.
pub const FRAME_POINTER_AT: usize = 0x10;
pub const FRAME_AT: usize = 0x100;

/// The level direction (and its right) to the spot `ahead` and `right` metres
/// of the player, as the camera sees it (`camera_forward`, if any; else the
/// way the player faces, `player_forward`), and how far it is.
pub fn spot_direction(camera_forward: Option<[f32; 3]>, player_forward: [f32; 3], ahead: f32, right: f32) -> ([f32; 3], [f32; 3], f32) {
    let level = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
        (l > 0.1).then(|| [v[0] / l, v[1] / l, 0.0])
    };
    let f = camera_forward.and_then(level).or_else(|| level(player_forward)).unwrap_or([0.0, 1.0, 0.0]);
    let r = [f[1], -f[0], 0.0];
    let o = [f[0] * ahead + r[0] * right, f[1] * ahead + r[1] * right, 0.0];
    let dist = (o[0] * o[0] + o[1] * o[1]).sqrt();
    if dist < 0.01 {
        return (f, r, 0.0);
    }
    let dir = [o[0] / dist, o[1] / dist, 0.0];
    (dir, [dir[1], -dir[0], 0.0], dist)
}

/// Whether the callback's code is what build 1.0.2.1 has there (its first
/// 0x190 bytes), its distance and height reads at the game's 10 m and 2 m.
pub fn place_matches(place: &[u8]) -> bool {
    place.len() >= 0x190
        && place[PLACE_DISTANCE_LOAD_AT..PLACE_DISTANCE_LOAD_AT + 5] == DISTANCE_BYTES
        && place[PLACE_HEIGHT_LOAD_AT..PLACE_HEIGHT_LOAD_AT + 4] == PLACE_HEIGHT_BYTES
        && place[PLACE_FIRST_ROW_LOAD_AT..PLACE_FIRST_ROW_LOAD_AT + 5] == PLACE_FIRST_ROW_BYTES
        && place[PLACE_OTHER_ROW_LOAD_AT..PLACE_OTHER_ROW_LOAD_AT + 5] == PLACE_OTHER_ROW_BYTES
        && rel32_target(place, PLACE_RVA, PLACE_DISTANCE_LOAD_AT + 5, 4) == Some(GAME_DISTANCE_RVA)
        && rel32_target(place, PLACE_RVA, PLACE_HEIGHT_LOAD_AT + 4, 4) == Some(GAME_HEIGHT_RVA)
        && place[PLACE_PLAYER_LOAD_AT..PLACE_PLAYER_LOAD_AT + 3] == [0x48, 0x8B, 0x05]
        && rel32_target(place, PLACE_RVA, PLACE_PLAYER_LOAD_AT + 3, 4) == Some(PLAYER_RVA)
}

/// The game's own 10 m and 2 m.
pub const GAME_DISTANCE_RVA: usize = 0x615_9BD0;
pub const GAME_HEIGHT_RVA: usize = 0x615_9BD4;

/// Where the routine reads its direction row (the byte), and the operands of
/// its distance and height reads with the ends of their instructions.
pub const ROW_AT: usize = ROW_LOAD_AT + 4;
pub const DISTANCE_AT: usize = DISTANCE_LOAD_AT + 5;
pub const HEIGHT_AT: usize = HEIGHT_LOAD_AT + 4;

// ---- the box shown in the game where the next vehicle goes ----

/// A camera: its place in the world, its axes, and the tangents of half its
/// horizontal and vertical angles of view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub pos: [f32; 3],
    pub right: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub tan_half_w: f32,
    pub tan_half_h: f32,
}

/// The game's camera (build 1.0.2.1, found in the run of 04:42 by turning it
/// with the right stick): a pointer at `+0x90905c8` (another at `+0x9fe6500`)
/// to an object holding the picture's size (two f32 at +0x18, 1280 and 720),
/// its right (+0x20), up (+0x30) and backward (+0x40) axes, its place in the
/// world (+0x50; the same numbers as the player's tile and place), its near and
/// far planes (+0x60, +0x64), and the tangents of half its horizontal and
/// vertical angles (+0x68, +0x6c: 0.523 and 0.294, 55 and 33 degrees).
pub const CAMERA_POINTER_RVAS: [usize; 2] = [0x909_05C8, 0x9FE_6500];

/// A camera from the object's first 0x70 bytes, if they look like one.
pub fn camera_from(b: &[u8]) -> Option<Camera> {
    if b.len() < 0x70 {
        return None;
    }
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap_or_default());
    let v = |o: usize| [f(o), f(o + 4), f(o + 8)];
    let unit = |a: [f32; 3]| (dot(a, a) - 1.0).abs() < 0.02;
    let (right, up, back) = (v(0x20), v(0x30), v(0x40));
    let cam = Camera { pos: v(0x50), right, forward: [-back[0], -back[1], -back[2]], up, tan_half_w: f(0x68), tan_half_h: f(0x6C) };
    let sane = |t: f32| t.is_finite() && (0.05..5.0).contains(&t);
    (unit(right) && unit(up) && unit(back) && dot(right, up).abs() < 0.02 && sane(cam.tan_half_w) && sane(cam.tan_half_h) && cam.pos.iter().all(|x| x.is_finite()))
        .then_some(cam)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn add(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

/// A world point on the game's picture (0 to 1 across and down; beyond that
/// off it), `None` behind the camera.
pub fn project(cam: &Camera, p: [f32; 3]) -> Option<[f32; 2]> {
    let v = add(p, cam.pos, -1.0);
    let depth = dot(v, cam.forward);
    if depth < 0.2 {
        return None;
    }
    let x = dot(v, cam.right) / (depth * cam.tan_half_w);
    let y = dot(v, cam.up) / (depth * cam.tan_half_h);
    Some([0.5 + x * 0.5, 0.5 - y * 0.5])
}

/// The player's character's origin is about this far above the ground.
pub const GROUND_BELOW: f32 = 1.0;
/// A car's half length and half width, and its height, for the box.
pub const BOX_HALF: (f32, f32, f32) = (2.3, 1.0, 1.5);

/// The box's corners in the world for the spot `ahead` and `right` of a
/// player at `pos` facing `forward` (with `side` its right): car-sized, on
/// the ground, pointing the player's way. Bottom 4 around, then the top 4.
pub fn box_corners(pos: [f32; 3], forward: [f32; 3], side: [f32; 3], ahead: f32, right: f32) -> [[f32; 3]; 8] {
    let mut centre = add(add(pos, forward, ahead), side, right);
    centre[2] = pos[2] - GROUND_BELOW;
    let (l, w, h) = BOX_HALF;
    let mut out = [[0.0; 3]; 8];
    for (i, (fl, sw)) in [(l, w), (l, -w), (-l, -w), (-l, w)].into_iter().enumerate() {
        let c = add(add(centre, forward, fl), side, sw);
        out[i] = c;
        out[i + 4] = [c[0], c[1], c[2] + h];
    }
    out
}

/// The player's place in the world and its forward and right axes, from its
/// character: rows `+0x40` (right), `+0x50` (forward), and `+0x70`: x, y, z
/// within a 32 m tile and the tile's two numbers (i16) in the last word.
#[cfg(windows)]
fn player_frame() -> Option<([f32; 3], [f32; 3], [f32; 3])> {
    entity_frame(player()?)
}

/// An entity's place and its forward and right axes (the same rows as the
/// player's: vehicles have them too).
#[cfg(windows)]
fn entity_frame(entity: usize) -> Option<([f32; 3], [f32; 3], [f32; 3])> {
    let mut b = [0u8; 0x40];
    if super::healthscan::read(entity + 0x40, &mut b) != 0x40 {
        return None;
    }
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap_or_default());
    let tile = |o: usize| f32::from(i16::from_le_bytes(b[o..o + 2].try_into().unwrap_or_default())) * 32.0;
    let right = [f(0x00), f(0x04), f(0x08)];
    let forward = [f(0x10), f(0x14), f(0x18)];
    let pos = [f(0x30) + tile(0x3C), f(0x34) + tile(0x3E), f(0x38)];
    Some((pos, forward, right))
}

/// The destination marked on the map, when the map's code was found where
/// build 1.0.2.1 has it.
#[cfg(windows)]
fn destination() -> Option<[f32; 3]> {
    let img = IMAGE.get()?;
    if !img.destination {
        return None;
    }
    let mut b = [0u8; 16];
    (super::healthscan::read(img.base + DESTINATION_RVA, &mut b) == 16).then(|| destination_from(&b)).flatten()
}

/// The game's camera, read through its pointer.
#[cfg(windows)]
fn camera() -> Option<Camera> {
    let img = IMAGE.get()?;
    CAMERA_POINTER_RVAS.iter().find_map(|&rva| {
        let mut p = [0u8; 8];
        if super::healthscan::read(img.base + rva, &mut p) != 8 {
            return None;
        }
        let object = u64::from_le_bytes(p) as usize;
        let mut b = [0u8; 0x70];
        (object != 0 && super::healthscan::read(object, &mut b) == 0x70).then(|| camera_from(&b)).flatten()
    })
}

/// Keeps the box in the game up to date while Spawn vehicle's pages are open.
#[cfg(windows)]
fn show_marker() {
    let mut was = false;
    loop {
        match victory_gpu::modmenu::marker_wanted() {
            Some((ahead, right)) => {
                let corners = player_frame().zip(camera()).and_then(|((pos, forward, _), cam)| {
                    let (dir, perp, dist) = spot_direction(Some(cam.forward), forward, ahead, right);
                    let world = box_corners(pos, dir, perp, dist, 0.0);
                    let mut out = [[0f32; 2]; 8];
                    for (o, p) in out.iter_mut().zip(world) {
                        *o = project(&cam, p)?;
                    }
                    Some(out)
                });
                victory_gpu::modmenu::set_marker(corners);
                was = true;
                std::thread::sleep(std::time::Duration::from_millis(33));
            }
            None => {
                if was {
                    victory_gpu::modmenu::set_marker(None);
                    was = false;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}

// ---- the wallhack: people and vehicles marked through walls ----

/// The game's entity pools (found in the run of 05:20): a table of 32 pointers
/// by entity type (`lea rax,[rip+x]` at `+0x9ea840` reads it), each pool {+0x0
/// the items, +0x8 an item's size (u32), +0xc how many}. Each item is an entity:
/// its type byte at +0x30, its place at +0x70 as the player's. Type 3 is people
/// (the player's pool: 600 of 0x100 bytes), type 2 vehicles (700 of 0x100; the
/// pool the spawn routine checks for room).
pub const POOL_TABLE_LEA_RVA: usize = 0x9E_A840;
pub const POOL_TABLE_RVA: usize = 0xABB_E7C0;
pub const PEOPLE: u8 = 3;
pub const VEHICLES: u8 = 2;
/// How far the wallhack looks, in metres.
pub const WALLHACK_RANGE: f32 = 150.0;
/// A person's model (the pointer at +0x20 of the entity) says whether it is an
/// animal: people's have 0 at +0x140 and 0.0 at +0x1d0; every animal model of
/// the run of 05:40 (birds in the air, fish in the water, others) had a hash at
/// +0x140 and 0.04 to 0.15 at +0x1d0. The user wants people only (and themself).
pub const MODEL_AT: usize = 0x20;
pub const ANIMAL_HASH_AT: usize = 0x140;
pub const ANIMAL_SIZE_AT: usize = 0x1D0;

/// Whether a person's model (its bytes up to +0x1d4) is a human's.
pub fn is_human(model: &[u8]) -> bool {
    let word = |o: usize| model.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap_or_default()));
    word(ANIMAL_HASH_AT) == Some(0) && word(ANIMAL_SIZE_AT) == Some(0)
}

/// The places of the entities of a pool's items (`count` of `size` bytes from
/// `bytes`) whose type byte is `ty`, within `range` of `from` (the player at
/// `from` included), with their distances, their models (the pointer at
/// +0x20) and their items' indices.
pub fn entities_near(bytes: &[u8], size: usize, ty: u8, from: [f32; 3], range: f32) -> Vec<([f32; 3], f32, u64, usize)> {
    let mut out = Vec::new();
    if size < 0x80 {
        return out;
    }
    for (index, item) in bytes.chunks_exact(size).enumerate() {
        if item[0x30] != ty {
            continue;
        }
        let f = |o: usize| f32::from_le_bytes(item[o..o + 4].try_into().unwrap_or_default());
        let tile = |o: usize| f32::from(i16::from_le_bytes(item[o..o + 2].try_into().unwrap_or_default())) * 32.0;
        let pos = [f(0x70) + tile(0x7C), f(0x74) + tile(0x7E), f(0x78)];
        if !pos.iter().all(|v| v.is_finite()) {
            continue;
        }
        let d = add(pos, from, -1.0);
        let dist = dot(d, d).sqrt();
        if dist < range {
            let model = u64::from_le_bytes(item[MODEL_AT..MODEL_AT + 8].try_into().unwrap_or_default());
            out.push((pos, dist, model, index));
        }
    }
    out
}

/// An outline on the picture for an entity at `pos` (its origin) that rises
/// `below` metres under and `above` over it, `wide` times as wide as tall.
pub fn outline(cam: &Camera, pos: [f32; 3], below: f32, above: f32, wide: f32) -> Option<([f32; 2], [f32; 2])> {
    let bottom = project(cam, [pos[0], pos[1], pos[2] - below])?;
    let top = project(cam, [pos[0], pos[1], pos[2] + above])?;
    let half_h = (bottom[1] - top[1]).abs() / 2.0;
    let mid = [(bottom[0] + top[0]) / 2.0, (bottom[1] + top[1]) / 2.0];
    let on = (-0.1..1.1).contains(&mid[0]) && (-0.1..1.1).contains(&mid[1]);
    on.then_some((mid, [half_h * wide * 9.0 / 16.0, half_h]))
}

/// The vehicle at `index` of the vehicle pool: its place and its forward and
/// right axes (`None` if that item is not a vehicle).
#[cfg(windows)]
fn vehicle_frame(img: &Image, index: usize) -> Option<([f32; 3], [f32; 3], [f32; 3])> {
    let pool = read_u64(img.base + POOL_TABLE_RVA + usize::from(VEHICLES) * 8)?;
    let mut h = [0u8; 0x10];
    if super::healthscan::read(pool, &mut h) != 0x10 {
        return None;
    }
    let items = u64::from_le_bytes(h[0..8].try_into().ok()?) as usize;
    let size = u32::from_le_bytes(h[8..12].try_into().ok()?) as usize;
    let count = u32::from_le_bytes(h[12..16].try_into().ok()?) as usize;
    if items == 0 || !(0x80..=0x1000).contains(&size) || index >= count {
        return None;
    }
    let item = items + index * size;
    let mut ty = [0u8; 1];
    (super::healthscan::read(item + 0x30, &mut ty) == 1 && ty[0] == VEHICLES).then(|| entity_frame(item)).flatten()
}

/// A pool's items, read at once, their size, and where they are.
#[cfg(windows)]
fn pool_items(img: &Image, ty: u8) -> Option<(Vec<u8>, usize, usize)> {
    let mut p = [0u8; 8];
    if super::healthscan::read(img.base + POOL_TABLE_RVA + usize::from(ty) * 8, &mut p) != 8 {
        return None;
    }
    let pool = u64::from_le_bytes(p) as usize;
    let mut h = [0u8; 0x10];
    if pool == 0 || super::healthscan::read(pool, &mut h) != 0x10 {
        return None;
    }
    let items = u64::from_le_bytes(h[0..8].try_into().ok()?) as usize;
    let size = u32::from_le_bytes(h[8..12].try_into().ok()?) as usize;
    let count = u32::from_le_bytes(h[12..16].try_into().ok()?) as usize;
    if items == 0 || !(0x80..=0x1000).contains(&size) || count == 0 || count > 5000 {
        return None;
    }
    // A page at a time: pages of the items that are not there would fail the
    // whole read (and leave zeros here: type 0, skipped).
    let mut bytes = vec![0u8; size * count];
    let mut at = 0;
    while at < bytes.len() {
        let page_end = ((items + at) | 0xFFF) + 1 - items;
        let end = page_end.min(bytes.len());
        super::healthscan::read(items + at, &mut bytes[at..end]);
        at = end;
    }
    Some((bytes, size, items))
}

/// Keeps the wallhack's marks up to date while it is on.
#[cfg(windows)]
fn show_wallhack(pools_ok: bool) {
    let mut was = false;
    // Which models are human (read once each).
    let mut humans: std::collections::HashMap<u64, bool> = std::collections::HashMap::new();
    let mut skeletons = Skeletons::default();
    loop {
        if !pools_ok || !victory_gpu::modmenu::wallhack() {
            if was {
                victory_gpu::modmenu::set_tags(Vec::new());
                was = false;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            continue;
        }
        was = true;
        let mut tags = Vec::new();
        if let (Some(img), Some((me, _, _)), Some(cam)) = (IMAGE.get(), player_frame(), camera()) {
            if let Some((bytes, size, items)) = pool_items(img, PEOPLE) {
                for (pos, metres, model, index) in entities_near(&bytes, size, PEOPLE, me, WALLHACK_RANGE) {
                    let human = *humans.entry(model).or_insert_with(|| {
                        let mut m = vec![0u8; ANIMAL_SIZE_AT + 4];
                        model != 0 && super::healthscan::read(model as usize, &mut m) == m.len() && is_human(&m)
                    });
                    if !human {
                        continue;
                    }
                    if let Some((at, half)) = outline(&cam, pos, 1.0, 0.8, 0.45) {
                        let entity = items + index * size;
                        let bones = skeletons.lines(entity).map_or_else(Vec::new, |lines| {
                            lines.iter().filter_map(|&(a, b)| Some([project(&cam, a)?, project(&cam, b)?])).collect()
                        });
                        tags.push(victory_gpu::modmenu::Tag { at, half, vehicle: false, metres, you: metres < 0.3, bones });
                    }
                }
            }
        }
        victory_gpu::modmenu::set_tags(tags);
        std::thread::sleep(std::time::Duration::from_millis(66));
    }
}

// ---- skeletons for the wallhack ----

/// Skeletons (2026-11-30, runs of 07:15 and 07:45; `docs/mod-menu.md`,
/// "Skeletons"). A character's skeleton data is `[[[entity+0x28]+0x8]+0x18]`:
/// its bone count (u16) at +0x6e, its bone records at `[+0x28]`, 0x50 bytes
/// each: the default rotation (quaternion x y z w) at +0x00, the default offset
/// from the parent at +0x10, a pointer to the name at +0x30, the parent's index
/// (u16, 0xffff for the root) at +0x46. Composed through the parents, the
/// defaults give the character standing (checked: a body 1.9 m tall with fingers
/// and toes; z up, model space centred on the pelvis).
///
/// The live pose is an animation frame. The entity's frame data is
/// `[[entity+0xd8]+0x88]` (every character's own: 2279 values for the player,
/// 130 to 2000 for others): its value count (u32) at +0x30, at `[+0x00]` a
/// table of 12-byte entries (the joaat hash of the bone's name in lower case,
/// a group hash, a type, an index; group `0x98e1750c` is the bones' rotations,
/// the quaternion at frame + index * 4, NaN where the frame leaves the bone),
/// and at `[+0x18]` the first of the frames made with it: nodes of {frame
/// buffer, the frame data, the frame kind (image `+0xab6cf90`), a link, the
/// next node at +0x20, a count (u32) at +0x30}. The frames are the animation's
/// layers; the one with the highest count is the pose shown (the player's is
/// the one its skeleton's holder holds, count 9; NPCs' 9, 8 or 6; run of 08:45).
/// The buffers move every frame, so the list is walked every time. A bone's
/// rotation is the frame's when it has one, else its default; its offset is its
/// default.
pub const SKELETON_DATA_AT: [usize; 3] = [0x28, 0x8, 0x18];
pub const BONE_COUNT_AT: usize = 0x6E;
pub const BONE_RECORDS_AT: usize = 0x28;
pub const BONE_RECORD: usize = 0x50;
pub const BONE_NAME_AT: usize = 0x30;
pub const BONE_PARENT_AT: usize = 0x46;
pub const FRAME_DATA_AT: [usize; 2] = [0xD8, 0x88];
pub const FRAMES_AT: usize = 0x18;
pub const FRAME_KIND_RVA: usize = 0xAB6_CF90;
pub const FRAME_NEXT_AT: usize = 0x20;
pub const FRAME_COUNT_AT: usize = 0x30;
/// At most this many frames are looked at per character.
pub const FRAMES_MAX: usize = 24;
pub const ROTATIONS: u32 = 0x98E1_750C;
/// The bones the wallhack draws: a line from each to the nearest one before it
/// in this list among its ancestors.
pub const SKELETON_BONES: [&str; 30] = [
    "SKEL_ROOT", "SKEL_Pelvis", "SKEL_L_Thigh", "SKEL_L_Calf", "SKEL_L_Foot", "SKEL_L_Toe0", "SKEL_R_Thigh", "SKEL_R_Calf",
    "SKEL_R_Foot", "SKEL_R_Toe0", "SKEL_Spine_Root", "SKEL_Spine0", "SKEL_Spine1", "SKEL_Spine2", "SKEL_Spine3", "SKEL_Spine4",
    "SKEL_Spine5", "SKEL_Spine6", "SKEL_Neck0", "SKEL_Neck1", "SKEL_Neck2", "SKEL_Head", "SKEL_L_Clavicle", "SKEL_L_UpperArm",
    "SKEL_L_Forearm", "SKEL_L_Hand", "SKEL_R_Clavicle", "SKEL_R_UpperArm", "SKEL_R_Forearm", "SKEL_R_Hand",
];

/// Jenkins one-at-a-time over the name in lower case (the frame data's key).
pub fn joaat_lower(name: &[u8]) -> u32 {
    let mut h: u32 = 0;
    for &c in name {
        h = h.wrapping_add(u32::from(c.to_ascii_lowercase()));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

pub type Quat = [f32; 4];

fn qmul(a: Quat, b: Quat) -> Quat {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

fn qrot(q: Quat, v: [f32; 3]) -> [f32; 3] {
    let [x, y, z, w] = q;
    let c = [y * v[2] - z * v[1], z * v[0] - x * v[2], x * v[1] - y * v[0]];
    let c2 = [y * c[2] - z * c[1], z * c[0] - x * c[2], x * c[1] - y * c[0]];
    [v[0] + 2.0 * (w * c[0] + c2[0]), v[1] + 2.0 * (w * c[1] + c2[1]), v[2] + 2.0 * (w * c[2] + c2[2])]
}

/// One bone the drawing needs (those listed and their ancestors), parents first.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanBone {
    /// Index into the plan of its parent.
    pub parent: Option<usize>,
    pub rotation: Quat,
    pub offset: [f32; 3],
    /// `joaat_lower` of its name.
    pub hash: u32,
    /// Index into the plan of the bone its line goes to, if it has one.
    pub line_to: Option<usize>,
}

/// From a skeleton data's bone records (0x50 bytes each) and their names, the
/// bones to compose and the lines to draw; `None` without the listed bones.
pub fn skeleton_plan(records: &[u8], names: &[Vec<u8>]) -> Option<Vec<PlanBone>> {
    let count = (records.len() / BONE_RECORD).min(names.len());
    let u16_at = |i: usize, o: usize| u16::from_le_bytes(records[i * BONE_RECORD + o..i * BONE_RECORD + o + 2].try_into().unwrap_or_default());
    let parent_of = |i: usize| match u16_at(i, BONE_PARENT_AT) {
        0xFFFF => None,
        p if usize::from(p) < i => Some(usize::from(p)),
        _ => None,
    };
    let listed: Vec<bool> = (0..count).map(|i| SKELETON_BONES.iter().any(|n| n.as_bytes() == names[i].as_slice())).collect();
    if listed.iter().filter(|&&l| l).count() < 10 {
        return None;
    }
    // The listed bones and every ancestor of them.
    let mut needed = listed.clone();
    for i in (0..count).rev() {
        if needed[i] {
            let mut p = parent_of(i);
            while let Some(q) = p {
                if needed[q] {
                    break;
                }
                needed[q] = true;
                p = parent_of(q);
            }
        }
    }
    let mut plan_index = vec![None; count];
    let mut plan = Vec::new();
    for i in (0..count).filter(|&i| needed[i]) {
        let f = |o: usize| f32::from_le_bytes(records[i * BONE_RECORD + o..i * BONE_RECORD + o + 4].try_into().unwrap_or_default());
        let parent = parent_of(i).and_then(|p| plan_index[p]);
        let line_to = if listed[i] {
            let mut p = parent_of(i);
            while let Some(q) = p.filter(|&q| !listed[q]) {
                p = parent_of(q);
            }
            p.and_then(|q| plan_index[q])
        } else {
            None
        };
        plan_index[i] = Some(plan.len());
        plan.push(PlanBone { parent, rotation: [f(0), f(4), f(8), f(12)], offset: [f(0x10), f(0x14), f(0x18)], hash: joaat_lower(&names[i]), line_to });
    }
    Some(plan)
}

/// The places of the plan's bones in the model, each bone's rotation `live`'s
/// for its name hash when it has a usable one, else its default.
pub fn pose(plan: &[PlanBone], live: impl Fn(u32) -> Option<Quat>) -> Vec<[f32; 3]> {
    let mut rot: Vec<Quat> = Vec::with_capacity(plan.len());
    let mut pos: Vec<[f32; 3]> = Vec::with_capacity(plan.len());
    for b in plan {
        let usable = |q: &Quat| q.iter().all(|v| v.is_finite()) && ((q.iter().map(|v| v * v).sum::<f32>()).sqrt() - 1.0).abs() < 0.05;
        let local = live(b.hash).filter(usable).unwrap_or(b.rotation);
        match b.parent {
            Some(p) => {
                let r = qrot(rot[p], b.offset);
                rot.push(qmul(rot[p], local));
                pos.push([pos[p][0] + r[0], pos[p][1] + r[1], pos[p][2] + r[2]]);
            }
            None => {
                rot.push(local);
                pos.push(b.offset);
            }
        }
    }
    pos
}

/// The lines of a posed plan (model space).
pub fn bone_lines(plan: &[PlanBone], pos: &[[f32; 3]]) -> Vec<([f32; 3], [f32; 3])> {
    plan.iter().enumerate().filter_map(|(i, b)| b.line_to.map(|t| (pos[t], pos[i]))).filter(|(a, b)| a != b).collect()
}

/// The wallhack's skeletons: what it has learnt per skeleton data and per
/// frame data.
#[derive(Default)]
struct Skeletons {
    plans: std::collections::HashMap<usize, Option<std::sync::Arc<Vec<PlanBone>>>>,
    rotations: std::collections::HashMap<(usize, u32), std::sync::Arc<std::collections::HashMap<u32, usize>>>,
}

#[cfg(windows)]
fn read_u64(at: usize) -> Option<usize> {
    let mut b = [0u8; 8];
    (at != 0 && super::healthscan::read(at, &mut b) == 8).then(|| u64::from_le_bytes(b) as usize).filter(|&v| v > 0x10000 && v < 0x7FFF_0000_0000)
}

#[cfg(windows)]
impl Skeletons {
    /// The entity's bone lines in the world, if its skeleton can be read.
    fn lines(&mut self, entity: usize) -> Option<Vec<([f32; 3], [f32; 3])>> {
        let data = SKELETON_DATA_AT.iter().try_fold(entity, |a, &o| read_u64(a + o))?;
        let plan = self.plan(data)?;
        let (frame, fdata) = frame_of(entity)?;
        let map = self.rotation_map(fdata)?;
        // The frame's part the plan reads, at once.
        let offsets: Vec<usize> = plan.iter().filter_map(|b| map.get(&b.hash).copied()).collect();
        let (lo, hi) = (offsets.iter().min().copied().unwrap_or(0), offsets.iter().max().copied().unwrap_or(0) + 16);
        let mut bytes = vec![0u8; (hi - lo).min(1 << 16)];
        let got = super::healthscan::read(frame + lo, &mut bytes);
        let live = |hash: u32| {
            let o = map.get(&hash)?.checked_sub(lo)?;
            let b = bytes.get(o..o + 16).filter(|_| o + 16 <= got)?;
            let f = |k: usize| f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap_or_default());
            Some([f(0), f(1), f(2), f(3)])
        };
        let pos = pose(&plan, live);
        // Into the world with the entity's own matrix (+0x40 right, +0x50
        // forward, +0x60 up, +0x70 place in its tile).
        let mut m = [0u8; 0x40];
        if super::healthscan::read(entity + 0x40, &mut m) != 0x40 {
            return None;
        }
        let f = |o: usize| f32::from_le_bytes(m[o..o + 4].try_into().unwrap_or_default());
        let tile = |o: usize| f32::from(i16::from_le_bytes(m[o..o + 2].try_into().unwrap_or_default())) * 32.0;
        let (right, forward, up) = ([f(0), f(4), f(8)], [f(0x10), f(0x14), f(0x18)], [f(0x20), f(0x24), f(0x28)]);
        let origin = [f(0x30) + tile(0x3C), f(0x34) + tile(0x3E), f(0x38)];
        let world = |p: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| origin[k] + p[0] * right[k] + p[1] * forward[k] + p[2] * up[k]) };
        Some(bone_lines(&plan, &pos).into_iter().map(|(a, b)| (world(a), world(b))).collect())
    }

    fn plan(&mut self, data: usize) -> Option<std::sync::Arc<Vec<PlanBone>>> {
        if let Some(p) = self.plans.get(&data) {
            return p.clone();
        }
        let plan = (|| {
            let mut n = [0u8; 2];
            super::healthscan::read(data + BONE_COUNT_AT, &mut n);
            let count = usize::from(u16::from_le_bytes(n));
            if !(10..=4000).contains(&count) {
                return None;
            }
            let at = read_u64(data + BONE_RECORDS_AT)?;
            let mut records = vec![0u8; count * BONE_RECORD];
            if super::healthscan::read(at, &mut records) != records.len() {
                return None;
            }
            let names: Vec<Vec<u8>> = (0..count)
                .map(|i| {
                    let ptr = u64::from_le_bytes(records[i * BONE_RECORD + BONE_NAME_AT..i * BONE_RECORD + BONE_NAME_AT + 8].try_into().unwrap_or_default());
                    let mut b = [0u8; 40];
                    let got = if ptr > 0x10000 { super::healthscan::read(ptr as usize, &mut b) } else { 0 };
                    b[..got].split(|&c| c == 0).next().unwrap_or_default().to_vec()
                })
                .collect();
            skeleton_plan(&records, &names).map(std::sync::Arc::new)
        })();
        self.plans.insert(data, plan.clone());
        plan
    }

    fn rotation_map(&mut self, fdata: usize) -> Option<std::sync::Arc<std::collections::HashMap<u32, usize>>> {
        let mut n = [0u8; 4];
        super::healthscan::read(fdata + 0x30, &mut n);
        let count = u32::from_le_bytes(n);
        if let Some(m) = self.rotations.get(&(fdata, count)) {
            return Some(m.clone());
        }
        if !(1..=50_000).contains(&count) {
            return None;
        }
        let table = read_u64(fdata)?;
        let mut t = vec![0u8; count as usize * 12];
        if super::healthscan::read(table, &mut t) != t.len() {
            return None;
        }
        let map: std::collections::HashMap<u32, usize> = t
            .chunks_exact(12)
            .filter(|e| u32::from_le_bytes(e[4..8].try_into().unwrap_or_default()) == ROTATIONS)
            .map(|e| (u32::from_le_bytes(e[0..4].try_into().unwrap_or_default()), usize::from(u16::from_le_bytes(e[10..12].try_into().unwrap_or_default())) * 4))
            .collect();
        let map = std::sync::Arc::new(map);
        if self.rotations.len() > 200 {
            self.rotations.clear();
        }
        self.rotations.insert((fdata, count), map.clone());
        Some(map)
    }
}

/// The entity's shown frame (its buffer) and its frame data: the frame data's
/// list of frames, walked, the one with the highest count.
#[cfg(windows)]
fn frame_of(entity: usize) -> Option<(usize, usize)> {
    let kind = IMAGE.get()?.base + FRAME_KIND_RVA;
    let fdata = FRAME_DATA_AT.iter().try_fold(entity, |a, &o| read_u64(a + o))?;
    let mut node = read_u64(fdata + FRAMES_AT)?;
    let mut best: Option<(u32, usize)> = None;
    for _ in 0..FRAMES_MAX {
        let mut b = [0u8; FRAME_COUNT_AT + 4];
        if super::healthscan::read(node, &mut b) != b.len() {
            break;
        }
        let w = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap_or_default()) as usize;
        // Frames of other frame data share the list (the player in a car,
        // run of 08:52: three before its own); they are passed over.
        let count = u32::from_le_bytes(b[FRAME_COUNT_AT..FRAME_COUNT_AT + 4].try_into().unwrap_or_default());
        if w(8) == fdata && w(16) == kind && w(0) > 0x10000 && best.is_none_or(|(c, _)| count > c) {
            best = Some((count, w(0)));
        }
        match w(FRAME_NEXT_AT) {
            n if n > 0x10000 && n != node => node = n,
            _ => break,
        }
    }
    best.map(|(_, frame)| (frame, fdata))
}

// ---- movement: teleport, super jump, super run ----

/// The player's place: +0x70 (x, y, z within a 32 m tile, the tile's two
/// numbers after them). Writing it does not move the player for good: the
/// physics body keeps a place of its own (runs of 05:50 to 06:08: put back,
/// or stopped by the first thing in the way; the user's run of 06:20: nothing
/// worked). The game moves an entity with the virtual at `SET_MATRIX_SLOT` of
/// its table: the vehicle placing callback calls it (`+0x466`,
/// `call [rax+170h]`: rcx the vehicle, rdx a matrix of four rows, right,
/// forward, up and the place, laid out as at +0x40..+0x80; r8b 1, r9b 1 and a
/// 0 byte on the stack), and that moves the physics with it. Every move here
/// is that call on the player, on thread 4.
pub const PLACE_AT: usize = 0x70;
pub const SET_MATRIX_SLOT: usize = 0x170;
pub const SET_MATRIX_CALL_AT: usize = 0x466;
pub const SET_MATRIX_CALL: [u8; 6] = [0xFF, 0x90, 0x70, 0x01, 0x00, 0x00];
/// Teleport forward: how far the way the camera looks, and how much higher
/// (the player drops from there).
pub const TELEPORT_AHEAD: f32 = 15.0;
pub const TELEPORT_UP: f32 = 1.5;
/// Super jump: rising faster than this (m/s) by itself is a jump; then this
/// much more height is added over that many steps of `MOVE_STEP_MS`.
pub const JUMP_START: f32 = 1.5;
pub const JUMP_EXTRA: f32 = 5.0;
pub const JUMP_STEPS: u32 = 15;
/// Run of 2026-11-30 at 6 fps: the game steps a short time each frame, so a
/// jump rose 0.3 m/s of wall time (0.04 m a frame, 0.17 m in all) and never
/// reached `JUMP_START`. So a jump is also the jump button gone down within
/// `JUMP_PRESS_MS` and the player rising more than `JUMP_RISE` metres in a
/// frame, at any frame rate (one boost per press).
pub const JUMP_PRESS_MS: u64 = 1500;
pub const JUMP_RISE: f32 = 0.01;
/// Super run: moving faster than this (m/s) by itself, each step is taken
/// again this many times more; faster than the last (a vehicle, a fall)
/// nothing is added.
pub const RUN_FROM: f32 = 0.5;
pub const RUN_MORE: f32 = 1.5;
pub const RUN_UNTIL: f32 = 15.0;
pub const MOVE_STEP_MS: u64 = 20;
/// A move posted to thread 4 that has not run after this long is posted again.
pub const MOVE_REPOST_MS: u64 = 500;

/// The destination marked on the game's map (pause menu, Map, A): x, y and
/// the ground's height there (the map's own: 7.5 on land by the start, 0.3 on
/// the sea; runs of 06:55), zero while there is none. The map writes it at
/// `DESTINATION_STORE_AT` (`vmovaps [rip+x], xmm0`, checked at start) and
/// zeroes it when the destination is taken off.
pub const DESTINATION_RVA: usize = 0x76C_FF70;
pub const DESTINATION_STORE_AT: usize = 0x263_9AFD;
pub const DESTINATION_STORE: [u8; 4] = [0xC5, 0xF8, 0x29, 0x05];
/// Teleport to destination: this much over the map's ground height, held
/// there this long (the place is set again every frame) while the world
/// around it loads, then let go.
pub const DESTINATION_UP: f32 = 1.0;
pub const DESTINATION_HOLD_MS: u64 = 2500;

/// The moves asked for and not yet made (metres, added up), when the last one
/// was posted to thread 4, and the moves made since the movement thread last
/// looked (it tells the player's own speed from what it added).
static MOVE_ASKED: Mutex<Option<[f32; 3]>> = Mutex::new(None);
static MOVE_POSTED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static MOVE_MADE: Mutex<[f32; 3]> = Mutex::new([0.0; 3]);
/// A place the player is held at (set every frame) until the time given.
static MOVE_TO: Mutex<Option<([f32; 3], std::time::Instant)>> = Mutex::new(None);
/// The next move is a teleport (put there, not swept there).
static MOVE_WARP: AtomicBool = AtomicBool::new(false);
/// The first move made says so in the log, once.
static MOVE_LOGGED: AtomicBool = AtomicBool::new(false);

/// Asks for the player to be moved by `by` metres (on thread 4, soon).
fn ask_move(by: [f32; 3]) {
    let mut asked = MOVE_ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    let sum = asked.get_or_insert([0.0; 3]);
    for (s, b) in sum.iter_mut().zip(by) {
        *s += b;
    }
}

/// The moves made since the last call.
fn take_made() -> [f32; 3] {
    std::mem::take(&mut *MOVE_MADE.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The bytes at +0x70 for a place in the world: x, y, z within a 32 m tile and
/// the tile's two numbers (rounded towards zero, as the game has them: the
/// player at x -2352.7 was tile -73 and -16.7 within it).
pub fn place_bytes(world: [f32; 3]) -> [u8; 16] {
    let tile = |v: f32| (v / 32.0).trunc().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
    let (tx, ty) = (tile(world[0]), tile(world[1]));
    let mut b = [0u8; 16];
    b[0..4].copy_from_slice(&(world[0] - f32::from(tx) * 32.0).to_le_bytes());
    b[4..8].copy_from_slice(&(world[1] - f32::from(ty) * 32.0).to_le_bytes());
    b[8..12].copy_from_slice(&world[2].to_le_bytes());
    b[12..14].copy_from_slice(&tx.to_le_bytes());
    b[14..16].copy_from_slice(&ty.to_le_bytes());
    b
}

/// A matrix as the set-matrix virtual takes it (16-byte aligned rows).
#[repr(C, align(16))]
pub struct Matrix(pub [u8; 0x40]);

/// The player's matrix (its bytes at +0x40..+0x80) with its place at `world`.
pub fn placed_matrix(rows: &[u8; 0x40], world: [f32; 3]) -> Matrix {
    let mut m = Matrix(*rows);
    m.0[0x30..0x40].copy_from_slice(&place_bytes(world));
    m
}

/// The destination from its 16 bytes (x, y, ground height, x again): `None`
/// while there is none (zeros).
pub fn destination_from(b: &[u8; 16]) -> Option<[f32; 3]> {
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap_or_default());
    let (x, y, z) = (f(0), f(4), f(8));
    let ok = [x, y, z].iter().all(|v| v.is_finite() && v.abs() < 100_000.0) && (x != 0.0 || y != 0.0);
    ok.then_some([x, y, z])
}

/// The player's matrix (its bytes at +0x40..+0x80) moved by `by` metres: the
/// three axes as they are, the place row moved (its tile too).
pub fn moved_matrix(rows: &[u8; 0x40], by: [f32; 3]) -> Matrix {
    let f = |o: usize| f32::from_le_bytes(rows[o..o + 4].try_into().unwrap_or_default());
    let tile = |o: usize| f32::from(i16::from_le_bytes(rows[o..o + 2].try_into().unwrap_or_default())) * 32.0;
    let world = [f(0x30) + tile(0x3C) + by[0], f(0x34) + tile(0x3E) + by[1], f(0x38) + by[2]];
    let mut m = Matrix(*rows);
    m.0[0x30..0x40].copy_from_slice(&place_bytes(world));
    m
}

/// Runs on the title's thread 4: moves the player by the moves asked for, with
/// the virtual the game moves its vehicles with.
#[cfg(windows)]
extern "system" fn invoke_move(_: *const u64) {
    *MOVE_POSTED.lock().unwrap_or_else(PoisonError::into_inner) = None;
    let held = {
        let mut to = MOVE_TO.lock().unwrap_or_else(PoisonError::into_inner);
        if to.is_some_and(|(_, until)| std::time::Instant::now() >= until) {
            *to = None;
        }
        to.map(|(at, _)| at)
    };
    let asked = MOVE_ASKED.lock().unwrap_or_else(PoisonError::into_inner).take();
    if held.is_none() && asked.is_none() {
        return;
    }
    let by = asked.unwrap_or([0.0; 3]);
    let (Some(img), Some(ped)) = (IMAGE.get(), player()) else { return };
    if !img.set_matrix {
        return;
    }
    let in_image = |a: usize| (img.base..img.base + img.size).contains(&a);
    let mut rows = [0u8; 0x40];
    let mut word = [0u8; 8];
    if super::healthscan::read(ped + 0x40, &mut rows) != 0x40 || super::healthscan::read(ped, &mut word) != 8 {
        return;
    }
    let table = u64::from_le_bytes(word) as usize;
    if !in_image(table) || super::healthscan::read(table + SET_MATRIX_SLOT, &mut word) != 8 {
        return;
    }
    let function = u64::from_le_bytes(word) as usize;
    if !in_image(function) {
        return;
    }
    let m = match held {
        Some(at) => placed_matrix(&rows, at),
        None => moved_matrix(&rows, by),
    };
    type SetMatrix = unsafe extern "system" fn(usize, *const Matrix, bool, bool, bool);
    // SAFETY: the player's own virtual at the slot the game moves vehicles
    // with (that call checked at install; the table and the function inside
    // the image), with the arguments the game passes, on the thread it runs on.
    let set: SetMatrix = unsafe { std::mem::transmute::<usize, SetMatrix>(function) };
    // The last argument (0 where the vehicle placing passes it) decides whether
    // the body is swept to the new place (stopped by walls: run of 08:31, a 116 m
    // teleport over houses got 37 m) or put there; teleports put it there.
    let warp = held.is_some() || MOVE_WARP.swap(false, Ordering::Relaxed);
    unsafe { set(ped, &m, true, true, warp) };
    if held.is_none() {
        let mut made = MOVE_MADE.lock().unwrap_or_else(PoisonError::into_inner);
        for (s, b) in made.iter_mut().zip(by) {
            *s += b;
        }
    }
    if !MOVE_LOGGED.swap(true, Ordering::Relaxed) {
        eprintln!("mod menu       moved the player with the game's own set-matrix ({:#x})", function - img.base);
    }
}

/// Teleports, super jump and super run: every `MOVE_STEP_MS` it looks at the
/// player and asks for the moves.
#[cfg(windows)]
fn movement() {
    let mut last: Option<([f32; 3], std::time::Instant)> = None;
    // The moves made since the last frame's place was taken.
    let mut made = [0.0f32; 3];
    let mut boost_left = 0u32;
    // The jump press a boost was given for.
    let mut used_press: Option<std::time::Instant> = None;
    let mut quiet_until = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(MOVE_STEP_MS));
        let teleports = victory_gpu::modmenu::take_teleports();
        if victory_gpu::modmenu::take_destination_teleport() {
            match destination() {
                Some(d) => {
                    let until = std::time::Instant::now() + std::time::Duration::from_millis(DESTINATION_HOLD_MS);
                    *MOVE_TO.lock().unwrap_or_else(PoisonError::into_inner) = Some(([d[0], d[1], d[2] + DESTINATION_UP], until));
                    victory_gpu::modmenu::set_status(&format!("At the destination ({:.0}, {:.0})", d[0], d[1]));
                    eprintln!("mod menu       teleport to the destination ({:.1}, {:.1}, ground {:.1})", d[0], d[1], d[2]);
                    last = None;
                    made = [0.0; 3];
                    quiet_until = until + std::time::Duration::from_millis(500);
                }
                None => victory_gpu::modmenu::set_status("No destination: mark one on the map first (pause menu, Map, A)"),
            }
        }
        let (jump, run) = (victory_gpu::modmenu::super_jump(), victory_gpu::modmenu::super_run());
        if teleports == 0 && !jump && !run {
            last = None;
            made = [0.0; 3];
            take_made();
            continue;
        }
        let Some((pos, forward, _)) = player_frame() else { continue };
        // After the place is read: a move made between the two is taken off
        // now and seen in the place next time, so it evens out.
        let got = take_made();
        for (m, g) in made.iter_mut().zip(got) {
            *m += g;
        }
        let now = std::time::Instant::now();
        if teleports > 0 {
            let (dir, _, _) = spot_direction(camera().map(|c| c.forward), forward, 1.0, 0.0);
            let k = TELEPORT_AHEAD * teleports as f32;
            ask_move([dir[0] * k, dir[1] * k, TELEPORT_UP]);
            MOVE_WARP.store(true, Ordering::Relaxed);
            last = None;
            made = [0.0; 3];
            boost_left = 0;
            quiet_until = now + std::time::Duration::from_millis(700);
            continue;
        }
        // The place changes once a game frame (every 30 to 200 ms), not every
        // look: the step is taken from one frame's place to the next.
        let Some((before, at)) = last else {
            last = Some((pos, now));
            made = [0.0; 3];
            continue;
        };
        if pos == before {
            continue;
        }
        last = Some((pos, now));
        let made_now = std::mem::take(&mut made);
        if now < quiet_until {
            continue;
        }
        let dt = now.duration_since(at).as_secs_f32().max(0.001);
        // The player's own step: what it moved, less what was added.
        let step = [pos[0] - before[0] - made_now[0], pos[1] - before[1] - made_now[1], pos[2] - before[2] - made_now[2]];
        let up = step[2] / dt;
        let ground = (step[0] * step[0] + step[1] * step[1]).sqrt() / dt;
        let mut by = [0.0f32; 3];
        if jump {
            let press = victory_gpu::modmenu::jump_pressed()
                .filter(|t| Some(*t) != used_press && t.elapsed() < std::time::Duration::from_millis(JUMP_PRESS_MS));
            let pressed_and_rising = press.is_some() && step[2] > JUMP_RISE;
            if boost_left == 0 && ground < RUN_UNTIL && (pressed_and_rising || up > JUMP_START) {
                boost_left = JUMP_STEPS;
                used_press = victory_gpu::modmenu::jump_pressed();
            }
            if boost_left > 0 {
                by[2] += JUMP_EXTRA / JUMP_STEPS as f32;
                boost_left -= 1;
            }
        }
        if run && ground > RUN_FROM && ground < RUN_UNTIL && up.abs() < 3.0 {
            by[0] += step[0] * RUN_MORE;
            by[1] += step[1] * RUN_MORE;
        }
        if by != [0.0; 3] {
            ask_move(by);
        }
    }
}

/// The row and distance for a spot `ahead` metres in front and `right`
/// metres to the right of the player.
pub fn row_and_distance(ahead: f32, right: f32) -> (u8, f32) {
    if right != 0.0 { (SIDE_ROW, right) } else { (AHEAD_ROW, ahead) }
}

/// Where a rel32 operand at `at` (offset in `code`, which starts at `rva`)
/// points, the instruction ending `end` bytes after the operand's start.
pub fn rel32_target(code: &[u8], rva: usize, at: usize, end: usize) -> Option<usize> {
    let rel = i32::from_le_bytes(code.get(at..at + 4)?.try_into().ok()?);
    Some((rva + at + end).wrapping_add_signed(rel as isize))
}

/// Whether the code at the four places is what build 1.0.2.1 has there
/// (`spawn` from the routine's start to past its read of the player).
pub fn code_matches(spawn: &[u8], post: &[u8], cheat8: &[u8], mark: &[u8]) -> bool {
    let reads_player = spawn.get(PLAYER_LOAD_AT..PLAYER_LOAD_AT + 3) == Some(&[0x48, 0x8B, 0x05][..])
        && rel32_target(spawn, SPAWN_RVA, PLAYER_LOAD_AT + 3, 4) == Some(PLAYER_RVA);
    let places = spawn.get(ROW_LOAD_AT..ROW_LOAD_AT + 5) == Some(&ROW_BYTES[..])
        && spawn.get(DISTANCE_LOAD_AT..DISTANCE_LOAD_AT + 5) == Some(&DISTANCE_BYTES[..])
        && spawn.get(HEIGHT_LOAD_AT..HEIGHT_LOAD_AT + 4) == Some(&HEIGHT_BYTES[..])
        && spawn.len() >= HEIGHT_AT + 4;
    // The cheat calls the spawn routine.
    let cheat_calls_spawn = cheat8.get(..6) == Some(&[0x48, 0x83, 0xEC, 0x28, 0x48, 0xB9][..])
        && cheat8.get(14) == Some(&0xE8)
        && rel32_target(cheat8, CHEAT8_RVA, 15, 4) == Some(SPAWN_RVA);
    // The mark reads the session counter (`mov eax,[rip+x]` at +0x17) and
    // compares it with the one remembered (`cmp eax,[rip+y]` at +0x1d).
    let mark_reads = mark.get(0x17..0x19) == Some(&[0x8B, 0x05][..])
        && rel32_target(mark, MARK_RVA, 0x19, 4) == Some(SESSION_RVA)
        && mark.get(0x1D..0x1F) == Some(&[0x3B, 0x05][..])
        && rel32_target(mark, MARK_RVA, 0x1F, 4) == Some(MARKED_RVA);
    let reads_last = spawn.get(LAST_VEHICLE_LOAD_AT..LAST_VEHICLE_LOAD_AT + 2) == Some(&[0x8B, 0x0D][..])
        && rel32_target(spawn, SPAWN_RVA, LAST_VEHICLE_LOAD_AT + 2, 4) == Some(LAST_VEHICLE_RVA);
    spawn.starts_with(&SPAWN_BYTES) && post.starts_with(&POST_BYTES) && cheat_calls_spawn && mark_reads && reads_player && places && reads_last
}

/// A delegate as the title's thread messages take it.
#[repr(C)]
struct Delegate {
    payload: *const c_void,
    invoke: usize,
    copy: usize,
    destroy: usize,
}

struct Image {
    base: usize,
    size: usize,
    /// Our distance and height (two f32) the routine reads, if they were put
    /// in place.
    numbers: Option<usize>,
    /// The finishing callback reads them too (its code checked and patched).
    place: bool,
    /// The callback moves the vehicle with the virtual at `SET_MATRIX_SLOT`
    /// (its call checked): the player is moved with it too.
    set_matrix: bool,
    /// The map's destination is at `DESTINATION_RVA` (its store checked).
    destination: bool,
}

static IMAGE: OnceLock<Image> = OnceLock::new();

/// Sets spawning up for the image mapped at `base` (`size` bytes), with the
/// mod menu on; off when the code is not where build 1.0.2.1 has it.
///
/// # Safety
///
/// `base` starts the title's image, mapped for `size` bytes.
#[cfg(windows)]
pub unsafe fn install(base: usize, size: usize) {
    if !victory_gpu::modmenu::enabled() {
        return;
    }
    let need = [SPAWN_RVA + 0xE0, POST_RVA + 16, CHEAT8_RVA + 32, MARK_RVA + 48].into_iter().max().unwrap_or(0);
    if size < need {
        eprintln!("spawn          the image is smaller than build 1.0.2.1's; off");
        return;
    }
    // SAFETY: the caller's contract: all of it is mapped, and nothing of it
    // has run yet.
    let bytes = |rva: usize, len: usize| unsafe { victory_loader::image_bytes(base + rva, len) };
    let (Some(spawn), Some(post), Some(cheat8), Some(mark)) =
        (bytes(SPAWN_RVA, 0xE0), bytes(POST_RVA, 16), bytes(CHEAT8_RVA, 32), bytes(MARK_RVA, 48))
    else {
        eprintln!("spawn          the title's code cannot be read; off");
        return;
    };
    if !code_matches(spawn, post, cheat8, mark) {
        eprintln!("spawn          the vehicle cheats' code is not where build 1.0.2.1 has it; off");
        return;
    }
    // SAFETY: the caller's contract; nothing of the image has run yet.
    let numbers = unsafe { place_numbers(base, size) };
    // SAFETY: as above.
    let place = numbers.is_some_and(|n| unsafe { point_place(base, size, n) });
    // SAFETY: the caller's contract.
    let set_matrix = size > PLACE_RVA + SET_MATRIX_CALL_AT + SET_MATRIX_CALL.len()
        && unsafe { victory_loader::image_bytes(base + PLACE_RVA + SET_MATRIX_CALL_AT, SET_MATRIX_CALL.len()) } == Some(&SET_MATRIX_CALL[..]);
    if !set_matrix {
        eprintln!("spawn          the game's move-an-entity call is not where build 1.0.2.1 has it; no teleport, super run or super jump");
    }
    // SAFETY: the caller's contract.
    let store = (size > DESTINATION_STORE_AT + 8).then(|| unsafe { victory_loader::image_bytes(base + DESTINATION_STORE_AT, 8) }).flatten();
    let destination = store.is_some_and(|b| b[..4] == DESTINATION_STORE && rel32_target(b, DESTINATION_STORE_AT, 4, 4) == Some(DESTINATION_RVA));
    if !destination {
        eprintln!("spawn          the map's destination is not where build 1.0.2.1 has it; no Teleport to destination");
    }
    let _ = IMAGE.set(Image { base, size, numbers, place, set_matrix, destination });
    victory_gpu::modmenu::set_spawn_ready(true);
    if let Err(e) = std::thread::Builder::new().name("victory spawn marker".into()).spawn(show_marker) {
        eprintln!("spawn          no thread for the box in the game ({e})");
    }
    // The wallhack: only with the pool table where build 1.0.2.1 has it.
    // SAFETY: the caller's contract.
    let lea = unsafe { victory_loader::image_bytes(base + POOL_TABLE_LEA_RVA, 7) };
    let pools_ok = lea.is_some_and(|b| b[..3] == [0x48, 0x8D, 0x05] && rel32_target(b, POOL_TABLE_LEA_RVA, 3, 4) == Some(POOL_TABLE_RVA));
    if !pools_ok {
        eprintln!("spawn          the entity pools are not where build 1.0.2.1 has them; no wallhack");
    }
    if let Err(e) = std::thread::Builder::new().name("victory wallhack".into()).spawn(move || show_wallhack(pools_ok)) {
        eprintln!("spawn          no thread for the wallhack ({e})");
    }
    if let Err(e) = std::thread::Builder::new().name("victory movement".into()).spawn(movement) {
        eprintln!("spawn          no thread for super jump, super run and teleport ({e})");
    }
    match numbers {
        Some(_) => eprintln!("spawn          ready: Spawn vehicle runs the title's own vehicle-cheat routine, at the menu's Spawn spot"),
        None => eprintln!("spawn          ready: Spawn vehicle runs the title's own vehicle-cheat routine (10 m ahead: the spot could not be set up)"),
    }
}

/// Puts our distance and height near the image (the reads are rip-relative:
/// within 2 GiB) and points the routine's two reads at them.
///
/// # Safety
///
/// As `install`'s; the routine has not run yet.
#[cfg(windows)]
unsafe fn place_numbers(base: usize, size: usize) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    let mut at = (base + size + 0xFFFF) & !0xFFFF;
    let mut page = 0usize;
    for _ in 0..4096 {
        // SAFETY: an allocation at a free address, or nothing.
        page = unsafe { VirtualAlloc(at as *const _, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        if page != 0 {
            break;
        }
        at += 0x10000;
    }
    if page == 0 {
        return None;
    }
    // SAFETY: our fresh page: the distance, the height, the frame's pointer and
    // the frame (ahead +y, right +x until the first vehicle sets it).
    unsafe {
        (page as *mut f32).write(10.0);
        ((page + 4) as *mut f32).write(HEIGHT);
        ((page + FRAME_POINTER_AT) as *mut u64).write((page + FRAME_AT) as u64);
        ((page + FRAME_AT + 0x40) as *mut [f32; 4]).write([1.0, 0.0, 0.0, 0.0]);
        ((page + FRAME_AT + 0x50) as *mut [f32; 4]).write([0.0, 1.0, 0.0, 0.0]);
    }
    let rel = |target: usize, end: usize| i32::try_from(target as i64 - (base + SPAWN_RVA + end) as i64).ok();
    let (distance, height, frame) = (rel(page, DISTANCE_AT + 4)?, rel(page + 4, HEIGHT_AT + 4)?, rel(page + FRAME_POINTER_AT, PLAYER_LOAD_AT + 7)?);
    // SAFETY: the caller's contract: three operands inside the routine
    // (checked), nothing running.
    let done = unsafe {
        victory_loader::write_image(base + SPAWN_RVA + DISTANCE_AT, &distance.to_le_bytes())
            && victory_loader::write_image(base + SPAWN_RVA + HEIGHT_AT, &height.to_le_bytes())
            && victory_loader::write_image(base + SPAWN_RVA + PLAYER_LOAD_AT + 3, &frame.to_le_bytes())
    };
    done.then_some(page)
}

/// Points the finishing callback's distance and height reads at our numbers,
/// if its code is what build 1.0.2.1 has.
///
/// # Safety
///
/// As `install`'s; the callback has not run yet.
#[cfg(windows)]
unsafe fn point_place(base: usize, size: usize, numbers: usize) -> bool {
    if size < PLACE_RVA + 0x190 {
        return false;
    }
    // SAFETY: the caller's contract.
    let Some(place) = (unsafe { victory_loader::image_bytes(base + PLACE_RVA, 0x190) }) else { return false };
    if !place_matches(place) {
        eprintln!("spawn          the vehicle's placing is not where build 1.0.2.1 has it; the game keeps choosing the spot");
        return false;
    }
    let rel = |target: usize, end: usize| i32::try_from(target as i64 - (base + PLACE_RVA + end) as i64).ok();
    let (Some(distance), Some(height), Some(frame)) = (
        rel(numbers, PLACE_DISTANCE_LOAD_AT + 9),
        rel(numbers + 4, PLACE_HEIGHT_LOAD_AT + 8),
        rel(numbers + FRAME_POINTER_AT, PLACE_PLAYER_LOAD_AT + 7),
    ) else {
        return false;
    };
    // SAFETY: three operands inside the callback (checked), nothing running.
    unsafe {
        victory_loader::write_image(base + PLACE_RVA + PLACE_DISTANCE_LOAD_AT + 5, &distance.to_le_bytes())
            && victory_loader::write_image(base + PLACE_RVA + PLACE_HEIGHT_LOAD_AT + 4, &height.to_le_bytes())
            && victory_loader::write_image(base + PLACE_RVA + PLACE_PLAYER_LOAD_AT + 3, &frame.to_le_bytes())
    }
}

/// Sets the routine's row and distance for the menu's Spawn spot (on the
/// title's thread 4, the only one that runs the routine).
#[cfg(windows)]
fn aim(img: &Image) {
    let Some(numbers) = img.numbers else { return };
    let (ahead, right) = victory_gpu::modmenu::spawn_spot();
    let player_forward = player_frame().map_or([0.0, 1.0, 0.0], |(_, f, _)| f);
    let (dir, perp, distance) = spot_direction(camera().map(|c| c.forward), player_forward, ahead, right);
    // SAFETY: our own page: the distance and the frame both reads use.
    unsafe {
        (numbers as *mut f32).write_volatile(distance);
        ((numbers + FRAME_AT + 0x40) as *mut [f32; 4]).write_volatile([perp[0], perp[1], 0.0, 0.0]);
        ((numbers + FRAME_AT + 0x50) as *mut [f32; 4]).write_volatile([dir[0], dir[1], 0.0, 0.0]);
    }
    // The rows are the frame's ahead (+0x50) and right (+0x40), as the game has them.
    let (row, other) = (AHEAD_ROW, SIDE_ROW);
    let mut bytes = vec![(img.base + SPAWN_RVA + ROW_AT, row)];
    if img.place {
        bytes.push((img.base + PLACE_RVA + PLACE_FIRST_ROW_LOAD_AT + 4, row));
        bytes.push((img.base + PLACE_RVA + PLACE_OTHER_ROW_LOAD_AT + 4, other));
    }
    for (at, want) in bytes {
        let mut now = [0u8; 1];
        if super::healthscan::read(at, &mut now) == 1 && now[0] != want {
            // SAFETY: one byte of the routine or its callback (checked at
            // install), which only this thread runs.
            unsafe { victory_loader::write_image(at, &[want]) };
        }
    }
}

/// The title's cheat function `id` (0 to 15), read from its table, when the
/// table holds what build 1.0.2.1 has there (ids 7 and 8 checked).
#[cfg(windows)]
fn cheat_function(img: &Image, id: usize) -> Option<usize> {
    let entry = |i: usize| {
        let mut b = [0u8; 8];
        (super::healthscan::read(img.base + CHEAT_TABLE_RVA + i * 8, &mut b) == 8).then(|| u64::from_le_bytes(b) as usize)
    };
    let table_is_ours = entry(7)? == img.base + CHEAT7_RVA && entry(8)? == img.base + CHEAT8_RVA;
    (table_is_ours && id < CHEAT_COUNT).then(|| entry(id)).flatten().filter(|&f| f > img.base)
}

/// The player's character object, when the spawn routine's code was found
/// where build 1.0.2.1 has it (its read of the player checked): `None`
/// without one (menus, loading) or without the check.
#[cfg(windows)]
pub fn player() -> Option<usize> {
    let img = IMAGE.get()?;
    let mut b = [0u8; 8];
    (super::healthscan::read(img.base + PLAYER_RVA, &mut b) == 8)
        .then(|| u64::from_le_bytes(b) as usize)
        .filter(|&p| p != 0)
}

/// Called on a title thread (each time the title reads its gamepad): posts
/// the vehicles the menu asked for to the title's thread 4.
#[cfg(windows)]
pub fn on_title_thread() {
    let Some(img) = IMAGE.get() else { return };
    let ids = victory_gpu::modmenu::take_spawns();
    let cheats = victory_gpu::modmenu::take_game_cheats();
    // A move asked for, and none posted (or the last one long ago).
    let wanted = MOVE_ASKED.lock().unwrap_or_else(PoisonError::into_inner).is_some()
        || MOVE_TO.lock().unwrap_or_else(PoisonError::into_inner).is_some();
    let move_due = wanted && {
        let mut posted = MOVE_POSTED.lock().unwrap_or_else(PoisonError::into_inner);
        let due = posted.is_none_or(|t| t.elapsed() > std::time::Duration::from_millis(MOVE_REPOST_MS));
        if due {
            *posted = Some(std::time::Instant::now());
        }
        due
    };
    if ids.is_empty() && cheats.is_empty() && !move_due {
        return;
    }
    type Post = unsafe extern "system" fn(i32, *const Delegate);
    // SAFETY: checked at install to be the post routine.
    let post: Post = unsafe { std::mem::transmute::<usize, Post>(img.base + POST_RVA) };
    let send = |payload: u64, invoke: extern "system" fn(*const u64)| {
        let delegate = Delegate {
            payload: (&raw const payload).cast(),
            invoke: invoke as usize,
            copy: copy as extern "system" fn(*mut u64, *const u64) as usize,
            destroy: destroy as extern "system" fn(*mut u64) as usize,
        };
        // SAFETY: the title's post with a delegate of its layout; the payload
        // is copied before it returns.
        unsafe { post(GAME_THREAD, &delegate) };
    };
    for id in ids {
        tracing::info!(id = format_args!("{id:#018x}"), "mod menu: vehicle posted to the title's thread {GAME_THREAD}");
        send(id, invoke);
    }
    if move_due {
        send(0, invoke_move);
    }
    for id in cheats {
        match cheat_function(img, id) {
            Some(_) => {
                tracing::info!(id, "mod menu: cheat posted to the title's thread {GAME_THREAD}");
                send(id as u64, invoke_cheat);
            }
            None => victory_gpu::modmenu::set_status("That cheat is not where this build has it"),
        }
    }
}

/// Runs on the title's thread 4: the title's cheat function `id`, with the
/// "cheats were used" mark set as already given (saving stays on).
#[cfg(windows)]
extern "system" fn invoke_cheat(payload: *const u64) {
    let Some(img) = IMAGE.get() else { return };
    if payload.is_null() {
        return;
    }
    // SAFETY: the queue's copy of our payload.
    let id = unsafe { payload.read_unaligned() } as usize;
    if player().is_none() {
        victory_gpu::modmenu::set_status("No player yet: use cheats once you are in the game");
        return;
    }
    let Some(function) = cheat_function(img, id) else { return };
    keep_saving(img);
    // SAFETY: the title's own cheat function (its table checked), on the
    // thread its cheats run on; it takes nothing.
    let cheat: unsafe extern "system" fn() = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn()>(function) };
    unsafe { cheat() };
}

/// Sets the "cheats were used" mark as already given for this session, so
/// the title keeps saving on.
#[cfg(windows)]
fn keep_saving(img: &Image) {
    let mut session = [0u8; 4];
    if super::healthscan::read(img.base + SESSION_RVA, &mut session) == 4 {
        write_u32(img.base + MARKED_RVA, u32::from_le_bytes(session));
    }
}

/// Runs on the title's thread 4: the spawn routine, the "cheats were used"
/// mark first set as already given for this session.
#[cfg(windows)]
extern "system" fn invoke(payload: *const u64) {
    let Some(img) = IMAGE.get() else { return };
    if payload.is_null() {
        return;
    }
    // SAFETY: the queue's copy of our payload.
    let id = unsafe { payload.read_unaligned() };
    // No player (a menu, a loading screen): the routine would read through
    // nothing.
    if player().is_none() {
        victory_gpu::modmenu::set_status("No player yet: spawn once you are in the game");
        return;
    }
    keep_saving(img);
    aim(img);
    // Earlier cars stay: no last cheat vehicle for the routine to remove.
    let last = img.base + LAST_VEHICLE_RVA;
    let mut b = [0u8; 4];
    if super::healthscan::read(last, &mut b) == 4 {
        write_u32(last, u32::from_le_bytes(b) | NO_VEHICLE);
    }
    type Spawn = unsafe extern "system" fn(u64);
    // SAFETY: checked at install to be the routine the vehicle cheats call,
    // on the thread they call it on.
    let spawn: Spawn = unsafe { std::mem::transmute::<usize, Spawn>(img.base + SPAWN_RVA) };
    unsafe { spawn(id) };
    // "Get in after spawning": once the callback writes the new car's handle.
    if victory_gpu::modmenu::get_in() {
        let started = std::thread::Builder::new().name("victory get in".into()).spawn(move || get_in_when_made(last));
        if let Err(e) = started {
            tracing::warn!(error = %e, "mod menu: no thread to get in");
        }
    }
}

/// Waits for the new car (its handle at `last`), then has the player enter it
/// with the game's own enter-vehicle button.
#[cfg(windows)]
fn get_in_when_made(last: usize) {
    let began = std::time::Instant::now();
    while began.elapsed() < std::time::Duration::from_millis(GET_IN_WAIT_MS) {
        let mut b = [0u8; 4];
        if super::healthscan::read(last, &mut b) == 4 && u32::from_le_bytes(b) & NO_VEHICLE != NO_VEHICLE {
            let handle = u32::from_le_bytes(b);
            eprintln!("mod menu       get in: the car is there after {} ms (handle {handle:#x})", began.elapsed().as_millis());
            let index = (handle & NO_VEHICLE) as usize;
            let car = || IMAGE.get().and_then(|img| vehicle_frame(img, index));
            match car() {
                Some(_) => {
                    // Wait for it to land (it is made 2 m up and drops).
                    let landing = std::time::Instant::now();
                    let mut last_z = f32::NAN;
                    let mut still = 0;
                    while landing.elapsed() < std::time::Duration::from_millis(GET_IN_LAND_MS) && still < 3 {
                        std::thread::sleep(std::time::Duration::from_millis(GET_IN_LAND_STEP_MS));
                        let z = car().map_or(f32::NAN, |(p, _, _)| p[2]);
                        still = if (z - last_z).abs() < 0.02 { still + 1 } else { 0 };
                        last_z = z;
                    }
                    let near = car().zip(player_frame()).filter(|((c, _, _), (p, _, _))| {
                        let d = add(*c, *p, -1.0);
                        dot(d, d).sqrt() < GET_IN_REACH
                    });
                    if let Some(((pos, forward, right), _)) = near {
                        let at = beside_driver_door(pos, forward, right);
                        let until = std::time::Instant::now() + std::time::Duration::from_millis(GET_IN_PLACE_MS);
                        *MOVE_TO.lock().unwrap_or_else(PoisonError::into_inner) = Some((at, until));
                        eprintln!(
                            "mod menu       get in: car {index} at ({:.1}, {:.1}, {:.1}) after {} ms; the player put by its driver's door",
                            pos[0],
                            pos[1],
                            pos[2],
                            landing.elapsed().as_millis()
                        );
                        std::thread::sleep(std::time::Duration::from_millis(GET_IN_PLACE_MS + 300));
                    } else {
                        eprintln!("mod menu       get in: car {index} is not near the player; pressing Y where the player is");
                    }
                }
                None => {
                    eprintln!("mod menu       get in: no car at index {index} of the vehicle pool; pressing Y where the player is");
                    std::thread::sleep(std::time::Duration::from_millis(GET_IN_AFTER_MS));
                }
            }
            // The player's state: where it is and how many values its frame
            // data has (getting in changes it).
            let state = || {
                let place = player_frame().map(|(p, _, _)| p);
                let values = player().and_then(|e| FRAME_DATA_AT.iter().try_fold(e, |a, &o| read_u64(a + o))).map(|fd| {
                    let mut n = [0u8; 4];
                    super::healthscan::read(fd + 0x30, &mut n);
                    u32::from_le_bytes(n)
                });
                (place, values)
            };
            for attempt in 1..=GET_IN_TRIES {
                let (before, values) = state();
                victory_gpu::modmenu::hold_pad(victory_gpu::modmenu::ENTER_VEHICLE, GET_IN_HOLD_MS);
                std::thread::sleep(std::time::Duration::from_millis(GET_IN_CHECK_MS));
                let (after, values_after) = state();
                let moved = matches!((before, after), (Some(a), Some(b)) if ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() > 0.5);
                if moved || values_after != values {
                    eprintln!("mod menu       get in: the player is getting in (tap {attempt})");
                    return;
                }
            }
            victory_gpu::modmenu::set_status("Get in: could not reach the car (walk to it and press Y)");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    victory_gpu::modmenu::set_status("Get in: the car did not appear");
}

#[cfg(windows)]
extern "system" fn copy(dst: *mut u64, src: *const u64) {
    if !dst.is_null() && !src.is_null() {
        // SAFETY: the queue's slot (room for 0x80 bytes) and our payload.
        unsafe { dst.write_unaligned(src.read_unaligned()) };
    }
}

#[cfg(windows)]
extern "system" fn destroy(_: *mut u64) {}

/// A 4-byte write to the title's data, its page opened first if the loader
/// guards it.
#[cfg(windows)]
fn write_u32(at: usize, v: u32) {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
    };
    victory_gpu::kernel_will_write(at, 4);
    // SAFETY: a query; then a write of 4 bytes to a committed, writable page.
    unsafe {
        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        if VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
            return;
        }
        if info.State == MEM_COMMIT && info.Protect & (PAGE_READWRITE | PAGE_EXECUTE_READWRITE | PAGE_WRITECOPY) != 0 {
            std::ptr::write_volatile(at as *mut u32, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made-up stand-ins for the title's code at the places the menu checks:
    // zeros, except the bytes `code_matches` and `place_matches` look at,
    // filled as build 1.0.2.1 has them. No bytes of the game are kept here.
    const fn put<const N: usize>(mut code: [u8; N], at: usize, bytes: &[u8]) -> [u8; N] {
        let mut i = 0;
        while i < bytes.len() {
            code[at + i] = bytes[i];
            i += 1;
        }
        code
    }

    /// A RIP-relative displacement at `at` (its instruction ends right after
    /// it) that reaches `target` from code at `rva`.
    const fn rel<const N: usize>(code: [u8; N], rva: usize, at: usize, target: usize) -> [u8; N] {
        let d = (target as i64 - (rva + at + 4) as i64) as i32;
        put(code, at, &d.to_le_bytes())
    }

    const SPAWN: [u8; 0xE0] = {
        let c = put([0; 0xE0], 0, &SPAWN_BYTES);
        let c = put(c, LAST_VEHICLE_LOAD_AT, &[0x8B, 0x0D]); // mov ecx,[rip+x]
        let c = rel(c, SPAWN_RVA, LAST_VEHICLE_LOAD_AT + 2, LAST_VEHICLE_RVA);
        let c = put(c, PLAYER_LOAD_AT, &[0x48, 0x8B, 0x05]); // mov rax,[rip+x]
        let c = rel(c, SPAWN_RVA, PLAYER_LOAD_AT + 3, PLAYER_RVA);
        let c = put(c, ROW_LOAD_AT, &ROW_BYTES);
        let c = put(c, DISTANCE_LOAD_AT, &DISTANCE_BYTES);
        let c = rel(c, SPAWN_RVA, DISTANCE_AT, GAME_DISTANCE_RVA);
        let c = put(c, HEIGHT_LOAD_AT, &HEIGHT_BYTES);
        rel(c, SPAWN_RVA, HEIGHT_AT, GAME_HEIGHT_RVA)
    };
    const POST: [u8; 16] = put([0; 16], 0, &POST_BYTES);
    const CHEAT8: [u8; 26] = {
        let c = put([0; 26], 0, &[0x48, 0x83, 0xEC, 0x28, 0x48, 0xB9]); // sub rsp,28h; mov rcx,imm64
        let c = put(c, 14, &[0xE8]); // call rel32
        rel(c, CHEAT8_RVA, 15, SPAWN_RVA)
    };
    const MARK: [u8; 48] = {
        let c = put([0; 48], 0x17, &[0x8B, 0x05]); // mov eax,[rip+x]
        let c = rel(c, MARK_RVA, 0x19, SESSION_RVA);
        let c = put(c, 0x1D, &[0x3B, 0x05]); // cmp eax,[rip+y]
        rel(c, MARK_RVA, 0x1F, MARKED_RVA)
    };

    #[test]
    fn the_cheat_calls_the_spawn_routine_and_the_mark_reads_the_counters() {
        assert_eq!(rel32_target(&CHEAT8, CHEAT8_RVA, 15, 4), Some(SPAWN_RVA));
        assert_eq!(rel32_target(&MARK, MARK_RVA, 0x19, 4), Some(SESSION_RVA));
        assert_eq!(rel32_target(&MARK, MARK_RVA, 0x1F, 4), Some(MARKED_RVA));
        assert_eq!(rel32_target(&SPAWN, SPAWN_RVA, PLAYER_LOAD_AT + 3, 4), Some(PLAYER_RVA));
        assert_eq!(rel32_target(&SPAWN, SPAWN_RVA, LAST_VEHICLE_LOAD_AT + 2, 4), Some(LAST_VEHICLE_RVA));
        assert!(code_matches(&SPAWN, &POST, &CHEAT8, &MARK));
        assert!(!code_matches(&SPAWN[..0x20], &POST, &CHEAT8, &MARK), "the player's read must be there");
    }

    #[test]
    fn other_code_is_refused() {
        let mut cheat = CHEAT8;
        cheat[15] ^= 1;
        assert!(!code_matches(&SPAWN, &POST, &cheat, &MARK), "a cheat calling elsewhere");
        let mut spawn = SPAWN;
        spawn[0] = 0x55;
        assert!(!code_matches(&spawn, &POST, &CHEAT8, &MARK));
        assert!(!code_matches(&SPAWN, &POST[..4], &CHEAT8, &MARK), "too short");
        let mut mark = MARK;
        mark[0x1F] ^= 1;
        assert!(!code_matches(&SPAWN, &POST, &CHEAT8, &mark), "a mark reading elsewhere");
    }

    #[test]
    fn the_spot_picks_the_row_and_the_distance() {
        assert_eq!(&SPAWN[ROW_LOAD_AT..ROW_LOAD_AT + 5], &ROW_BYTES, "vmovaps xmm6,[rax+50h]");
        assert_eq!(SPAWN[ROW_AT], AHEAD_ROW, "the game's own: ahead");
        assert_eq!(rel32_target(&SPAWN, SPAWN_RVA, DISTANCE_AT, 4), Some(0x615_9BD0), "the game's 10 m");
        assert_eq!(rel32_target(&SPAWN, SPAWN_RVA, HEIGHT_AT, 4), Some(0x615_9BD4), "the game's 2 m");
        assert_eq!(row_and_distance(5.0, 0.0), (AHEAD_ROW, 5.0));
        assert_eq!(row_and_distance(-6.0, 0.0), (AHEAD_ROW, -6.0), "behind: a negative distance");
        assert_eq!(row_and_distance(0.0, -4.0), (SIDE_ROW, -4.0));
        let mut changed = SPAWN;
        changed[HEIGHT_LOAD_AT] = 0x90;
        assert!(!code_matches(&changed, &POST, &CHEAT8, &MARK), "the height read must be there");
    }

    const PLACE: [u8; 0x190] = {
        let c = put([0; 0x190], PLACE_PLAYER_LOAD_AT, &[0x48, 0x8B, 0x05]); // mov rax,[rip+x]
        let c = rel(c, PLACE_RVA, PLACE_PLAYER_LOAD_AT + 3, PLAYER_RVA);
        let c = put(c, PLACE_DISTANCE_LOAD_AT, &DISTANCE_BYTES);
        let c = rel(c, PLACE_RVA, PLACE_DISTANCE_LOAD_AT + 5, GAME_DISTANCE_RVA);
        let c = put(c, PLACE_HEIGHT_LOAD_AT, &PLACE_HEIGHT_BYTES);
        let c = rel(c, PLACE_RVA, PLACE_HEIGHT_LOAD_AT + 4, GAME_HEIGHT_RVA);
        let c = put(c, PLACE_FIRST_ROW_LOAD_AT, &PLACE_FIRST_ROW_BYTES);
        put(c, PLACE_OTHER_ROW_LOAD_AT, &PLACE_OTHER_ROW_BYTES)
    };

    #[test]
    fn the_placing_callback_reads_the_games_ten_metres_and_both_rows() {
        assert!(place_matches(&PLACE));
        assert_eq!(PLACE[PLACE_FIRST_ROW_LOAD_AT + 4], AHEAD_ROW);
        assert_eq!(PLACE[PLACE_OTHER_ROW_LOAD_AT + 4], SIDE_ROW);
        let mut other = PLACE;
        other[PLACE_DISTANCE_LOAD_AT + 5] ^= 1;
        assert!(!place_matches(&other), "reading elsewhere than the game's 10 m");
        assert!(!place_matches(&PLACE[..0x180]), "too short");
    }

    #[test]
    fn the_box_sits_at_the_spot_and_projects_onto_the_window() {
        // A player at the origin facing +y (right +x), the box 5 m ahead.
        let c = box_corners([0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 5.0, 0.0);
        assert_eq!(c[0], [1.0, 7.3, 0.0], "front right, on the ground");
        assert_eq!(c[2], [-1.0, 2.7, 0.0]);
        assert_eq!(c[4][2], 1.5, "the top");
        // A camera 3 m behind and 2 m up, looking along +y, 90 degrees tall.
        let cam = Camera { pos: [0.0, -3.0, 2.0], right: [1.0, 0.0, 0.0], forward: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0], tan_half_w: 1.0, tan_half_h: 1.0 };
        assert_eq!(project(&cam, [0.0, 7.0, 2.0]), Some([0.5, 0.5]), "straight ahead: the middle");
        let [x, y] = project(&cam, [1.0, 7.0, 0.0]).unwrap_or_default();
        assert!(x > 0.5 && y > 0.5, "right and below");
        assert_eq!(project(&cam, [0.0, -5.0, 2.0]), None, "behind the camera");
    }

    #[test]
    fn the_wallhack_finds_its_kind_near_the_player() {
        // Three items of 0x100 bytes: a person 10 m away, a vehicle, a person 300 m away.
        let mut bytes = vec![0u8; 0x300];
        let put = |b: &mut [u8], ty: u8, x: f32| {
            b[0x30] = ty;
            b[0x70..0x74].copy_from_slice(&x.to_le_bytes());
        };
        put(&mut bytes[0..0x100], PEOPLE, 10.0);
        put(&mut bytes[0x100..0x200], VEHICLES, 5.0);
        put(&mut bytes[0x200..0x300], PEOPLE, 300.0);
        let near = entities_near(&bytes, 0x100, PEOPLE, [0.0; 3], WALLHACK_RANGE);
        assert_eq!(near, vec![([10.0, 0.0, 0.0], 10.0, 0, 0)]);
        // A human's model and an animal's (as read in the run of 05:40).
        let mut model = vec![0u8; ANIMAL_SIZE_AT + 4];
        assert!(is_human(&model));
        model[ANIMAL_HASH_AT..ANIMAL_HASH_AT + 4].copy_from_slice(&0xadef_ea6du32.to_le_bytes());
        model[ANIMAL_SIZE_AT..ANIMAL_SIZE_AT + 4].copy_from_slice(&0.075f32.to_le_bytes());
        assert!(!is_human(&model), "a bird");
        assert!(!is_human(&model[..0x100]), "too short to tell");
        assert_eq!(entities_near(&bytes, 0x100, VEHICLES, [0.0; 3], WALLHACK_RANGE).len(), 1);
        // An outline: a person 10 m ahead of a level camera is in the middle.
        let cam = Camera { pos: [0.0, 0.0, 1.0], right: [0.0, -1.0, 0.0], forward: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], tan_half_w: 0.5, tan_half_h: 0.3 };
        let (at, half) = outline(&cam, [10.0, 0.0, 1.0], 1.0, 0.8, 0.45).expect("on the picture");
        assert!((at[0] - 0.5).abs() < 0.01 && half[1] > 0.1 && half[0] > 0.0);
        assert_eq!(outline(&cam, [-10.0, 0.0, 1.0], 1.0, 0.8, 0.45), None, "behind");
    }

    #[test]
    fn a_place_is_written_within_its_tile() {
        // The player's place in the run of 05:58: tile (-73, -172).
        let b = place_bytes([-2352.71, -5522.37, 7.02]);
        let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap_or_default());
        let t = |o: usize| i16::from_le_bytes(b[o..o + 2].try_into().unwrap_or_default());
        assert_eq!((t(12), t(14)), (-73, -172), "as the game had it");
        assert!((f(0) + 16.71).abs() < 0.01, "-16.7 within the tile");
        assert!((f(0) + f32::from(t(12)) * 32.0 + 2352.71).abs() < 0.01);
        assert!((f(4) + f32::from(t(14)) * 32.0 + 5522.37).abs() < 0.01);
        assert!((f(8) - 7.02).abs() < 0.001);
    }

    #[test]
    fn a_skeleton_is_planned_and_posed_from_its_bone_records() {
        assert_eq!(joaat_lower(b"SKEL_ROOT"), joaat_lower(b"skel_root"));
        // A tiny skeleton: root, pelvis, a thigh, a calf, an extra bone not listed
        // between pelvis and spine root, and enough listed spine bones to qualify.
        let bones: [(&str, u16, [f32; 3]); 13] = [
            ("SKEL_ROOT", 0xFFFF, [0.0, 0.0, 0.0]),
            ("SKEL_Pelvis", 0, [0.0, 0.0, 0.0]),
            ("SKEL_L_Thigh", 1, [0.1, 0.0, 0.0]),
            ("SKEL_L_Calf", 2, [0.0, 0.0, -0.45]),
            ("BM_Helper", 0, [0.0, 0.0, 0.05]),
            ("SKEL_Spine_Root", 4, [0.0, 0.0, 0.05]),
            ("SKEL_Spine0", 5, [0.0, 0.0, 0.1]),
            ("SKEL_Spine1", 6, [0.0, 0.0, 0.1]),
            ("SKEL_Spine2", 7, [0.0, 0.0, 0.1]),
            ("SKEL_Spine3", 8, [0.0, 0.0, 0.1]),
            ("SKEL_Neck0", 9, [0.0, 0.0, 0.1]),
            ("SKEL_Head", 10, [0.0, 0.0, 0.1]),
            ("MH_Unused", 11, [0.0, 0.0, 0.1]),
        ];
        let mut records = vec![0u8; bones.len() * BONE_RECORD];
        let mut names = Vec::new();
        for (i, (name, parent, offset)) in bones.iter().enumerate() {
            let r = &mut records[i * BONE_RECORD..(i + 1) * BONE_RECORD];
            r[12..16].copy_from_slice(&1.0f32.to_le_bytes()); // w: no turn
            for (k, v) in offset.iter().enumerate() {
                r[0x10 + k * 4..0x14 + k * 4].copy_from_slice(&v.to_le_bytes());
            }
            r[BONE_PARENT_AT..BONE_PARENT_AT + 2].copy_from_slice(&parent.to_le_bytes());
            names.push(name.as_bytes().to_vec());
        }
        let plan = skeleton_plan(&records, &names).expect("enough listed bones");
        assert_eq!(plan.len(), 12, "the helper is kept as an ancestor; the unused leaf is not");
        let pos = pose(&plan, |_| None);
        let lines = bone_lines(&plan, &pos);
        // The calf hangs 0.45 m under the thigh; the spine root's line skips the helper to the root.
        assert!(lines.iter().any(|&(a, b)| (a[2] - b[2] - 0.45).abs() < 1e-5 && (b[0] - 0.1).abs() < 1e-5));
        assert!(lines.iter().any(|&(a, b)| a == [0.0, 0.0, 0.0] && (b[2] - 0.1).abs() < 1e-5), "spine root to the root");
        // A live rotation: the thigh turned half round about x swings the calf up.
        let thigh = joaat_lower(b"SKEL_L_Thigh");
        let turned = pose(&plan, |h| (h == thigh).then_some([1.0, 0.0, 0.0, 0.0]));
        let calf = plan.iter().position(|b| b.hash == joaat_lower(b"SKEL_L_Calf")).expect("calf");
        assert!((turned[calf][2] - 0.45).abs() < 1e-5, "{:?}", turned[calf]);
        // NaN or not unit: the default.
        assert_eq!(pose(&plan, |h| (h == thigh).then_some([f32::NAN; 4]))[calf], pos[calf]);
    }

    #[test]
    fn the_destination_is_read_from_the_maps_bytes() {
        let mut b = [0u8; 16];
        assert_eq!(destination_from(&b), None, "zeros: no destination");
        for (i, v) in [-1143.0f32, -5667.5, 0.3, -1143.0].iter().enumerate() {
            b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(destination_from(&b), Some([-1143.0, -5667.5, 0.3]));
        b[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(destination_from(&b), None);
        let rows = [0u8; 0x40];
        let m = placed_matrix(&rows, [-2307.9, -5610.5, 8.5]);
        let t = |o: usize| i16::from_le_bytes(m.0[o..o + 2].try_into().unwrap_or_default());
        assert_eq!((t(0x3C), t(0x3E)), (-72, -175));
    }

    #[test]
    fn a_moved_matrix_keeps_its_axes_and_crosses_tiles() {
        let mut rows = [0u8; 0x40];
        for (i, v) in [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().enumerate() {
            rows[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        // The place of the run of 06:15: (-16.71, -18.37, 7.02) in tile (-73, -172).
        rows[0x30..0x40].copy_from_slice(&place_bytes([-73.0 * 32.0 - 16.71, -172.0 * 32.0 - 18.37, 7.02]));
        let m = moved_matrix(&rows, [20.0, 0.0, 1.5]);
        assert_eq!(m.0[..0x30], rows[..0x30], "the axes are kept");
        let f = |o: usize| f32::from_le_bytes(m.0[o..o + 4].try_into().unwrap_or_default());
        let t = |o: usize| i16::from_le_bytes(m.0[o..o + 2].try_into().unwrap_or_default());
        assert_eq!((t(0x3C), t(0x3E)), (-72, -172), "20 m east crosses into the next tile");
        assert!((f(0x30) + f32::from(t(0x3C)) * 32.0 - (-73.0 * 32.0 - 16.71 + 20.0)).abs() < 0.01);
        assert!((f(0x38) - 8.52).abs() < 0.001);
        assert_eq!(std::mem::align_of::<Matrix>(), 16);
    }

    #[test]
    fn in_front_is_where_the_camera_looks() {
        // A camera looking along -x (a little down); the player faces +y.
        let cam = Some([-0.97, 0.0, -0.24]);
        let (dir, perp, dist) = spot_direction(cam, [0.0, 1.0, 0.0], 5.0, 0.0);
        assert_eq!((dir, dist), ([-1.0, 0.0, 0.0], 5.0));
        assert_eq!(perp, [0.0, 1.0, 0.0], "its right");
        let (dir, _, dist) = spot_direction(cam, [0.0, 1.0, 0.0], 0.0, 4.0);
        assert_eq!((dir, dist), ([0.0, 1.0, 0.0], 4.0), "on the camera's right");
        let (dir, _, _) = spot_direction(cam, [0.0, 1.0, 0.0], -6.0, 0.0);
        assert_eq!(dir, [1.0, 0.0, 0.0], "behind");
        // Without a camera: the way the player faces.
        assert_eq!(spot_direction(None, [0.0, 1.0, 0.0], 5.0, 0.0).0, [0.0, 1.0, 0.0]);
    }

    #[test]
    fn the_camera_is_read_as_the_game_keeps_it() {
        // The object as read in the run of 04:42 (first 0x70 bytes).
        let hex = "608cc4b6fd7f0000000000000000000000000000000000000000a04400003444\
                   55e66f3f2db5b2bec267eeb100000000cdb3063c7ed3b43cd1ed7f3f00000000\
                   7ba8b2be4bd56fbf3bf6c03c000000000a1d13c5f8a1acc55398ef400000803f\
                   cdcc4c3d00401c469fe5053f53a2963e";
        let clean: String = hex.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        let b: Vec<u8> = (0..clean.len()).step_by(2).map(|i| u8::from_str_radix(&clean[i..i + 2], 16).unwrap_or(0)).collect();
        let cam = camera_from(&b).expect("a camera");
        assert!((cam.pos[0] + 2353.81).abs() < 0.01 && (cam.pos[2] - 7.487).abs() < 0.01);
        assert!((cam.tan_half_w - 0.523).abs() < 0.001 && (cam.tan_half_h - 0.2942).abs() < 0.001);
        assert!((cam.forward[1] - 0.9368).abs() < 0.001, "forward is minus the backward row");
        // The player stood about 2.5 m in front of it: on the picture.
        let [x, y] = project(&cam, [-2352.71, -5522.37, 7.02]).expect("in front");
        assert!((0.0..1.0).contains(&x) && (0.0..1.0).contains(&y), "{x} {y}");
        assert_eq!(camera_from(&b[..0x60]), None, "too short");
    }

    #[test]
    fn the_player_is_put_by_the_driver_door() {
        // A car facing north (+y): its right is east, so the driver's door is west.
        let at = beside_driver_door([100.0, 200.0, 3.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        assert!((at[0] - (100.0 - GET_IN_SIDE)).abs() < 1e-4 && (at[1] - (200.0 + GET_IN_AHEAD)).abs() < 1e-4);
        assert!((at[2] - (3.0 + GET_IN_UP)).abs() < 1e-4);
        // Facing east: right is south, the door is north.
        let at = beside_driver_door([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
        assert!((at[1] - GET_IN_SIDE).abs() < 1e-4 && (at[0] - GET_IN_AHEAD).abs() < 1e-4);
    }

    #[test]
    fn the_delegate_has_the_titles_layout() {
        assert_eq!(size_of::<Delegate>(), 32, "copied as one 32-byte block");
    }
}
