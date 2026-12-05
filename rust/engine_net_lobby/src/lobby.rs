//! Port of `src/engine/network/matchmaking/lobby_system.c`.
//!
//! The structs keep the C layout (`network/lobby_system.h`): C code calls
//! through the `LobbySystem` method table and reads the lobby, the local
//! player and the event queue directly, so all three are allocated with
//! the C allocator and the methods work on the C memory in place.
//!
//! Behaviour kept from the C code:
//! - Lobby ids and event timestamps come from `time(NULL)`.
//! - A full event queue drops its oldest event.
//! - Events pushed without a message only clear the first byte of the
//!   slot's message, so the rest of an older message stays in the slot.
//! - `init` called again drops the current lobby without freeing it.
//! - `join` makes a placeholder lobby (host id 1, named "Host") and moves
//!   the local player to id 2 when it is 0 or 1; the password is ignored.
//! - `find_lobbies` returns the same two mock lobbies whatever the filters;
//!   `refresh_lobby_list` and `set_event_handler` do nothing;
//!   `get_lobby_count` is 0.
//! - `lobby_destroy_system` calls `shutdown` through the table, so a method
//!   a caller replaced is the one that runs.

use crate::c;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::size_of;
use core::ptr;

/// `MAX_LOBBY_NAME_LENGTH`.
pub const MAX_LOBBY_NAME_LENGTH: usize = 64;
/// `MAX_PLAYER_NAME_LENGTH`.
pub const MAX_PLAYER_NAME_LENGTH: usize = 32;
/// `MAX_LOBBY_PLAYERS`.
pub const MAX_LOBBY_PLAYERS: usize = 16;
/// `MAX_CHAT_MESSAGE_LENGTH`.
pub const MAX_CHAT_MESSAGE_LENGTH: usize = 256;
/// `MAX_LOBBY_DESCRIPTION_LENGTH`.
pub const MAX_LOBBY_DESCRIPTION_LENGTH: usize = 128;
/// Slots in `LobbySystem::event_queue`.
const QUEUE: u32 = 32;

/// `LOBBY_STATE_WAITING`.
const LOBBY_STATE_WAITING: c_int = 0;
/// `LOBBY_STATE_STARTING`.
const LOBBY_STATE_STARTING: c_int = 1;
/// `PLAYER_STATE_DISCONNECTED`.
const PLAYER_STATE_DISCONNECTED: c_int = 0;
/// `PLAYER_STATE_CONNECTED`.
const PLAYER_STATE_CONNECTED: c_int = 1;
/// `PLAYER_STATE_READY`.
const PLAYER_STATE_READY: c_int = 2;
/// `GAME_MODE_CREATIVE`.
const GAME_MODE_CREATIVE: c_int = 1;

/// `LobbyEventType` values.
mod event {
    use core::ffi::c_int;
    pub(super) const PLAYER_JOINED: c_int = 0;
    pub(super) const PLAYER_LEFT: c_int = 1;
    pub(super) const PLAYER_READY: c_int = 2;
    pub(super) const PLAYER_NOT_READY: c_int = 3;
    pub(super) const HOST_CHANGED: c_int = 4;
    pub(super) const SETTINGS_CHANGED: c_int = 5;
    pub(super) const GAME_STARTED: c_int = 6;
    pub(super) const CHAT_MESSAGE: c_int = 7;
}

/// `NetAddress` (`network/network_types.h`): a 16-byte address union, the
/// port and the address type.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetAddress {
    /// `host` / `ip4` / `ip6[16]`.
    pub ip: [u32; 4],
    /// `port`.
    pub port: u16,
    /// `type` (`NetAddressType`).
    pub kind: u8,
}

/// `LobbyPlayer`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LobbyPlayer {
    /// `id`.
    pub id: u32,
    /// `name`.
    pub name: [c_char; MAX_PLAYER_NAME_LENGTH],
    /// `address`.
    pub address: NetAddress,
    /// `state` (`PlayerState`).
    pub state: c_int,
    /// `is_host`.
    pub is_host: bool,
    /// `ping_ms`.
    pub ping_ms: u32,
    /// `ready_time`.
    pub ready_time: f32,
}

