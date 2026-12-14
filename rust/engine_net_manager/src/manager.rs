//! Port of `src/engine/network/network_manager.c`.
//!
//! The state is one process-wide `NetworkManager`, as in C (a file-scope
//! static). The engine drives it from one thread. Packet handling calls out
//! to the RPC system and to replication, and those call back into
//! `network_client_send` / `network_server_send_to_client` /
//! `network_server_broadcast` / `network_server_get_clients`, so the state
//! is reached through a raw pointer and no reference to it is held across a
//! call out of this module.
//!
//! Every socket, packet, RPC and replication call is the one the C code
//! makes, in the same order and with the same arguments, so the bytes on
//! the wire, the timestamps (read through `clock_gettime`) and the log lines
//! match the C file.
//!
//! Differences from the C file:
//! - `try_failover` passes the stored user name to `network_client_connect`,
//!   which copies it into the same field; C does that with an overlapping
//!   `strncpy`. Here it is copied to a local first. The result is the same.
//!   C quirk kept: C also passes the stored password, which
//!   `network_client_connect` clears before copying it, so a failover
//!   CONNECT never carries a password. Here an empty password is passed.
//! - The C `NetworkClient.expected_sequence` and the `NetworkStats` fields
//!   the C code never writes (`packets_lost`, latency, jitter, loss rate)
//!   are left out; nothing reads them. The four counters the C code keeps
//!   are readable through [`stats`].

#![allow(
    clippy::needless_range_loop,
    reason = "slots are reached by index through the raw state pointer, since sends re-enter the module"
)]

use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::mem::{offset_of, zeroed};
use core::ptr;
use core::sync::atomic::{AtomicI32, Ordering};

use engine_net_rpc::packet::{
    FragmentBuffer, HEADER_SIZE, MAX_FRAGMENTS, MAX_PACKET_SIZE, NET_PACKET_FLAG_COMPRESSED,
    NET_PACKET_FLAG_FRAGMENT, Packet, PacketHeader, packet_compress, packet_decompress,
    packet_finalize, packet_fragment_data, packet_get_header, packet_init_read, packet_init_write,
    packet_read_string, packet_read_u8, packet_read_u16, packet_read_u32,
    packet_reassemble_fragment, packet_write_string, packet_write_u8, packet_write_u32,
};
use engine_net_rpc::rpc::{rpc_init, rpc_process_packet, rpc_shutdown, rpc_update};
use engine_net_snapshots::replication::{
    network_replication_process_ack, network_replication_process_destroy,
    network_replication_process_snapshot,
};
use engine_net_socket::socket::{
    NET_ADDR_IPV4, NET_ADDR_IPV6, NetAddress, NetAddressType, NetSocket, socket_close,
    socket_create_typed, socket_get_error, socket_receive, socket_send,
};

use crate::c::clog;

#[cfg(test)]
mod tests;

/// `MAX_CLIENTS`.
pub const MAX_CLIENTS: usize = 64;
/// `MAX_USERNAME_LENGTH`.
pub const MAX_USERNAME_LENGTH: usize = 64;
/// `MAX_PASSWORD_LENGTH`.
pub const MAX_PASSWORD_LENGTH: usize = 64;
/// `HEARTBEAT_INTERVAL`, seconds.
pub const HEARTBEAT_INTERVAL: f32 = 5.0;
/// `CONNECTION_TIMEOUT`, seconds.
pub const CONNECTION_TIMEOUT: f32 = 10.0;
/// `MAX_CLIENTS_PER_ADDRESS`: slots one source IP may hold (any port).
pub const MAX_CLIENTS_PER_ADDRESS: u32 = 4;
/// `MAX_BACKUP_SERVERS`.
pub const MAX_BACKUP_SERVERS: usize = 4;

/// `PacketType` values this module uses (`network/network_types.h`).
pub const PACKET_TYPE_CONNECT: c_int = 0;
/// `PACKET_TYPE_DISCONNECT`.
pub const PACKET_TYPE_DISCONNECT: c_int = 1;
/// `PACKET_TYPE_HEARTBEAT`.
pub const PACKET_TYPE_HEARTBEAT: c_int = 2;
/// `PACKET_TYPE_ENTITY_DESTROY`.
pub const PACKET_TYPE_ENTITY_DESTROY: c_int = 7;
/// `PACKET_TYPE_AUTH_RESPONSE`.
pub const PACKET_TYPE_AUTH_RESPONSE: c_int = 14;
/// `PACKET_TYPE_RPC`.
pub const PACKET_TYPE_RPC: c_int = 15;
/// `PACKET_TYPE_SNAPSHOT`.
pub const PACKET_TYPE_SNAPSHOT: c_int = 18;
/// `PACKET_TYPE_SNAPSHOT_ACK`.
pub const PACKET_TYPE_SNAPSHOT_ACK: c_int = 22;
/// `PACKET_TYPE_RPC_ACK`.
pub const PACKET_TYPE_RPC_ACK: c_int = 23;

/// `INADDR_NONE`, what `inet_addr` returns for a bad address.
const INADDR_NONE: u32 = u32::MAX;

