use super::*;

/// The system, destroyed on drop.
struct System(*mut LobbySystem);

impl System {
    fn new() -> Self {
        let s = lobby_create_system();
        assert!(!s.is_null());
        System(s)
    }
    #[allow(
        clippy::mut_from_ref,
        reason = "the system is C-owned memory behind a raw pointer, like in C callers"
    )]
    fn get(&self) -> &mut LobbySystem {
        // SAFETY: live until drop.
        unsafe { &mut *self.0 }
    }
    fn lobby(&self) -> Option<&Lobby> {
        // SAFETY: null or live.
        unsafe { self.get().current_lobby.as_ref() }
    }
    fn me(&self) -> &LobbyPlayer {
        // SAFETY: live until shutdown.
        unsafe { &*self.get().local_player }
    }
    fn create(&self, name: &CStr, max: u32, password: Option<&CStr>) -> u32 {
        let f = self.get().create_lobby.unwrap();
        // SAFETY: C strings or null.
        unsafe {
            f(
                self.0,
                name.as_ptr(),
                ptr::null(),
                1,
                2,
                ptr::null(),
                max,
                password.map_or(ptr::null(), CStr::as_ptr),
            )
        }
    }
    fn poll(&self) -> Option<LobbyEvent> {
        // SAFETY: all-zero events are valid.
        let mut ev: LobbyEvent = unsafe { core::mem::zeroed() };
        // SAFETY: a writable event.
        unsafe { (self.get().poll_event.unwrap())(self.0, &mut ev) }.then_some(ev)
    }
}

impl Drop for System {
    fn drop(&mut self) {
        // SAFETY: from `lobby_create_system`.
        unsafe { lobby_destroy_system(self.0) };
    }
}