/// `Lobby`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Lobby {
    /// `id`.
    pub id: u32,
    /// `name`.
    pub name: [c_char; MAX_LOBBY_NAME_LENGTH],
    /// `description`.
    pub description: [c_char; MAX_LOBBY_DESCRIPTION_LENGTH],
    /// `type` (`LobbyType`).
    pub kind: c_int,
    /// `game_mode` (`GameMode`).
    pub game_mode: c_int,
    /// `state` (`LobbyState`).
    pub state: c_int,
    /// `map_name`.
    pub map_name: [c_char; 64],
    /// `max_players`.
    pub max_players: u32,
    /// `current_players`.
    pub current_players: u32,
    /// `players`.
    pub players: [LobbyPlayer; MAX_LOBBY_PLAYERS],
    /// `host_id`.
    pub host_id: u32,
    /// `created_time`.
    pub created_time: u64,
    /// `last_activity`.
    pub last_activity: u64,
    /// `has_password`.
    pub has_password: bool,
    /// `password`.
    pub password: [c_char; 32],
    /// `region_code`.
    pub region_code: u32,
    /// `average_ping`.
    pub average_ping: f32,
    /// `version_compatible`.
    pub version_compatible: bool,
}

/// `LobbySearchFilters` (read by nobody: the search is a mock).
#[repr(C)]
pub struct LobbySearchFilters {
    /// `type_filter`.
    pub type_filter: c_int,
    /// `game_mode_filter`.
    pub game_mode_filter: c_int,
    /// `region_filter`.
    pub region_filter: u32,
    /// `hide_full`.
    pub hide_full: bool,
    /// `hide_in_progress`.
    pub hide_in_progress: bool,
    /// `friends_only`.
    pub friends_only: bool,
    /// `max_ping`.
    pub max_ping: f32,
    /// `map_filter`.
    pub map_filter: [c_char; 64],
}

/// `LobbyEvent`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LobbyEvent {
    /// `type` (`LobbyEventType`).
    pub kind: c_int,
    /// `player_id`.
    pub player_id: u32,
    /// `lobby_id`.
    pub lobby_id: u32,
    /// `message`.
    pub message: [c_char; MAX_CHAT_MESSAGE_LENGTH],
    /// `timestamp`.
    pub timestamp: u64,
}

/// `void (*handler)(const LobbyEvent*, void*)`.
pub type EventHandler = Option<unsafe extern "C" fn(*const LobbyEvent, *mut c_void)>;

type Sys = *mut LobbySystem;

/// `LobbySystem`: the method table, then the state.
#[repr(C)]
pub struct LobbySystem {
    /// `init`.
    pub init: Option<unsafe extern "C" fn(Sys) -> bool>,
    /// `shutdown`.
    pub shutdown: Option<unsafe extern "C" fn(Sys)>,
    /// `update`.
    pub update: Option<unsafe extern "C" fn(Sys, f32)>,
    /// `create_lobby`.
    pub create_lobby: Option<
        unsafe extern "C" fn(
            Sys,
            *const c_char,
            *const c_char,
            c_int,
            c_int,
            *const c_char,
            u32,
            *const c_char,
        ) -> u32,
    >,
    /// `join_lobby`.
    pub join_lobby: Option<unsafe extern "C" fn(Sys, u32, *const c_char) -> bool>,
    /// `leave_lobby`.
    pub leave_lobby: Option<unsafe extern "C" fn(Sys) -> bool>,
    /// `kick_player`.
    pub kick_player: Option<unsafe extern "C" fn(Sys, u32) -> bool>,
    /// `promote_to_host`.
    pub promote_to_host: Option<unsafe extern "C" fn(Sys, u32) -> bool>,
    /// `find_lobbies`.
    pub find_lobbies:
        Option<unsafe extern "C" fn(Sys, *const LobbySearchFilters, *mut Lobby, u32) -> u32>,
    /// `refresh_lobby_list`.
    pub refresh_lobby_list: Option<unsafe extern "C" fn(Sys) -> bool>,
    /// `get_current_lobby`.
    pub get_current_lobby: Option<unsafe extern "C" fn(Sys) -> *mut Lobby>,
    /// `set_ready_status`.
    pub set_ready_status: Option<unsafe extern "C" fn(Sys, bool) -> bool>,
    /// `send_chat_message`.
    pub send_chat_message: Option<unsafe extern "C" fn(Sys, *const c_char) -> bool>,
    /// `update_player_info`.
    pub update_player_info: Option<unsafe extern "C" fn(Sys, *const c_char) -> bool>,
    /// `start_game`.
    pub start_game: Option<unsafe extern "C" fn(Sys) -> bool>,
    /// `set_lobby_settings`.
    pub set_lobby_settings: Option<unsafe extern "C" fn(Sys, *const c_char, c_int, u32) -> bool>,
    /// `migrate_host`.
    pub migrate_host: Option<unsafe extern "C" fn(Sys, u32) -> bool>,
    /// `poll_event`.
    pub poll_event: Option<unsafe extern "C" fn(Sys, *mut LobbyEvent) -> bool>,
    /// `set_event_handler`.
    pub set_event_handler: Option<unsafe extern "C" fn(Sys, c_int, EventHandler, *mut c_void)>,
    /// `get_player_count`.
    pub get_player_count: Option<unsafe extern "C" fn(Sys) -> u32>,
    /// `get_lobby_count`.
    pub get_lobby_count: Option<unsafe extern "C" fn(Sys) -> u32>,
    /// `get_average_ping`.
    pub get_average_ping: Option<unsafe extern "C" fn(Sys) -> f32>,
    /// `current_lobby`.
    pub current_lobby: *mut Lobby,
    /// `local_player`.
    pub local_player: *mut LobbyPlayer,
    /// `event_queue`.
    pub event_queue: [LobbyEvent; QUEUE as usize],
    /// `event_queue_head`.
    pub event_queue_head: u32,
    /// `event_queue_tail`.
    pub event_queue_tail: u32,
    /// `is_host`.
    pub is_host: bool,
    /// `is_connected`.
    pub is_connected: bool,
    /// `last_update`.
    pub last_update: u64,
}