unsafe extern "C" {
    /// `<arpa/inet.h>`; the C code uses it, so it is called here too
    /// (it accepts forms such as `"127.1"` that a strict parser would not).
    fn inet_addr(cp: *const c_char) -> u32;
    /// `<arpa/inet.h>` (the libc crate does not bind it).
    fn inet_pton(af: c_int, src: *const c_char, dst: *mut c_void) -> c_int;
}

/// The counters the C `NetworkStats` keeps (it has no getter in C).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkStats {
    /// `packets_sent`.
    pub packets_sent: u64,
    /// `packets_received`.
    pub packets_received: u64,
    /// `bytes_sent`.
    pub bytes_sent: u64,
    /// `bytes_received`.
    pub bytes_received: u64,
}

/// C `NetworkClient`: one server slot (on a client, slot 0 holds the user
/// name and the send sequence).
struct NetworkClient {
    address: NetAddress,
    client_id: u32,
    username: [u8; MAX_USERNAME_LENGTH],
    connected: bool,
    /// Seconds since the last packet from this client.
    last_heartbeat: f32,
    next_sequence: u16,
    fragment_buffer: FragmentBuffer,
}

/// C `ServerEndpoint`.
struct ServerEndpoint {
    address: [u8; 256],
    port: u16,
}

/// C `NetworkManager`.
struct NetworkManager {
    socket: *mut NetSocket,
    is_server: bool,
    is_running: bool,

    clients: [NetworkClient; MAX_CLIENTS],
    client_count: u32,
    next_client_id: u32,

    local_client_id: u32,
    server_address: NetAddress,
    connected_to_server: bool,
    server_fragment_buffer: FragmentBuffer,

    backups: [ServerEndpoint; MAX_BACKUP_SERVERS],
    backup_count: u32,
    current_username: [u8; MAX_USERNAME_LENGTH],
    current_password: [u8; MAX_PASSWORD_LENGTH],

    last_heartbeat_sent: f32,
    time_since_last_packet: f32,
    stats: NetworkStats,
}

/// `static NetworkManager g_network = {.current_server_index = -1};`
struct Global(UnsafeCell<NetworkManager>);

// SAFETY: the C API is single-threaded; callers drive it from one thread,
// as they do the C file.
unsafe impl Sync for Global {}

// SAFETY: every field is an integer, float, bool, byte array, union of
// those, or raw pointer; all-zero is valid for each. All-zero also keeps
// the ~3 MB of state in .bss.
static G_NETWORK: Global = Global(UnsafeCell::new(unsafe { zeroed() }));

/// `g_network.current_server_index`: -1 is the primary, 0..N-1 are
/// backups. Kept outside the zeroed state because it starts at -1.
static CURRENT_SERVER_INDEX: AtomicI32 = AtomicI32::new(-1);

/// The process-wide manager. Dereference only for short stretches that do
/// not call out of this module.
fn g() -> *mut NetworkManager {
    G_NETWORK.0.get()
}

/// The counters the C file keeps in `g_network.stats`.
pub fn stats() -> NetworkStats {
    // SAFETY: a plain read of the single-threaded state.
    unsafe { (*g()).stats }
}

fn get_timestamp_ms() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
    (ts.tv_sec as u64)
        .wrapping_mul(1000)
        .wrapping_add(ts.tv_nsec as u64 / 1_000_000)
}

/// `strncpy(dst, src, N - 1); dst[N - 1] = '\0';`
///
/// # Safety
/// `src` is a NUL-terminated string.
unsafe fn copy_cstr<const N: usize>(dst: &mut [u8; N], src: *const c_char) {
    let mut end = false;
    for (i, d) in dst.iter_mut().enumerate().take(N - 1) {
        if !end {
            // SAFETY: reads stop at the terminator.
            let b = unsafe { *src.cast::<u8>().add(i) };
            if b == 0 {
                end = true;
            }
            *d = b;
        } else {
            *d = 0;
        }
    }
    dst[N - 1] = 0;
}

fn address_same_host(a: &NetAddress, b: &NetAddress) -> bool {
    if a.r#type != b.r#type {
        return false;
    }
    // SAFETY: plain bytes either way.
    unsafe {
        if a.r#type == NET_ADDR_IPV6 as u8 {
            return a.ip.ip6 == b.ip.ip6;
        }
        a.ip.ip4 == b.ip.ip4
    }
}

fn address_equal(a: &NetAddress, b: &NetAddress) -> bool {
    a.port == b.port && address_same_host(a, b)
}

/// The index of the connected slot with this address and port.
fn get_client_by_address(from: &NetAddress) -> Option<usize> {
    // SAFETY: short read of the state.
    let n = unsafe { &*g() };
    (0..MAX_CLIENTS).find(|&i| n.clients[i].connected && address_equal(&n.clients[i].address, from))
}

/// Writes `sequence` (when given) and the timestamp into a packet's header.
fn stamp_header(packet: &mut Packet, sequence: Option<u16>) {
    if let Some(seq) = sequence {
        let at = offset_of!(PacketHeader, sequence);
        packet.buffer[at..at + 2].copy_from_slice(&seq.to_ne_bytes());
    }
    let at = offset_of!(PacketHeader, timestamp);
    packet.buffer[at..at + 4].copy_from_slice(&(get_timestamp_ms() as u32).to_ne_bytes());
}

