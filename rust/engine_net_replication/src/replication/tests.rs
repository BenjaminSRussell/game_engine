use super::*;
use crate::test_stubs::{logs, serial};
use std::sync::Mutex;

/// Packets sent in the current test, by client.
static SENT: Mutex<Vec<(u32, Vec<u8>)>> = Mutex::new(Vec::new());
/// Buffers handed out; the first `REFUSE` requests get none.
static BUFFERS: Mutex<(u32, Vec<Box<[u8; 8192]>>)> = Mutex::new((0, Vec::new()));

unsafe extern "C" fn get_buffer(size: u32) -> *mut c_void {
    assert_eq!(size, 8192);
    let mut b = BUFFERS.lock().unwrap();
    if b.0 > 0 {
        b.0 -= 1;
        return ptr::null_mut();
    }
    b.1.push(Box::new([0xEE; 8192]));
    b.1.last_mut().unwrap().as_mut_ptr().cast()
}

unsafe extern "C" fn send(client: u32, data: *mut c_void, size: u32) {
    // SAFETY: `size` bytes of a buffer from `get_buffer`.
    let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), size as usize) }.to_vec();
    SENT.lock().unwrap().push((client, bytes));
}

fn tick(net: *mut NetReplicationSystem, refuse: u32) -> Vec<(u32, Vec<u8>)> {
    SENT.lock().unwrap().clear();
    *BUFFERS.lock().unwrap() = (refuse, Vec::new());
    // SAFETY: a live system and callbacks.
    unsafe { net_replicate_objects(net, 0.1, Some(get_buffer), Some(send)) };
    core::mem::take(&mut *SENT.lock().unwrap())
}

/// The replicated test object.
#[repr(C)]
struct Thing {
    flag: bool,
    hp: i32,
    speed: f32,
    _pad: f32,
    pos: [f32; 4],
    name: [u8; 8],
}

/// A system with only `clients` relevant for its objects.
struct Net(*mut NetReplicationSystem);
impl Drop for Net {
    fn drop(&mut self) {
        // SAFETY: from `net_replication_create`.
        unsafe { net_replication_destroy(self.0) };
    }
}

fn setup(thing: *mut Thing, clients: &[u32]) -> Net {
    let net = Net(net_replication_create(NET_AUTHORITY_SERVER, 0));
    // SAFETY: a live system; offsets inside `Thing`.
    unsafe {
        let id = net_register_object(net.0, thing.cast(), 3);
        assert_eq!(id, 0);
        for c in 0..64 {
            net_update_relevancy(net.0, id, c, clients.contains(&c));
        }
        net_add_property(net.0, id, c"flag".as_ptr(), prop::BOOL, 0, 1);
        net_add_property(net.0, id, c"hp".as_ptr(), prop::INT, 4, 1);
        net_add_property(net.0, id, c"speed".as_ptr(), prop::FLOAT, 8, 1);
        net_add_property(net.0, id, c"pos".as_ptr(), prop::VEC3, 16, 1);
        net_add_string_property(net.0, id, c"name".as_ptr(), 32, 8, 1);
    }
    net
}

fn thing() -> Thing {
    Thing {
        flag: true,
        hp: 100,
        speed: 2.5,
        _pad: 0.0,
        pos: [1.0, 2.0, 3.0, 0.0],
        name: *b"bob\0\0\0\0\0",
    }
}

#[test]
fn first_tick_sends_everything_then_only_changes() {
    let _g = serial();
    let mut value = thing();
    let t: *mut Thing = &mut value;
    let net = setup(t, &[1, 5]);
    let sent = tick(net.0, 0);
    assert_eq!(sent.iter().map(|s| s.0).collect::<Vec<_>>(), [1, 5]);
    let p = &sent[0].1;
    // id, then (index, value) for each property; the string is u16 + "bob".
    assert_eq!(&p[..4], &0u32.to_ne_bytes());
    assert_eq!((p[4], p[5]), (0, 1));
    assert_eq!(p[6], 1);
    assert_eq!(&p[7..11], &100i32.to_ne_bytes());
    assert_eq!(
        p.len(),
        4 + (1 + 1) + (1 + 4) + (1 + 4) + (1 + 16) + (1 + 2 + 3)
    );
    assert_eq!(&p[p.len() - 5..], &[3, 0, b'b', b'o', b'b']);
    assert_eq!(sent[0].1, sent[1].1);

    // Nothing changed: nothing sent.
    assert!(tick(net.0, 0).is_empty());
    // SAFETY: the object the system reads.
    unsafe { (*t).hp = 7 };
    let sent = tick(net.0, 0);
    assert_eq!(sent[0].1, [0, 0, 0, 0, 1, 7, 0, 0, 0]);
}

#[test]
fn missed_client_keeps_changes_pending() {
    let _g = serial();
    let mut value = thing();
    let t: *mut Thing = &mut value;
    let net = setup(t, &[1]);
    tick(net.0, 0);
    // SAFETY: the object the system reads.
    unsafe { (*t).speed = 9.0 };
    // Client 1 gets no buffer: the baseline stays, so it is resent.
    assert!(tick(net.0, 1).is_empty());
    let sent = tick(net.0, 0);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1[4], 2);
    assert!(tick(net.0, 0).is_empty());
    // Becoming relevant again marks everything dirty.
    // SAFETY: a live system.
    unsafe {
        net_update_relevancy(net.0, 0, 2, false);
        net_update_relevancy(net.0, 0, 2, true);
    }
    assert_eq!(tick(net.0, 0).len(), 2);
}