const _: () = assert!(size_of::<NetAddress>() == 20);
const _: () = assert!(size_of::<LobbyPlayer>() == 72);
const _: () = assert!(size_of::<Lobby>() == 1504);
const _: () = assert!(size_of::<LobbyEvent>() == 280);
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<LobbySystem>() == 9176);

/// `strncpy(dst, src, n)`: copies up to `n` characters, stopping at the
/// terminator, and pads the rest of the `n` with zeros.
///
/// # Safety
/// `src` is a C string.
unsafe fn strncpy(dst: &mut [c_char], src: *const c_char, n: usize) {
    let mut ended = false;
    for (i, slot) in dst.iter_mut().take(n).enumerate() {
        if !ended {
            // SAFETY: reads stop at the terminator.
            let ch = unsafe { *src.add(i) };
            ended = ch == 0;
            *slot = ch;
        } else {
            *slot = 0;
        }
    }
}

/// `strcpy` of a literal into a zeroed field.
fn put(dst: &mut [c_char], text: &CStr) {
    for (slot, &b) in dst.iter_mut().zip(text.to_bytes_with_nul()) {
        *slot = b as c_char;
    }
}

/// `strlen`.
///
/// # Safety
/// `s` is a C string.
unsafe fn strlen(s: *const c_char) -> usize {
    // SAFETY: the caller's contract.
    unsafe { CStr::from_ptr(s) }.to_bytes().len()
}

/// A zeroed value from the C allocator, or null.
///
/// # Safety
/// `T` is valid when all zero.
unsafe fn alloc_zeroed<T>() -> *mut T {
    // SAFETY: plain allocation.
    let p = unsafe { c::malloc(size_of::<T>()) }.cast::<T>();
    if !p.is_null() {
        // SAFETY: `p` holds a `T`.
        unsafe { ptr::write_bytes(p, 0, 1) };
    }
    p
}

/// `push_event`.
///
/// # Safety
/// `s` is a live system; `msg` is null or a C string.
unsafe fn push_event(s: &mut LobbySystem, kind: c_int, msg: *const c_char, player_id: u32) {
    let next = s.event_queue_tail.wrapping_add(1) % QUEUE;
    if next == s.event_queue_head {
        s.event_queue_head = s.event_queue_head.wrapping_add(1) % QUEUE;
    }
    let lobby_id = if s.current_lobby.is_null() {
        0
    } else {
        // SAFETY: a live lobby.
        unsafe { (*s.current_lobby).id }
    };
    let ev = &mut s.event_queue[(s.event_queue_tail % QUEUE) as usize];
    ev.kind = kind;
    ev.player_id = player_id;
    ev.lobby_id = lobby_id;
    ev.timestamp = c::time_now() as u64;
    if msg.is_null() {
        ev.message[0] = 0;
    } else {
        // SAFETY: `msg` is a C string.
        unsafe { strncpy(&mut ev.message, msg, MAX_CHAT_MESSAGE_LENGTH - 1) };
        ev.message[MAX_CHAT_MESSAGE_LENGTH - 1] = 0;
    }
    s.event_queue_tail = next;
}