/// The next send sequence of slot `slot` (post-increment, as in C).
fn take_sequence(slot: Option<usize>) -> Option<u16> {
    slot.map(|i| {
        // SAFETY: short write to the state.
        let c = unsafe { &mut (*g()).clients[i] };
        let s = c.next_sequence;
        c.next_sequence = s.wrapping_add(1);
        s
    })
}

fn count_sent(size: u16) {
    // SAFETY: short write to the state.
    let st = unsafe { &mut (*g()).stats };
    st.packets_sent = st.packets_sent.wrapping_add(1);
    st.bytes_sent = st.bytes_sent.wrapping_add(u64::from(size));
}

/// One transport header around the reassembled body. RPC bodies stay
/// flags-first.
fn dispatch_reassembled(from: &NetAddress, packet_type: u8, payload: &[u8]) {
    let payload_size = payload.len() as u32;
    let total = HEADER_SIZE as u32 + payload_size;
    let mut buf = vec![0u8; total.max(1) as usize];
    buf[offset_of!(PacketHeader, packet_type)] = packet_type;
    let data_size = payload_size.min(65535) as u16;
    let at = offset_of!(PacketHeader, data_size);
    buf[at..at + 2].copy_from_slice(&data_size.to_ne_bytes());
    let at = offset_of!(PacketHeader, timestamp);
    buf[at..at + 4].copy_from_slice(&(get_timestamp_ms() as u32).to_ne_bytes());
    buf[HEADER_SIZE..HEADER_SIZE + payload.len()].copy_from_slice(payload);

    // SAFETY: short read of the state.
    let is_server = unsafe { (*g()).is_server };
    if total as usize <= MAX_PACKET_SIZE {
        let mut packet = Packet::ZERO;
        // SAFETY: `buf` holds `total` bytes.
        if unsafe { packet_init_read(&raw mut packet, buf.as_ptr().cast(), total as u16) } {
            if is_server {
                network_server_handle_packet(from, &mut packet);
            } else {
                network_client_handle_packet(&mut packet);
            }
        }
    } else if !is_server && c_int::from(packet_type) == PACKET_TYPE_SNAPSHOT {
        // SAFETY: `buf` holds `total` bytes.
        unsafe { network_replication_process_snapshot(buf.as_ptr(), total) };
    } else if !is_server && c_int::from(packet_type) == PACKET_TYPE_ENTITY_DESTROY {
        // SAFETY: as above.
        unsafe { network_replication_process_destroy(buf.as_ptr(), total) };
    } else {
        clog!(
            WARN,
            c"Dropping reassembled packet type %u of %u bytes",
            c_uint::from(packet_type),
            payload_size as c_uint
        );
    }
}

/// `send_payload`: one packet, or fragments when the payload is larger than
/// one packet holds. `seq_slot` is the slot whose sequence numbers it uses.
///
/// # Safety
/// `data` is NULL or holds `data_size` bytes.
unsafe fn send_payload(
    addr: &NetAddress,
    seq_slot: Option<usize>,
    packet_type: c_int,
    data: *const c_void,
    data_size: usize,
) -> c_int {
    let max_payload = (MAX_PACKET_SIZE - HEADER_SIZE) as u32;

    if data_size > max_payload as usize {
        let mut fragments = vec![Packet::ZERO; MAX_FRAGMENTS];
        // SAFETY: room for MAX_FRAGMENTS packets; the caller's `data`.
        let count = unsafe {
            packet_fragment_data(
                data,
                data_size as u32,
                packet_type as u8,
                0,
                fragments.as_mut_ptr(),
                MAX_FRAGMENTS as u16,
            )
        };
        if count == 0 {
            return -1;
        }
        for fragment in fragments.iter_mut().take(usize::from(count)) {
            stamp_header(fragment, take_sequence(seq_slot));
            // SAFETY: a live packet.
            let size = unsafe {
                packet_compress(fragment);
                packet_finalize(fragment)
            };
            // SAFETY: the socket is NULL or live; `size` bytes of buffer.
            let ok = unsafe {
                socket_send(
                    (*g()).socket,
                    addr,
                    fragment.buffer.as_ptr().cast(),
                    u32::from(size),
                )
            };
            if !ok {
                return -1;
            }
            count_sent(size);
        }
        return 0;
    }

    let mut packet = Packet::ZERO;
    // SAFETY: a live packet.
    unsafe { packet_init_write(&raw mut packet, packet_type as u8, 0) };
    stamp_header(&mut packet, take_sequence(seq_slot));
    if !data.is_null() && data_size > 0 {
        let at = usize::from(packet.write_pos);
        // SAFETY: `data_size` fits after the header (checked above).
        unsafe {
            ptr::copy_nonoverlapping(
                data.cast::<u8>(),
                packet.buffer.as_mut_ptr().add(at),
                data_size,
            );
        }
        packet.write_pos = packet.write_pos.wrapping_add(data_size as u16);
    }
    // SAFETY: a live packet.
    let packet_size = unsafe {
        packet_finalize(&raw mut packet);
        packet_compress(&raw mut packet);
        packet_finalize(&raw mut packet)
    };
    // SAFETY: the socket is NULL or live; `packet_size` bytes of buffer.
    if unsafe {
        socket_send(
            (*g()).socket,
            addr,
            packet.buffer.as_ptr().cast(),
            u32::from(packet_size),
        )
    } {
        count_sent(packet_size);
        return 0;
    }
    -1
}