#[test]
fn byte_budget_and_second_reset() {
    let _g = serial();
    let mut value = thing();
    let t: *mut Thing = &mut value;
    let net = setup(t, &[1, 2]);
    // SAFETY: a live system.
    unsafe { (*net.0).bytes_per_second_limit = 50 };
    // 39 bytes per packet: only client 1 fits; client 2 is missed.
    let sent = tick(net.0, 0);
    assert_eq!(sent.len(), 1);
    // SAFETY: a live system.
    unsafe {
        assert_eq!((*net.0).bytes_sent_this_second, 39);
        let obj = &(*net.0).objects[0];
        assert_eq!(obj.missed_mask, obj.send_mask);
    }
    // Still pending for both, and the budget is spent: nothing goes out.
    assert!(tick(net.0, 0).is_empty());
    // Crossing a second resets the budget before sending.
    // SAFETY: a live system.
    unsafe { (*net.0).second_accumulator = 0.95 };
    assert_eq!(tick(net.0, 0).len(), 1);
    // SAFETY: a live system.
    unsafe {
        assert_eq!((*net.0).second_accumulator, 0.0);
        assert_eq!((*net.0).bytes_sent_this_second, 39);
    }
}

#[test]
fn registration_limits_and_logs() {
    let _g = serial();
    let net = Net(net_replication_create(NET_AUTHORITY_SERVER, 9));
    let errors = logs(4);
    // SAFETY: a live system (or null).
    unsafe {
        assert_eq!(net_register_object(ptr::null_mut(), ptr::null_mut(), 0), 0);
        assert_eq!(logs(4), errors + 1);
        let id = net_register_object(net.0, ptr::null_mut(), 0);
        net_add_property(net.0, id, c"s".as_ptr(), prop::STRING, 0, 0);
        net_add_string_property(net.0, id, ptr::null(), 0, 0, 0);
        net_add_string_property(net.0, id, c"s".as_ptr(), 0, 257, 0);
        assert_eq!(logs(4), errors + 4);
        net_add_property(net.0, id, ptr::null(), prop::INT, 0, 0);
        net_add_property(net.0, id + 1, c"x".as_ptr(), prop::INT, 0, 0);
        assert_eq!((*net.0).objects[0].property_count, 0);
        // Unknown types have no storage and no baseline.
        net_add_property(net.0, id, c"odd".as_ptr(), 42, 0, 0);
        assert!((*net.0).objects[0].properties[0].last_value.is_null());
        for _ in 0..64 {
            net_add_property(net.0, id, c"p".as_ptr(), prop::INT, 0, 0);
        }
        assert_eq!((*net.0).objects[0].property_count, 64);
        for _ in 0..17 {
            net_register_rpc(net.0, id, c"rpc".as_ptr(), None);
        }
        assert_eq!((*net.0).objects[0].rpc_count, 16);
        net_set_priority(net.0, id, 3, 0.5);
        net_set_priority(net.0, id, 64, 0.5);
        assert_eq!((*net.0).objects[0].priority[3], 0.5);
        assert_eq!(logs(4), errors + 6);
        // A long name is cut to 63 characters.
        let long = std::ffi::CString::new("n".repeat(80)).unwrap();
        let id2 = net_register_object(net.0, ptr::null_mut(), 0);
        net_add_property(net.0, id2, long.as_ptr(), prop::BOOL, 0, 0);
        let name = &(*net.0).objects[1].properties[0].name;
        assert!(name[..63].iter().all(|&c| c == b'n' as c_char) && name[63] == 0);
    }
}

#[test]
fn clients_and_non_servers() {
    let _g = serial();
    let mut value = thing();
    let t: *mut Thing = &mut value;
    let net = setup(t, &[0, 1]);
    // Client 0 is the local client: never sent to.
    assert_eq!(tick(net.0, 0).iter().map(|s| s.0).collect::<Vec<_>>(), [1]);
    // SAFETY: the object the system reads.
    unsafe { (*t).hp = 1 };
    // SAFETY: a live system.
    unsafe { (*net.0).authority = 1 };
    assert!(tick(net.0, 0).is_empty());
    // SAFETY: null callbacks are refused.
    unsafe {
        (*net.0).authority = NET_AUTHORITY_SERVER;
        net_replicate_objects(net.0, 0.1, None, Some(send));
    }
    assert_eq!(tick(net.0, 0).len(), 1);
}

#[test]
fn full_packets_are_cut_and_retried() {
    let _g = serial();
    // 40 objects with a 256-byte string each: 40 * (4 + 1 + 2 + 255) bytes
    // is more than one 8192-byte packet.
    let mut names = vec![[b'z'; 256]; 40];
    for n in &mut names {
        n[255] = 0;
    }
    let net = Net(net_replication_create(NET_AUTHORITY_SERVER, 0));
    // SAFETY: a live system and live objects.
    unsafe {
        (*net.0).bytes_per_second_limit = u32::MAX;
        for n in &mut names {
            let id = net_register_object(net.0, n.as_mut_ptr().cast(), 0);
            for c in 2..64 {
                net_update_relevancy(net.0, id, c, false);
            }
            net_add_string_property(net.0, id, c"s".as_ptr(), 0, 256, 0);
        }
    }
    let sent = tick(net.0, 0);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.len(), 31 * 262);
    // Nothing advanced: the client missed the rest, so all is resent.
    assert_eq!(tick(net.0, 0)[0].1.len(), 31 * 262);
}