/// The players in a lobby the loops look at: `i < current_players && i <
/// MAX_LOBBY_PLAYERS`.
fn seated(lobby: &Lobby) -> usize {
    (lobby.current_players as usize).min(MAX_LOBBY_PLAYERS)
}

/// `mirror_local_player`.
///
/// # Safety
/// `s` is a live system.
unsafe fn mirror_local_player(s: &mut LobbySystem) {
    if s.current_lobby.is_null() || s.local_player.is_null() {
        return;
    }
    // SAFETY: both are live and distinct allocations.
    let (lobby, me) = unsafe { (&mut *s.current_lobby, *s.local_player) };
    let n = seated(lobby);
    if let Some(p) = lobby.players[..n].iter_mut().find(|p| p.id == me.id) {
        *p = me;
    }
}

/// The local player's id, or 0.
///
/// # Safety
/// `s` is a live system.
unsafe fn local_id(s: &LobbySystem) -> u32 {
    if s.local_player.is_null() {
        0
    } else {
        // SAFETY: a live player.
        unsafe { (*s.local_player).id }
    }
}

unsafe extern "C" fn lobby_init(sys: Sys) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    // SAFETY: all-zero events are valid.
    s.event_queue = unsafe { core::mem::zeroed() };
    s.event_queue_head = 0;
    s.event_queue_tail = 0;
    s.current_lobby = ptr::null_mut();
    // SAFETY: an all-zero player is valid (state DISCONNECTED is 0).
    s.local_player = unsafe { alloc_zeroed::<LobbyPlayer>() };
    if !s.local_player.is_null() {
        // SAFETY: just allocated.
        unsafe { (*s.local_player).state = PLAYER_STATE_DISCONNECTED };
    }
    s.is_host = false;
    s.is_connected = false;
    s.last_update = 0;
    true
}

unsafe extern "C" fn lobby_shutdown(sys: Sys) {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return;
    };
    if !s.current_lobby.is_null() {
        // SAFETY: from `malloc`.
        unsafe { c::free(s.current_lobby.cast()) };
        s.current_lobby = ptr::null_mut();
    }
    if !s.local_player.is_null() {
        // SAFETY: from `malloc`.
        unsafe { c::free(s.local_player.cast()) };
        s.local_player = ptr::null_mut();
    }
}

unsafe extern "C" fn lobby_update(_sys: Sys, _delta_time: f32) {}

#[allow(clippy::too_many_arguments, reason = "the C method signature")]
unsafe extern "C" fn lobby_create(
    sys: Sys,
    name: *const c_char,
    description: *const c_char,
    kind: c_int,
    game_mode: c_int,
    map_name: *const c_char,
    max_players: u32,
    password: *const c_char,
) -> u32 {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return 0;
    };
    if name.is_null() {
        return 0;
    }
    // SAFETY: an all-zero lobby is valid.
    let created = unsafe { alloc_zeroed::<Lobby>() };
    if created.is_null() {
        return 0;
    }
    if !s.current_lobby.is_null() {
        // SAFETY: from `malloc`.
        unsafe { c::free(s.current_lobby.cast()) };
    }
    s.current_lobby = created;
    // SAFETY: just allocated and zeroed.
    let l = unsafe { &mut *created };

    l.id = c::time_now() as u32;
    let description = if description.is_null() {
        c"".as_ptr()
    } else {
        description
    };
    let map_name = if map_name.is_null() {
        c"default_map".as_ptr()
    } else {
        map_name
    };
    // SAFETY: C strings.
    unsafe {
        strncpy(&mut l.name, name, MAX_LOBBY_NAME_LENGTH - 1);
        strncpy(
            &mut l.description,
            description,
            MAX_LOBBY_DESCRIPTION_LENGTH - 1,
        );
    }
    l.kind = kind;
    l.game_mode = game_mode;
    l.state = LOBBY_STATE_WAITING;
    // SAFETY: a C string.
    unsafe { strncpy(&mut l.map_name, map_name, 63) };
    l.max_players = max_players.min(MAX_LOBBY_PLAYERS as u32);
    // SAFETY: null or a C string.
    if !password.is_null() && unsafe { strlen(password) } > 0 {
        // SAFETY: a C string.
        unsafe { strncpy(&mut l.password, password, 31) };
        l.has_password = true;
    }
    // SAFETY: null or a live player.
    let me = unsafe { s.local_player.as_mut() };
    l.host_id = match me {
        Some(me) => {
            if me.id == 0 {
                me.id = 1;
            }
            me.id
        }
        None => 1,
    };
    l.created_time = c::time_now() as u64;
    l.version_compatible = true;

    l.current_players = 0;
    // SAFETY: null or a live player.
    if let Some(me) = unsafe { s.local_player.as_mut() } {
        me.is_host = true;
        me.state = PLAYER_STATE_CONNECTED;
        l.players[0] = *me;
        l.current_players = 1;
    }
    if l.max_players < l.current_players {
        l.max_players = l.current_players;
    }
    s.is_host = true;
    s.is_connected = true;
    let (id, host) = (l.id, l.host_id);
    // SAFETY: a live system and a literal.
    unsafe { push_event(s, event::PLAYER_JOINED, c"Lobby created".as_ptr(), host) };
    id
}