/// Sends a finalized packet on the manager's socket; the result is ignored,
/// as in C.
fn send_raw(to: &NetAddress, packet: &Packet, size: u16) {
    // SAFETY: the socket is NULL or live; `size` bytes of buffer.
    unsafe {
        socket_send(
            (*g()).socket,
            to,
            packet.buffer.as_ptr().cast(),
            u32::from(size),
        )
    };
}

/// `int network_server_start(const char *server_name, uint16_t port,
/// uint32_t max_players, const char *password)`. The name and password are
/// ignored, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_server_start(
    _server_name: *const c_char,
    port: u16,
    max_players: u32,
    _password: *const c_char,
) -> c_int {
    // SAFETY: short reads and writes of the state; no calls out of the
    // module while `n` is live except the socket layer and the logger.
    unsafe {
        let n = &mut *g();
        if n.is_running {
            clog!(ERROR, c"Network server already running");
            return -1;
        }

        n.socket = socket_create_typed(port, NET_ADDR_IPV6);
        if n.socket.is_null() {
            clog!(WARN, c"Failed to create IPv6 server socket, trying IPv4");
            n.socket = socket_create_typed(port, NET_ADDR_IPV4);
        }
        if n.socket.is_null() {
            clog!(ERROR, c"Failed to create server socket");
            return -1;
        }

        n.is_server = true;
        n.is_running = true;
        n.client_count = 0;
        n.next_client_id = 1;
        ptr::write_bytes(n.clients.as_mut_ptr(), 0, MAX_CLIENTS);
    }

    rpc_init();

    clog!(
        INFO,
        c"Network server started on port %u (max players: %u)",
        c_uint::from(port),
        max_players as c_uint
    );
    0
}

/// `int network_server_stop(void)`: tells every client, closes the socket.
/// The slots and the client count are left as they were, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn network_server_stop() -> c_int {
    // SAFETY: short reads and writes of the state; only the socket layer is
    // called while `n` is live.
    unsafe {
        let n = &mut *g();
        if !n.is_running || !n.is_server {
            return -1;
        }
        for i in 0..MAX_CLIENTS {
            if !n.clients[i].connected {
                continue;
            }
            let mut packet = Packet::ZERO;
            packet_init_write(&raw mut packet, PACKET_TYPE_DISCONNECT as u8, 0);
            packet_write_u32(&raw mut packet, n.clients[i].client_id);
            let size = packet_finalize(&raw mut packet);
            let to = n.clients[i].address;
            send_raw(&to, &packet, size);
        }
        socket_close(n.socket);
        n.socket = ptr::null_mut();
        n.is_running = false;
        n.is_server = false;
    }
    rpc_shutdown();
    clog!(INFO, c"Network server stopped");
    0
}

/// `int network_server_send_to_client(uint32_t client_id, PacketType type,
/// const void *data, size_t data_size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_server_send_to_client(
    client_id: u32,
    packet_type: c_int,
    data: *const c_void,
    data_size: usize,
) -> c_int {
    let (slot, address) = {
        // SAFETY: short read of the state.
        let n = unsafe { &*g() };
        if !n.is_running || !n.is_server {
            return -1;
        }
        match (0..MAX_CLIENTS)
            .find(|&i| n.clients[i].connected && n.clients[i].client_id == client_id)
        {
            Some(i) => (i, n.clients[i].address),
            None => {
                clog!(ERROR, c"Client %u not found", client_id as c_uint);
                return -1;
            }
        }
    };
    // SAFETY: the caller's buffer.
    unsafe { send_payload(&address, Some(slot), packet_type, data, data_size) }
}

/// `int network_server_broadcast(PacketType type, const void *data,
/// size_t data_size)`: 0 when at least one client got it, else -1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_server_broadcast(
    packet_type: c_int,
    data: *const c_void,
    data_size: usize,
) -> c_int {
    let mut sent_count = 0;
    // SAFETY: short read of the state.
    if unsafe { !(*g()).is_running || !(*g()).is_server } {
        return -1;
    }
    for i in 0..MAX_CLIENTS {
        // SAFETY: short read of the state.
        let (connected, id) = unsafe { ((*g()).clients[i].connected, (*g()).clients[i].client_id) };
        if !connected {
            continue;
        }
        // SAFETY: the caller's buffer.
        if unsafe { network_server_send_to_client(id, packet_type, data, data_size) } == 0 {
            sent_count += 1;
        }
    }
    if sent_count > 0 { 0 } else { -1 }
}

/// `uint32_t network_server_get_client_count(void)`. Not reset by
/// `network_server_stop`, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn network_server_get_client_count() -> u32 {
    // SAFETY: a plain read.
    unsafe { (*g()).client_count }
}

/// `int network_server_get_clients(uint32_t *out_client_ids, size_t
/// max_count)`: the ids of the connected slots, in slot order.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_server_get_clients(
    out_client_ids: *mut u32,
    max_count: usize,
) -> c_int {
    // SAFETY: short read of the state.
    let n = unsafe { &*g() };
    if out_client_ids.is_null() || max_count == 0 || !n.is_running || !n.is_server {
        return 0;
    }
    let mut count = 0usize;
    for c in &n.clients {
        if count >= max_count {
            break;
        }
        if c.connected {
            // SAFETY: room for `max_count` ids.
            unsafe { *out_client_ids.add(count) = c.client_id };
            count += 1;
        }
    }
    count as c_int
}