fn text(s: &[c_char]) -> String {
    let bytes: Vec<u8> = s
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn create_host_and_events() {
    let sys = System::new();
    assert!(sys.lobby().is_none());
    assert_eq!(sys.me().state, PLAYER_STATE_DISCONNECTED);
    assert_eq!(sys.poll().map(|e| e.kind), None);

    let id = sys.create(c"My Lobby", 40, Some(c"secret"));
    let l = sys.lobby().unwrap();
    assert_eq!(l.id, id);
    assert_eq!(text(&l.name), "My Lobby");
    assert_eq!(text(&l.map_name), "default_map");
    assert_eq!(l.max_players, 16);
    assert!(l.has_password);
    assert_eq!(text(&l.password), "secret");
    assert_eq!((l.host_id, l.current_players), (1, 1));
    assert!(l.players[0].is_host && sys.get().is_host && sys.get().is_connected);

    let ev = sys.poll().unwrap();
    assert_eq!(
        (ev.kind, ev.player_id, ev.lobby_id),
        (event::PLAYER_JOINED, 1, id)
    );
    assert_eq!(text(&ev.message), "Lobby created");
    assert!(sys.poll().is_none());
}

#[test]
fn join_kick_promote_and_leave() {
    let sys = System::new();
    let s = sys.get();
    // SAFETY: method calls on a live system.
    unsafe {
        assert!(!(s.join_lobby.unwrap())(sys.0, 0, ptr::null()));
        assert!((s.join_lobby.unwrap())(sys.0, 77, c"ignored".as_ptr()));
    }
    let l = sys.lobby().unwrap();
    assert_eq!((l.id, l.current_players, sys.me().id), (77, 2, 2));
    assert_eq!(text(&l.players[0].name), "Host");
    // Not the host: kicks and promotions are refused.
    // SAFETY: method calls on a live system.
    unsafe {
        assert!(!(s.kick_player.unwrap())(sys.0, 1));
        assert!(!(s.promote_to_host.unwrap())(sys.0, 2));
    }
    // Host of a new lobby; seat two fake players to kick.
    sys.create(c"x", 4, None);
    let l = unsafe { &mut *s.current_lobby };
    for (k, id) in [(1usize, 9u32), (2, 10)] {
        l.players[k].id = id;
    }
    l.current_players = 3;
    // SAFETY: method calls on a live system.
    unsafe {
        assert!(!(s.kick_player.unwrap())(sys.0, sys.me().id));
        assert!((s.kick_player.unwrap())(sys.0, 9));
        assert_eq!(l.current_players, 2);
        assert_eq!(l.players[1].id, 10);
        assert_eq!(l.players[2].id, 0);
        assert!((s.migrate_host.unwrap())(sys.0, 10));
        assert!(!s.is_host && !sys.me().is_host && l.players[1].is_host);
        assert!(!(s.start_game.unwrap())(sys.0));
        assert!((s.leave_lobby.unwrap())(sys.0));
        assert!(!(s.leave_lobby.unwrap())(sys.0));
    }
    assert!(sys.lobby().is_none());
    assert_eq!(sys.me().state, PLAYER_STATE_DISCONNECTED);
}

#[test]
fn queue_drops_oldest_and_keeps_stale_bytes() {
    let sys = System::new();
    let s = sys.get();
    let long = std::ffi::CString::new("m".repeat(300)).unwrap();
    // SAFETY: method calls on a live system.
    unsafe {
        assert!((s.send_chat_message.unwrap())(sys.0, long.as_ptr()));
        let ev = sys.poll().unwrap();
        assert_eq!(text(&ev.message).len(), 255);
        // A NULL-message event reuses slot 1 only after 31 more pushes; fill
        // the queue past full instead.
        for _ in 0..40 {
            assert!((s.set_ready_status.unwrap())(sys.0, true));
        }
    }
    // 31 events fit; the oldest were dropped.
    let mut n = 0;
    while sys.poll().is_some() {
        n += 1;
    }
    assert_eq!(n, 31);
    // Slot 0 held the 255-character message; a ready event wrote only its
    // first byte.
    let slot0 = &s.event_queue[0].message;
    assert_eq!(slot0[0], 0);
    assert_eq!(slot0[1], b'm' as c_char);
}

#[test]
fn settings_ready_and_names() {
    let sys = System::new();
    let s = sys.get();
    sys.create(c"settings", 3, None);
    // SAFETY: method calls on a live system.
    unsafe {
        assert!(!(s.set_lobby_settings.unwrap())(sys.0, ptr::null(), 0, 0));
        assert!(!(s.set_lobby_settings.unwrap())(sys.0, ptr::null(), 0, 17));
        assert!((s.set_lobby_settings.unwrap())(
            sys.0,
            c"arena".as_ptr(),
            3,
            8
        ));
        let name = std::ffi::CString::new("p".repeat(40)).unwrap();
        assert!((s.update_player_info.unwrap())(sys.0, name.as_ptr()));
        assert!((s.set_ready_status.unwrap())(sys.0, true));
        assert!((s.start_game.unwrap())(sys.0));
        assert_eq!((s.get_player_count.unwrap())(sys.0), 1);
        assert_eq!((s.get_lobby_count.unwrap())(sys.0), 0);
        assert_eq!((s.get_average_ping.unwrap())(sys.0), 0.0);
    }
    let l = sys.lobby().unwrap();
    assert_eq!(
        (text(&l.map_name).as_str(), l.game_mode, l.max_players),
        ("arena", 3, 8)
    );
    assert_eq!(l.state, LOBBY_STATE_STARTING);
    assert_eq!(text(&l.players[0].name), "p".repeat(31));
    assert_eq!(l.players[0].state, PLAYER_STATE_READY);
}

#[test]
fn mock_search() {
    let sys = System::new();
    // SAFETY: all-zero lobbies are valid.
    let mut out: [Lobby; 3] = unsafe { core::mem::zeroed() };
    let f = sys.get().find_lobbies.unwrap();
    // SAFETY: an array of three lobbies.
    unsafe {
        assert_eq!(f(sys.0, ptr::null(), out.as_mut_ptr(), 0), 0);
        assert_eq!(f(sys.0, ptr::null(), out.as_mut_ptr(), 1), 1);
        assert_eq!(f(sys.0, ptr::null(), out.as_mut_ptr(), 3), 2);
    }
    assert_eq!(
        (out[0].id, text(&out[0].name).as_str()),
        (101, "Survival 24/7")
    );
    assert_eq!(text(&out[0].description), "No griefing");
    assert_eq!(
        (out[1].id, out[1].game_mode, out[1].average_ping),
        (102, 1, 120.0)
    );
}

#[test]
fn string_helpers() {
    let s = |p: *const c_char| {
        // SAFETY: static strings.
        unsafe { CStr::from_ptr(p) }.to_str().unwrap()
    };
    assert_eq!(s(lobby_type_to_string(2)), "Friends Only");
    assert_eq!(s(lobby_type_to_string(-1)), "Unknown");
    assert_eq!(s(game_mode_to_string(3)), "Spectator");
    assert_eq!(s(lobby_state_to_string(2)), "In Progress");
    assert_eq!(s(player_state_to_string(3)), "In Game");
    assert_eq!(s(player_state_to_string(9)), "Unknown");
    let long = std::ffi::CString::new("n".repeat(64)).unwrap();
    // SAFETY: C strings or null.
    unsafe {
        assert!(lobby_validate_name(c"ok".as_ptr()));
        assert!(!lobby_validate_name(c"".as_ptr()));
        assert!(!lobby_validate_name(long.as_ptr()));
        assert!(!lobby_validate_name(ptr::null()));
        assert!(lobby_validate_password(ptr::null()));
        assert!(!lobby_validate_password(long.as_ptr()));
        assert!(lobby_is_compatible_version(
            c"1.2".as_ptr(),
            c"1.2".as_ptr()
        ));
        assert!(!lobby_is_compatible_version(
            c"1.2".as_ptr(),
            c"1.3".as_ptr()
        ));
        assert!(!lobby_is_compatible_version(ptr::null(), c"1".as_ptr()));
    }
}