unsafe extern "C" fn lobby_join(sys: Sys, lobby_id: u32, _password: *const c_char) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    if lobby_id == 0 {
        return false;
    }
    // SAFETY: an all-zero lobby is valid.
    let next = unsafe { alloc_zeroed::<Lobby>() };
    if next.is_null() {
        return false;
    }
    // SAFETY: just allocated and zeroed.
    let l = unsafe { &mut *next };
    l.id = lobby_id;
    l.state = LOBBY_STATE_WAITING;
    l.max_players = MAX_LOBBY_PLAYERS as u32;
    l.host_id = 1;
    l.players[0].id = 1;
    l.players[0].is_host = true;
    l.players[0].state = PLAYER_STATE_CONNECTED;
    // SAFETY: a literal.
    unsafe {
        strncpy(
            &mut l.players[0].name,
            c"Host".as_ptr(),
            MAX_PLAYER_NAME_LENGTH - 1,
        )
    };
    l.current_players = 1;
    // SAFETY: null or a live player.
    if let Some(me) = unsafe { s.local_player.as_mut() } {
        if me.id == 0 || me.id == l.host_id {
            me.id = 2;
        }
        me.is_host = false;
        me.state = PLAYER_STATE_CONNECTED;
        l.players[l.current_players as usize] = *me;
        l.current_players += 1;
    }
    if !s.current_lobby.is_null() {
        // SAFETY: from `malloc`.
        unsafe { c::free(s.current_lobby.cast()) };
    }
    s.current_lobby = next;
    s.is_host = false;
    s.is_connected = true;
    // SAFETY: a live system and a literal.
    unsafe {
        let me = local_id(s);
        push_event(s, event::PLAYER_JOINED, c"Joined lobby".as_ptr(), me);
    }
    true
}

unsafe extern "C" fn lobby_leave(sys: Sys) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    if s.current_lobby.is_null() {
        return false;
    }
    // SAFETY: a live system and a literal.
    unsafe {
        let me = local_id(s);
        push_event(s, event::PLAYER_LEFT, c"Left lobby".as_ptr(), me);
        c::free(s.current_lobby.cast());
    }
    s.current_lobby = ptr::null_mut();
    s.is_host = false;
    s.is_connected = false;
    // SAFETY: null or a live player.
    if let Some(me) = unsafe { s.local_player.as_mut() } {
        me.state = PLAYER_STATE_DISCONNECTED;
        me.is_host = false;
    }
    true
}

unsafe extern "C" fn lobby_kick_player(sys: Sys, player_id: u32) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    if !s.is_host || s.current_lobby.is_null() || s.local_player.is_null() {
        return false;
    }
    // SAFETY: a live system.
    if player_id == unsafe { local_id(s) } {
        return false;
    }
    // SAFETY: a live lobby.
    let lobby = unsafe { &mut *s.current_lobby };
    let n = seated(lobby);
    let Some(i) = lobby.players[..n].iter().position(|p| p.id == player_id) else {
        return false;
    };
    lobby.players.copy_within(i + 1..n, i);
    lobby.current_players -= 1;
    let last = lobby.current_players as usize;
    // SAFETY: an all-zero player is valid.
    lobby.players[last.min(MAX_LOBBY_PLAYERS - 1)] = unsafe { core::mem::zeroed() };
    // SAFETY: a live system and a literal.
    unsafe { push_event(s, event::PLAYER_LEFT, c"Player kicked".as_ptr(), player_id) };
    true
}