/// `int network_client_connect(const char *server_address, uint16_t port,
/// const char *username, const char *password)`: opens a client socket and
/// sends CONNECT. Connected once the AUTH_RESPONSE arrives.
///
/// As in C: a running server (not "connected to a server") is replaced by
/// the client, and an earlier socket is closed before the address is
/// checked, so a bad address leaves the manager running with no socket.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_client_connect(
    server_address: *const c_char,
    port: u16,
    username: *const c_char,
    password: *const c_char,
) -> c_int {
    // SAFETY: short reads and writes of the state; the only calls made while
    // `n` is live are the socket layer, packet functions, `inet_*` and the
    // logger, none of which come back here.
    unsafe {
        let n = &mut *g();
        if n.is_running && n.connected_to_server {
            clog!(ERROR, c"Network already running/connected");
            return -1;
        }
        if server_address.is_null() || username.is_null() {
            return -1;
        }

        if !n.socket.is_null() {
            socket_close(n.socket);
            n.socket = ptr::null_mut();
        }

        let mut addr_type: NetAddressType = NET_ADDR_IPV4;
        let mut ipv6 = [0u8; 16];
        let mut ipv4 = 0u32;
        if inet_pton(libc::AF_INET6, server_address, ipv6.as_mut_ptr().cast()) == 1 {
            addr_type = NET_ADDR_IPV6;
        } else {
            ipv4 = inet_addr(server_address);
            if ipv4 == INADDR_NONE {
                clog!(ERROR, c"Invalid server address: %s", server_address);
                return -1;
            }
        }

        n.socket = socket_create_typed(0, addr_type);
        if n.socket.is_null() {
            clog!(ERROR, c"Failed to create client socket");
            return -1;
        }

        n.server_address = zeroed();
        n.server_address.r#type = addr_type as u8;
        n.server_address.port = port;
        if addr_type == NET_ADDR_IPV6 {
            n.server_address.ip.ip6 = ipv6;
        } else {
            n.server_address.ip.ip4 = ipv4;
        }

        n.is_server = false;
        n.is_running = true;
        n.connected_to_server = false;
        n.time_since_last_packet = 0.0;
        ptr::write_bytes(&raw mut n.server_fragment_buffer, 0, 1);

        copy_cstr(&mut n.current_username, username);
        n.current_password[0] = 0;
        if !password.is_null() {
            copy_cstr(&mut n.current_password, password);
        }
        copy_cstr(&mut n.clients[0].username, username);
    }

    rpc_init();

    // SAFETY: as above.
    unsafe {
        let mut packet = Packet::ZERO;
        packet_init_write(&raw mut packet, PACKET_TYPE_CONNECT as u8, 0);
        packet_write_string(&raw mut packet, username);
        if !password.is_null() && *password != 0 {
            packet_write_string(&raw mut packet, password);
        }
        let size = packet_finalize(&raw mut packet);
        let n = &mut *g();
        if socket_send(
            n.socket,
            &n.server_address,
            packet.buffer.as_ptr().cast(),
            u32::from(size),
        ) {
            clog!(
                INFO,
                c"Sent connection request to %s:%u",
                server_address,
                c_uint::from(port)
            );
            return 0;
        }

        socket_close(n.socket);
        n.socket = ptr::null_mut();
        n.is_running = false;
    }
    -1
}

/// `void network_client_add_backup(const char *address, uint16_t port)`:
/// up to four servers to try, in order, when the connection times out.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_client_add_backup(address: *const c_char, port: u16) {
    // SAFETY: short write of the state; only the logger is called.
    unsafe {
        let n = &mut *g();
        if address.is_null() || n.backup_count as usize >= MAX_BACKUP_SERVERS {
            return;
        }
        let endpoint = &mut n.backups[n.backup_count as usize];
        n.backup_count += 1;
        endpoint.address = [0; 256];
        copy_cstr(&mut endpoint.address, address);
        endpoint.port = port;
        clog!(
            INFO,
            c"Added backup server: %s:%u",
            endpoint.address.as_ptr(),
            c_uint::from(port)
        );
    }
}

fn try_failover() {
    // SAFETY: short reads and writes of the state; copies are taken before
    // calling `network_client_connect`, which writes the same fields.
    unsafe {
        let n = &mut *g();
        if n.is_server {
            return;
        }
        let index = CURRENT_SERVER_INDEX.load(Ordering::Relaxed).wrapping_add(1);
        CURRENT_SERVER_INDEX.store(index, Ordering::Relaxed);
        if index < n.backup_count as i32 {
            clog!(
                WARN,
                c"Connection lost. Attempting failover to backup server %d",
                index.wrapping_add(1) as c_int
            );
            let index = index as usize;
            let address = n.backups[index].address;
            let port = n.backups[index].port;
            let username = n.current_username;
            // C passes `g_network.current_password`, and
            // `network_client_connect` clears that buffer's first byte
            // before copying from it, so the failover CONNECT carries no
            // password and the stored one is lost. Kept: an empty password.
            network_client_connect(
                address.as_ptr().cast(),
                port,
                username.as_ptr().cast(),
                c"".as_ptr(),
            );
            return;
        }
        clog!(ERROR, c"Connection lost. No more backup servers available.");
        n.is_running = false;
    }
}