unsafe extern "C" fn lobby_promote_to_host(sys: Sys, player_id: u32) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    if !s.is_host || s.current_lobby.is_null() {
        return false;
    }
    // SAFETY: a live lobby.
    let lobby = unsafe { &mut *s.current_lobby };
    let n = seated(lobby);
    if !lobby.players[..n].iter().any(|p| p.id == player_id) {
        return false;
    }
    lobby.host_id = player_id;
    // SAFETY: null or a live player.
    let me = unsafe { s.local_player.as_mut() };
    s.is_host = me.as_ref().is_some_and(|me| me.id == player_id);
    if let Some(me) = me {
        me.is_host = s.is_host;
    }
    for p in &mut lobby.players[..n] {
        p.is_host = p.id == player_id;
    }
    // SAFETY: a live system and a literal.
    unsafe { push_event(s, event::HOST_CHANGED, c"Host changed".as_ptr(), player_id) };
    true
}

unsafe extern "C" fn lobby_find(
    _sys: Sys,
    _filters: *const LobbySearchFilters,
    results: *mut Lobby,
    max_results: u32,
) -> u32 {
    if results.is_null() || max_results == 0 {
        return 0;
    }
    // SAFETY: the caller's array holds `max_results` lobbies.
    let out = unsafe { core::slice::from_raw_parts_mut(results, max_results as usize) };
    // SAFETY: an all-zero lobby is valid.
    let zero: Lobby = unsafe { core::mem::zeroed() };
    let mut count = 0;

    let l = &mut out[0];
    *l = zero;
    l.id = 101;
    put(&mut l.name, c"Survival 24/7");
    put(&mut l.description, c"No griefing");
    l.current_players = 5;
    l.max_players = 16;
    l.average_ping = 45.0;
    count += 1;

    if let Some(l) = out.get_mut(1) {
        *l = zero;
        l.id = 102;
        put(&mut l.name, c"Creative Build");
        l.game_mode = GAME_MODE_CREATIVE;
        l.current_players = 2;
        l.max_players = 8;
        l.average_ping = 120.0;
        count += 1;
    }
    count
}

unsafe extern "C" fn lobby_refresh(_sys: Sys) -> bool {
    true
}

unsafe extern "C" fn lobby_get_current(sys: Sys) -> *mut Lobby {
    // SAFETY: null or a live system.
    unsafe { sys.as_ref() }.map_or(ptr::null_mut(), |s| s.current_lobby)
}

unsafe extern "C" fn lobby_set_ready(sys: Sys, ready: bool) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    // SAFETY: null or a live player.
    let Some(me) = (unsafe { s.local_player.as_mut() }) else {
        return false;
    };
    me.state = if ready {
        PLAYER_STATE_READY
    } else {
        PLAYER_STATE_CONNECTED
    };
    let id = me.id;
    let kind = if ready {
        event::PLAYER_READY
    } else {
        event::PLAYER_NOT_READY
    };
    // SAFETY: a live system.
    unsafe {
        mirror_local_player(s);
        push_event(s, kind, ptr::null(), id);
    }
    true
}

unsafe extern "C" fn lobby_send_chat(sys: Sys, message: *const c_char) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    if message.is_null() {
        return false;
    }
    // SAFETY: a live system and a C string.
    unsafe {
        let me = local_id(s);
        push_event(s, event::CHAT_MESSAGE, message, me);
    }
    true
}

unsafe extern "C" fn lobby_update_player_info(sys: Sys, name: *const c_char) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    // SAFETY: null or a live player.
    let Some(me) = (unsafe { s.local_player.as_mut() }) else {
        return false;
    };
    if name.is_null() {
        return false;
    }
    // SAFETY: a C string.
    unsafe { strncpy(&mut me.name, name, MAX_PLAYER_NAME_LENGTH - 1) };
    me.name[MAX_PLAYER_NAME_LENGTH - 1] = 0;
    // SAFETY: a live system.
    unsafe { mirror_local_player(s) };
    true
}

unsafe extern "C" fn lobby_start_game(sys: Sys) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    if !s.is_host || s.current_lobby.is_null() {
        return false;
    }
    // SAFETY: a live lobby.
    unsafe { (*s.current_lobby).state = LOBBY_STATE_STARTING };
    // SAFETY: a live system and a literal.
    unsafe { push_event(s, event::GAME_STARTED, c"Game starting".as_ptr(), 0) };
    true
}

unsafe extern "C" fn lobby_set_settings(
    sys: Sys,
    map_name: *const c_char,
    game_mode: c_int,
    max_players: u32,
) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    if !s.is_host || s.current_lobby.is_null() {
        return false;
    }
    // SAFETY: a live lobby.
    let lobby = unsafe { &mut *s.current_lobby };
    if max_players == 0 || max_players > MAX_LOBBY_PLAYERS as u32 {
        return false;
    }
    if max_players < lobby.current_players {
        return false;
    }
    if !map_name.is_null() {
        // SAFETY: a C string.
        unsafe { strncpy(&mut lobby.map_name, map_name, 63) };
    }
    lobby.game_mode = game_mode;
    lobby.max_players = max_players;
    // SAFETY: a live system and a literal.
    unsafe { push_event(s, event::SETTINGS_CHANGED, c"Settings updated".as_ptr(), 0) };
    true
}

unsafe extern "C" fn lobby_migrate_host(sys: Sys, new_host_id: u32) -> bool {
    // SAFETY: the caller's contract.
    unsafe { lobby_promote_to_host(sys, new_host_id) }
}

unsafe extern "C" fn lobby_poll_event(sys: Sys, out: *mut LobbyEvent) -> bool {
    // SAFETY: null or a live system.
    let Some(s) = (unsafe { sys.as_mut() }) else {
        return false;
    };
    if out.is_null() || s.event_queue_head == s.event_queue_tail {
        return false;
    }
    // SAFETY: a writable event.
    unsafe { *out = s.event_queue[(s.event_queue_head % QUEUE) as usize] };
    s.event_queue_head = s.event_queue_head.wrapping_add(1) % QUEUE;
    true
}

unsafe extern "C" fn lobby_set_event_handler(
    _sys: Sys,
    _kind: c_int,
    _handler: EventHandler,
    _user_data: *mut c_void,
) {
}

unsafe extern "C" fn lobby_get_player_count(sys: Sys) -> u32 {
    // SAFETY: null or a live system with null or a live lobby.
    unsafe { sys.as_ref().and_then(|s| s.current_lobby.as_ref()) }.map_or(0, |l| l.current_players)
}

unsafe extern "C" fn lobby_get_lobby_count(_sys: Sys) -> u32 {
    0
}

unsafe extern "C" fn lobby_get_avg_ping(sys: Sys) -> f32 {
    // SAFETY: null or a live system with null or a live lobby.
    unsafe { sys.as_ref().and_then(|s| s.current_lobby.as_ref()) }.map_or(0.0, |l| l.average_ping)
}

/// `LobbySystem* lobby_create_system(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn lobby_create_system() -> *mut LobbySystem {
    // SAFETY: plain allocation; every field is written below (or by `init`)
    // before use, as in C.
    let sys = unsafe { c::malloc(size_of::<LobbySystem>()) }.cast::<LobbySystem>();
    if sys.is_null() {
        return sys;
    }
    // SAFETY: `sys` points at an allocation of the right size; the method
    // fields are written one by one without reading the uninitialised rest.
    unsafe {
        ptr::addr_of_mut!((*sys).init).write(Some(lobby_init));
        ptr::addr_of_mut!((*sys).shutdown).write(Some(lobby_shutdown));
        ptr::addr_of_mut!((*sys).update).write(Some(lobby_update));
        ptr::addr_of_mut!((*sys).create_lobby).write(Some(lobby_create));
        ptr::addr_of_mut!((*sys).join_lobby).write(Some(lobby_join));
        ptr::addr_of_mut!((*sys).leave_lobby).write(Some(lobby_leave));
        ptr::addr_of_mut!((*sys).kick_player).write(Some(lobby_kick_player));
        ptr::addr_of_mut!((*sys).promote_to_host).write(Some(lobby_promote_to_host));
        ptr::addr_of_mut!((*sys).find_lobbies).write(Some(lobby_find));
        ptr::addr_of_mut!((*sys).refresh_lobby_list).write(Some(lobby_refresh));
        ptr::addr_of_mut!((*sys).get_current_lobby).write(Some(lobby_get_current));
        ptr::addr_of_mut!((*sys).set_ready_status).write(Some(lobby_set_ready));
        ptr::addr_of_mut!((*sys).send_chat_message).write(Some(lobby_send_chat));
        ptr::addr_of_mut!((*sys).update_player_info).write(Some(lobby_update_player_info));
        ptr::addr_of_mut!((*sys).start_game).write(Some(lobby_start_game));
        ptr::addr_of_mut!((*sys).set_lobby_settings).write(Some(lobby_set_settings));
        ptr::addr_of_mut!((*sys).migrate_host).write(Some(lobby_migrate_host));
        ptr::addr_of_mut!((*sys).poll_event).write(Some(lobby_poll_event));
        ptr::addr_of_mut!((*sys).set_event_handler).write(Some(lobby_set_event_handler));
        ptr::addr_of_mut!((*sys).get_player_count).write(Some(lobby_get_player_count));
        ptr::addr_of_mut!((*sys).get_lobby_count).write(Some(lobby_get_lobby_count));
        ptr::addr_of_mut!((*sys).get_average_ping).write(Some(lobby_get_avg_ping));
        // The bools must hold valid values before `init` takes `&mut`.
        ptr::write_bytes(
            sys.cast::<u8>()
                .add(core::mem::offset_of!(LobbySystem, current_lobby)),
            0,
            size_of::<LobbySystem>() - core::mem::offset_of!(LobbySystem, current_lobby),
        );
        if !lobby_init(sys) {
            c::free(sys.cast());
            return ptr::null_mut();
        }
    }
    sys
}