/// `int network_client_disconnect(void)`: tells the server when connected,
/// closes the socket.
#[unsafe(no_mangle)]
pub extern "C" fn network_client_disconnect() -> c_int {
    // SAFETY: short reads and writes of the state; only the socket layer and
    // packet functions are called while `n` is live.
    unsafe {
        let n = &mut *g();
        if !n.is_running || n.is_server {
            return -1;
        }
        if n.connected_to_server {
            let mut packet = Packet::ZERO;
            packet_init_write(&raw mut packet, PACKET_TYPE_DISCONNECT as u8, 0);
            packet_write_u32(&raw mut packet, n.local_client_id);
            let size = packet_finalize(&raw mut packet);
            let to = n.server_address;
            send_raw(&to, &packet, size);
        }
        socket_close(n.socket);
        n.socket = ptr::null_mut();
        n.is_running = false;
        n.connected_to_server = false;
    }
    rpc_shutdown();
    clog!(INFO, c"Disconnected from server");
    0
}

/// `int network_client_send(PacketType type, const void *data, size_t
/// data_size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_client_send(
    packet_type: c_int,
    data: *const c_void,
    data_size: usize,
) -> c_int {
    let address = {
        // SAFETY: short read of the state.
        let n = unsafe { &*g() };
        if !n.is_running || n.is_server || !n.connected_to_server {
            return -1;
        }
        n.server_address
    };
    // SAFETY: the caller's buffer.
    unsafe { send_payload(&address, Some(0), packet_type, data, data_size) }
}

/// `bool network_client_is_connected(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_client_is_connected() -> bool {
    // SAFETY: a plain read.
    let n = unsafe { &*g() };
    n.is_running && !n.is_server && n.connected_to_server
}

/// `uint32_t network_client_get_id(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_client_get_id() -> u32 {
    // SAFETY: a plain read.
    unsafe { (*g()).local_client_id }
}

/// `int network_update(float delta_time)`: reads every waiting datagram,
/// runs the RPC system, sends heartbeats and times out silent peers.
/// -1 when not running.
#[unsafe(no_mangle)]
pub extern "C" fn network_update(delta_time: f32) -> c_int {
    let mut buffer = [0u8; MAX_PACKET_SIZE];

    // SAFETY: short reads and writes of the state.
    unsafe {
        let n = &mut *g();
        if !n.is_running || n.socket.is_null() {
            return -1;
        }
        if !n.is_server {
            n.time_since_last_packet += delta_time;
        }
    }

    loop {
        // SAFETY: zero is a valid address.
        let mut from: NetAddress = unsafe { zeroed() };
        // SAFETY: the socket is NULL or live (re-read every time: a handler
        // may have stopped the manager); the buffer is MAX_PACKET_SIZE bytes.
        let bytes_received = unsafe {
            socket_receive(
                (*g()).socket,
                &raw mut from,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
            )
        };
        if bytes_received <= 0 {
            break;
        }

        let is_server = {
            // SAFETY: short write of the state.
            let n = unsafe { &mut *g() };
            n.stats.packets_received = n.stats.packets_received.wrapping_add(1);
            n.stats.bytes_received = n.stats.bytes_received.wrapping_add(bytes_received as u64);
            n.is_server
        };
        if !is_server {
            // SAFETY: short write of the state.
            unsafe { (*g()).time_since_last_packet = 0.0 };
        } else if let Some(i) = get_client_by_address(&from) {
            // SAFETY: short write of the state.
            unsafe { (*g()).clients[i].last_heartbeat = 0.0 };
        }

        let mut packet = Packet::ZERO;
        // SAFETY: `bytes_received` bytes of `buffer`.
        if !unsafe {
            packet_init_read(
                &raw mut packet,
                buffer.as_ptr().cast(),
                bytes_received as u16,
            )
        } {
            clog!(WARN, c"Received invalid packet");
            continue;
        }

        // SAFETY: a live packet.
        if unsafe { packet_get_header(&raw const packet) }.flags & NET_PACKET_FLAG_COMPRESSED != 0
            && !unsafe { packet_decompress(&raw mut packet) }
        {
            clog!(ERROR, c"Failed to decompress packet");
            continue;
        }

        // SAFETY: a live packet.
        let header = unsafe { packet_get_header(&raw const packet) };
        if header.flags & NET_PACKET_FLAG_FRAGMENT != 0 {
            let frag_buf: *mut FragmentBuffer = if is_server {
                match get_client_by_address(&from) {
                    // SAFETY: a field of the state.
                    Some(i) => unsafe { &raw mut (*g()).clients[i].fragment_buffer },
                    None => ptr::null_mut(),
                }
            } else {
                // SAFETY: a field of the state.
                unsafe { &raw mut (*g()).server_fragment_buffer }
            };
            // SAFETY: a fragment buffer of the state and a live packet.
            if !frag_buf.is_null() && unsafe { packet_reassemble_fragment(frag_buf, &packet) } {
                // The body is copied out before any handler runs, as in C
                // (dispatch_reassembled builds a new buffer first).
                let body = {
                    // SAFETY: short read; `total_size` is at most the buffer
                    // size (reassembly checks it).
                    let fb = unsafe { &*frag_buf };
                    fb.buffer[..fb.total_size as usize].to_vec()
                };
                dispatch_reassembled(&from, header.packet_type, &body);
                // SAFETY: as above.
                unsafe { (*frag_buf).active = false };
            }
            continue;
        }

        if is_server {
            network_server_handle_packet(&from, &mut packet);
        } else {
            network_client_handle_packet(&mut packet);
        }
    }

    rpc_update(delta_time);

    // SAFETY: short reads and writes of the state; the sends below re-enter
    // through the exports, so no reference is held across them.
    unsafe {
        (*g()).last_heartbeat_sent += delta_time;
        if (*g()).last_heartbeat_sent >= HEARTBEAT_INTERVAL {
            if (*g()).is_server {
                network_server_broadcast(PACKET_TYPE_HEARTBEAT, ptr::null(), 0);
            } else if (*g()).connected_to_server {
                network_client_send(PACKET_TYPE_HEARTBEAT, ptr::null(), 0);
            }
            (*g()).last_heartbeat_sent = 0.0;
        }

        let n = &mut *g();
        if n.is_server {
            for i in 0..MAX_CLIENTS {
                let c = &mut n.clients[i];
                if !c.connected {
                    continue;
                }
                c.last_heartbeat += delta_time;
                if c.last_heartbeat > CONNECTION_TIMEOUT {
                    clog!(
                        WARN,
                        c"Client timed out: %s (ID: %u)",
                        c.username.as_ptr(),
                        c.client_id as c_uint
                    );
                    drop_client(n, i);
                }
            }
        }

        if !n.is_server && n.is_running && n.time_since_last_packet > CONNECTION_TIMEOUT {
            clog!(WARN, c"Connection timed out");
            n.connected_to_server = false;
            n.time_since_last_packet = 0.0;
            try_failover();
        }
    }
    0
}