/// `void lobby_destroy_system(LobbySystem* system)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobby_destroy_system(sys: *mut LobbySystem) {
    if sys.is_null() {
        return;
    }
    // SAFETY: a live system; its `shutdown` method is set (C calls it
    // unchecked).
    unsafe {
        if let Some(shutdown) = (*sys).shutdown {
            shutdown(sys);
        }
        c::free(sys.cast());
    }
}

/// `const char* lobby_type_to_string(LobbyType type)`.
#[unsafe(no_mangle)]
pub extern "C" fn lobby_type_to_string(kind: c_int) -> *const c_char {
    match kind {
        0 => c"Public",
        1 => c"Private",
        2 => c"Friends Only",
        _ => c"Unknown",
    }
    .as_ptr()
}

/// `const char* game_mode_to_string(GameMode mode)`.
#[unsafe(no_mangle)]
pub extern "C" fn game_mode_to_string(mode: c_int) -> *const c_char {
    match mode {
        0 => c"Survival",
        1 => c"Creative",
        2 => c"Adventure",
        3 => c"Spectator",
        _ => c"Unknown",
    }
    .as_ptr()
}

/// `const char* lobby_state_to_string(LobbyState state)`.
#[unsafe(no_mangle)]
pub extern "C" fn lobby_state_to_string(state: c_int) -> *const c_char {
    match state {
        0 => c"Waiting",
        1 => c"Starting",
        2 => c"In Progress",
        3 => c"Finished",
        _ => c"Unknown",
    }
    .as_ptr()
}

/// `const char* player_state_to_string(PlayerState state)`.
#[unsafe(no_mangle)]
pub extern "C" fn player_state_to_string(state: c_int) -> *const c_char {
    match state {
        0 => c"Disconnected",
        1 => c"Connected",
        2 => c"Ready",
        3 => c"In Game",
        _ => c"Unknown",
    }
    .as_ptr()
}

/// `bool lobby_validate_name(const char* name)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobby_validate_name(name: *const c_char) -> bool {
    // SAFETY: null or a C string.
    !name.is_null() && (1..MAX_LOBBY_NAME_LENGTH).contains(&unsafe { strlen(name) })
}

/// `bool lobby_validate_password(const char* password)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobby_validate_password(password: *const c_char) -> bool {
    // SAFETY: null or a C string.
    password.is_null() || unsafe { strlen(password) } <= 32
}

/// `bool lobby_is_compatible_version(const char* client_version,
/// const char* lobby_version)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobby_is_compatible_version(
    client_version: *const c_char,
    lobby_version: *const c_char,
) -> bool {
    if client_version.is_null() || lobby_version.is_null() {
        return false;
    }
    // SAFETY: C strings.
    unsafe { CStr::from_ptr(client_version) == CStr::from_ptr(lobby_version) }
}

#[cfg(test)]
mod tests;