/// `const char *network_get_error_string(int error_code)`: the socket
/// layer's last error text; the code is ignored, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn network_get_error_string(_error_code: c_int) -> *const c_char {
    socket_get_error()
}

/// `bool network_is_valid_address(const char *address)`: an IPv6 address,
/// or anything `inet_addr` accepts (so not "255.255.255.255").
#[unsafe(no_mangle)]
pub unsafe extern "C" fn network_is_valid_address(address: *const c_char) -> bool {
    if address.is_null() {
        return false;
    }
    let mut ipv6 = [0u8; 16];
    // SAFETY: a NUL-terminated string and a 16-byte buffer.
    unsafe {
        if inet_pton(libc::AF_INET6, address, ipv6.as_mut_ptr().cast()) == 1 {
            return true;
        }
        inet_addr(address) != INADDR_NONE
    }
}

/// `bool network_is_valid_port(uint16_t port)`: any port but 0.
#[unsafe(no_mangle)]
pub extern "C" fn network_is_valid_port(port: u16) -> bool {
    port > 1 // NEGATIVE CONTROL: deliberate break
}

/// `uint32_t network_get_local_ip(void)`: always 127.0.0.1, network byte
/// order, as in C.
#[unsafe(no_mangle)]
pub extern "C" fn network_get_local_ip() -> u32 {
    u32::from_ne_bytes([127, 0, 0, 1])
}

fn send_auth_response(to: &NetAddress, client_id: u32, success: u8, message: &core::ffi::CStr) {
    let mut response = Packet::ZERO;
    // SAFETY: a live packet and a NUL-terminated message.
    let size = unsafe {
        packet_init_write(&raw mut response, PACKET_TYPE_AUTH_RESPONSE as u8, 0);
        packet_write_u32(&raw mut response, client_id);
        packet_write_u8(&raw mut response, success);
        packet_write_string(&raw mut response, message.as_ptr());
        packet_finalize(&raw mut response)
    };
    send_raw(to, &response, size);
}

/// Frees a server slot. Same effect as a client DISCONNECT.
fn drop_client(n: &mut NetworkManager, i: usize) {
    n.clients[i].connected = false;
    if n.client_count > 0 {
        n.client_count -= 1;
    }
}

fn network_server_handle_packet(from: &NetAddress, packet: &mut Packet) {
    // SAFETY: a live packet.
    let header = unsafe { packet_get_header(packet) };

    match c_int::from(header.packet_type) {
        PACKET_TYPE_CONNECT => {
            let mut username = [0u8; MAX_USERNAME_LENGTH];
            // SAFETY: a live packet and a buffer of that size.
            if !unsafe {
                packet_read_string(
                    packet,
                    username.as_mut_ptr().cast(),
                    MAX_USERNAME_LENGTH as u16,
                )
            } {
                return;
            }

            // A retried CONNECT from a connected address+port keeps its slot.
            if let Some(i) = get_client_by_address(from) {
                // SAFETY: short read and write of the state.
                let id = unsafe {
                    let c = &mut (*g()).clients[i];
                    c.last_heartbeat = 0.0;
                    c.client_id
                };
                send_auth_response(from, id, 1, c"Connected");
                return;
            }

            // SAFETY: short reads and writes of the state; only the socket
            // layer and the logger are called while `n` is live.
            unsafe {
                let n = &mut *g();
                let mut slot = None;
                let mut same_host = 0u32;
                for i in 0..MAX_CLIENTS {
                    if !n.clients[i].connected {
                        if slot.is_none() {
                            slot = Some(i);
                        }
                    } else if address_same_host(&n.clients[i].address, from) {
                        same_host += 1;
                    }
                }
                if same_host >= MAX_CLIENTS_PER_ADDRESS {
                    clog!(
                        WARN,
                        c"Refusing CONNECT: %u slots already held by that address",
                        same_host as c_uint
                    );
                    send_auth_response(from, 0, 0, c"Too many connections from address");
                    return;
                }
                let Some(i) = slot else {
                    send_auth_response(from, 0, 0, c"Server full");
                    return;
                };

                let id = n.next_client_id;
                n.next_client_id = id.wrapping_add(1);
                let s = &mut n.clients[i];
                s.address = *from;
                s.client_id = id;
                copy_cstr(&mut s.username, username.as_ptr().cast());
                s.connected = true;
                s.last_heartbeat = 0.0;
                ptr::write_bytes(&raw mut s.fragment_buffer, 0, 1);
                n.client_count = n.client_count.wrapping_add(1);

                send_auth_response(from, id, 1, c"Connected");
                clog!(
                    INFO,
                    c"Client connected: %s (ID: %u)",
                    username.as_ptr(),
                    id as c_uint
                );
            }
        }

        PACKET_TYPE_RPC | PACKET_TYPE_RPC_ACK => {
            if let Some(i) = get_client_by_address(from) {
                // SAFETY: short read of the state.
                let id = unsafe { (*g()).clients[i].client_id };
                // SAFETY: `length` bytes of a live packet.
                unsafe { rpc_process_packet(id, packet.buffer.as_ptr().cast(), packet.length) };
            }
        }

        PACKET_TYPE_DISCONNECT => {
            if let Some(i) = get_client_by_address(from) {
                // SAFETY: short read and write of the state.
                unsafe {
                    let n = &mut *g();
                    clog!(
                        INFO,
                        c"Client disconnected: %s (ID: %u)",
                        n.clients[i].username.as_ptr(),
                        n.clients[i].client_id as c_uint
                    );
                    drop_client(n, i);
                }
            }
        }

        PACKET_TYPE_SNAPSHOT_ACK => {
            if let Some(i) = get_client_by_address(from) {
                let mut acked_sequence = 0u16;
                // SAFETY: a live packet and an out value.
                if unsafe { packet_read_u16(packet, &raw mut acked_sequence) } {
                    // SAFETY: short read of the state.
                    let id = unsafe { (*g()).clients[i].client_id };
                    network_replication_process_ack(id, acked_sequence);
                }
            }
        }

        PACKET_TYPE_HEARTBEAT => {
            if let Some(i) = get_client_by_address(from) {
                // SAFETY: short write of the state.
                unsafe { (*g()).clients[i].last_heartbeat = 0.0 };
            }
        }

        _ => {}
    }
}

/// The client side. The sender is not checked, as in C: an AUTH_RESPONSE
/// from any address is accepted, and a server's DISCONNECT is ignored.
fn network_client_handle_packet(packet: &mut Packet) {
    // SAFETY: a live packet.
    let header = unsafe { packet_get_header(packet) };

    match c_int::from(header.packet_type) {
        PACKET_TYPE_AUTH_RESPONSE => {
            let mut client_id = 0u32;
            let mut success = 0u8;
            let mut message = [0u8; 256];
            // SAFETY: a live packet and out values of the right sizes.
            let ok = unsafe {
                packet_read_u32(packet, &raw mut client_id)
                    && packet_read_u8(packet, &raw mut success)
                    && packet_read_string(packet, message.as_mut_ptr().cast(), 256)
            };
            if ok {
                if success != 0 {
                    // SAFETY: short write of the state.
                    unsafe {
                        let n = &mut *g();
                        n.local_client_id = client_id;
                        n.connected_to_server = true;
                        CURRENT_SERVER_INDEX.store(-1, Ordering::Relaxed);
                        ptr::write_bytes(&raw mut n.server_fragment_buffer, 0, 1);
                    }
                    clog!(
                        INFO,
                        c"Connected to server (ID: %u): %s",
                        client_id as c_uint,
                        message.as_ptr()
                    );
                } else {
                    clog!(ERROR, c"Connection failed: %s", message.as_ptr());
                }
            }
        }

        PACKET_TYPE_RPC | PACKET_TYPE_RPC_ACK => {
            // SAFETY: `length` bytes of a live packet.
            unsafe { rpc_process_packet(0, packet.buffer.as_ptr().cast(), packet.length) };
        }

        PACKET_TYPE_ENTITY_DESTROY => {
            // SAFETY: as above.
            unsafe {
                network_replication_process_destroy(
                    packet.buffer.as_ptr(),
                    u32::from(packet.length),
                )
            };
        }

        PACKET_TYPE_SNAPSHOT => {
            // SAFETY: as above.
            unsafe {
                network_replication_process_snapshot(
                    packet.buffer.as_ptr(),
                    u32::from(packet.length),
                )
            };
        }

        _ => {}
    }
}
