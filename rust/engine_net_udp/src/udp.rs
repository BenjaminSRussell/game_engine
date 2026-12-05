//! Port of `src/engine/network/transport/udp_socket.c` (unix branch).
//!
//! The structs keep the C layout (`include/network/transport/udp_socket.h`)
//! and sockets are allocated with `calloc`, so C code may read their fields
//! (the reliable channel passes them to `udp_socket_send_to`).
//!
//! Hosts resolve through `gethostbyname` and print through `inet_ntop` and
//! `snprintf`, and ports parse with `atoi`, exactly as in C, so the results
//! match byte for byte.

use crate::c::clog;
use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::mem::{size_of, zeroed};
use core::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
mod tests;

/// `typedef int socket_t` on unix.
pub type Socket = c_int;
/// `INVALID_SOCKET`.
pub const INVALID_SOCKET: Socket = -1;
/// `SOCKET_ERROR`.
const SOCKET_ERROR: c_int = -1;
/// `INET_ADDRSTRLEN`.
const INET_ADDRSTRLEN: libc::socklen_t = 16;
/// `UDP_BUFFER_SIZE`.
pub const UDP_BUFFER_SIZE: usize = 2048;

/// `NetworkAddress`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetworkAddress {
    /// The host as text.
    pub address: [c_char; 64],
    /// The port, host byte order.
    pub port: u16,
    /// The socket address.
    pub addr: libc::sockaddr_in,
}

/// `UDPSocket`.
#[repr(C)]
pub struct UdpSocket {
    /// The file descriptor, or `INVALID_SOCKET`.
    pub socket: Socket,
    /// Set by bind.
    pub local_address: NetworkAddress,
    /// Set by connect; where `udp_socket_send` sends.
    pub remote_address: NetworkAddress,
    /// `is_bound`.
    pub is_bound: bool,
    /// `is_connected`.
    pub is_connected: bool,
    /// `packets_sent`.
    pub packets_sent: u32,
    /// `packets_received`.
    pub packets_received: u32,
    /// `bytes_sent`.
    pub bytes_sent: u32,
    /// `bytes_received`.
    pub bytes_received: u32,
    /// `send_errors`.
    pub send_errors: u32,
    /// `recv_errors` (would-block receives count too, as in C).
    pub recv_errors: u32,
    /// Unused by the C code.
    pub send_buffer: [u8; UDP_BUFFER_SIZE],
    /// Unused by the C code.
    pub recv_buffer: [u8; UDP_BUFFER_SIZE],
    /// Unused by the C code.
    pub send_buffer_size: u32,
    /// Unused by the C code.
    pub recv_buffer_size: u32,
}

/// `UDPStats`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct UdpStats {
    /// `packets_sent`.
    pub packets_sent: u32,
    /// `packets_received`.
    pub packets_received: u32,
    /// `bytes_sent`.
    pub bytes_sent: u32,
    /// `bytes_received`.
    pub bytes_received: u32,
    /// `send_errors`.
    pub send_errors: u32,
    /// `recv_errors`.
    pub recv_errors: u32,
    /// Not a latency: average received bytes per packet, in KiB (as in C).
    pub avg_latency_ms: f32,
}

const _: () = {
    assert!(size_of::<libc::sockaddr_in>() == 16);
    assert!(size_of::<NetworkAddress>() == 84);
    assert!(core::mem::offset_of!(NetworkAddress, addr) == 68);
    assert!(core::mem::offset_of!(UdpSocket, is_bound) == 172);
    assert!(core::mem::offset_of!(UdpSocket, send_buffer) == 200);
    assert!(size_of::<UdpSocket>() == 4304);
    assert!(size_of::<UdpStats>() == 28);
};

/// `struct hostent`, declared here because only its first fields are used.
#[repr(C)]
struct HostEnt {
    h_name: *mut c_char,
    h_aliases: *mut *mut c_char,
    h_addrtype: c_int,
    h_length: c_int,
    h_addr_list: *mut *mut c_char,
}

unsafe extern "C" {
    /// `<netdb.h>`; the C code's resolver.
    fn gethostbyname(name: *const c_char) -> *mut HostEnt;
    /// `<arpa/inet.h>`.
    fn inet_ntop(
        af: c_int,
        src: *const c_void,
        dst: *mut c_char,
        size: libc::socklen_t,
    ) -> *const c_char;
}

/// `g_network_initialized`.
static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// `bool network_initialize(void)`: sets the flag (Winsock start-up in C on
/// Windows only).
#[unsafe(no_mangle)]
pub extern "C" fn network_initialize() -> bool {
    if INITIALIZED.load(Ordering::Relaxed) {
        clog!(WARN, c"Network already initialized");
        return true;
    }
    INITIALIZED.store(true, Ordering::Relaxed);
    clog!(INFO, c"Network initialized");
    true
}

/// `void network_shutdown(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_shutdown() {
    if !INITIALIZED.load(Ordering::Relaxed) {
        return;
    }
    INITIALIZED.store(false, Ordering::Relaxed);
    clog!(INFO, c"Network shutdown");
}

/// `bool network_is_initialized(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn network_is_initialized() -> bool {
    INITIALIZED.load(Ordering::Relaxed)
}

fn errno() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// `udp_socket_would_block` for a saved `errno`.
fn is_would_block(e: c_int) -> bool {
    e == libc::EAGAIN || e == libc::EWOULDBLOCK
}

/// `udp_socket_get_last_error` for a saved `errno`.
fn error_text(e: c_int) -> &'static CStr {
    match e {
        libc::EAGAIN => c"Would block",
        libc::ECONNRESET => c"Connection reset by peer",
        libc::ETIMEDOUT => c"Connection timed out",
        libc::ECONNREFUSED => c"Connection refused",
        libc::EHOSTUNREACH => c"Host unreachable",
        libc::ENOTCONN => c"Not connected",
        libc::EADDRINUSE => c"Address already in use",
        libc::EADDRNOTAVAIL => c"Address not available",
        // EWOULDBLOCK equals EAGAIN on Linux and macOS, so the C switch's
        // separate case never exists there.
        e if e == libc::EWOULDBLOCK => c"Would block",
        _ => c"Unknown error",
    }
}

fn last_error() -> *const c_char {
    error_text(errno()).as_ptr()
}

fn zero_address() -> NetworkAddress {
    // SAFETY: plain C data; all zeros is valid.
    unsafe { zeroed() }
}

fn set_port(address: &mut NetworkAddress, port: u16) {
    address.port = port;
    address.addr.sin_port = port.to_be();
}

fn reset_stats(s: &mut UdpSocket) {
    s.packets_sent = 0;
    s.packets_received = 0;
    s.bytes_sent = 0;
    s.bytes_received = 0;
    s.send_errors = 0;
    s.recv_errors = 0;
}

/// `UDPSocket *udp_socket_create(void)`: a non-blocking IPv4 UDP socket;
/// needs `network_initialize` first.
#[unsafe(no_mangle)]
pub extern "C" fn udp_socket_create() -> *mut UdpSocket {
    if !network_is_initialized() {
        clog!(ERROR, c"Network not initialized");
        return ptr::null_mut();
    }
    // SAFETY: calloc has no preconditions.
    let s: *mut UdpSocket = unsafe { libc::calloc(1, size_of::<UdpSocket>()) }.cast();
    if s.is_null() {
        clog!(ERROR, c"Failed to allocate UDP socket");
        return ptr::null_mut();
    }
    // SAFETY: socket(2) has no memory preconditions.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, libc::IPPROTO_UDP) };
    // SAFETY: allocated above and zeroed.
    unsafe { (*s).socket = fd };
    if fd == INVALID_SOCKET {
        clog!(ERROR, c"Failed to create UDP socket: %s", last_error());
        // SAFETY: allocated above.
        unsafe { libc::free(s.cast()) };
        return ptr::null_mut();
    }
    // SAFETY: the descriptor just made; the zeroed allocation above.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        let sock = &mut *s;
        sock.is_bound = false;
        sock.is_connected = false;
        sock.send_buffer_size = 0;
        sock.recv_buffer_size = 0;
        sock.local_address = zero_address();
        sock.remote_address = zero_address();
        reset_stats(sock);
    }
    clog!(DEBUG, c"Created UDP socket");
    s
}

/// `void udp_socket_destroy(UDPSocket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_destroy(socket: *mut UdpSocket) {
    if socket.is_null() {
        return;
    }
    // SAFETY: a socket from `udp_socket_create`.
    unsafe {
        if (*socket).socket != INVALID_SOCKET {
            libc::close((*socket).socket);
        }
        libc::free(socket.cast());
    }
    clog!(DEBUG, c"Destroyed UDP socket");
}

/// `bool udp_socket_bind(UDPSocket *, const char *address, u16 port)`:
/// `address` is "host:port"; `port` replaces its port.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_bind(
    socket: *mut UdpSocket,
    address: *const c_char,
    port: u16,
) -> bool {
    if socket.is_null() || address.is_null() {
        return false;
    }
    // SAFETY: a live socket and a C string.
    unsafe {
        let s = &mut *socket;
        if !udp_address_from_string(&mut s.local_address, address) {
            clog!(ERROR, c"Invalid bind address: %s", address);
            return false;
        }
        set_port(&mut s.local_address, port);
        s.local_address.addr.sin_family = libc::AF_INET as libc::sa_family_t;
        let result = libc::bind(
            s.socket,
            (&raw const s.local_address.addr).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        );
        if result == SOCKET_ERROR {
            clog!(
                ERROR,
                c"Failed to bind UDP socket to %s:%u: %s",
                address,
                c_uint::from(port),
                last_error()
            );
            return false;
        }
        s.is_bound = true;
        clog!(
            INFO,
            c"UDP socket bound to %s:%u",
            address,
            c_uint::from(port)
        );
    }
    true
}

/// `bool udp_socket_connect(UDPSocket *, const char *address, u16 port)`:
/// only records the default remote address.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_connect(
    socket: *mut UdpSocket,
    address: *const c_char,
    port: u16,
) -> bool {
    if socket.is_null() || address.is_null() {
        return false;
    }
    // SAFETY: a live socket and a C string.
    unsafe {
        let s = &mut *socket;
        if !udp_address_from_string(&mut s.remote_address, address) {
            clog!(ERROR, c"Invalid connect address: %s", address);
            return false;
        }
        set_port(&mut s.remote_address, port);
        s.remote_address.addr.sin_family = libc::AF_INET as libc::sa_family_t;
        s.is_connected = true;
        clog!(
            INFO,
            c"UDP socket set remote address to %s:%u",
            address,
            c_uint::from(port)
        );
    }
    true
}

/// `void udp_socket_disconnect(UDPSocket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_disconnect(socket: *mut UdpSocket) {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_mut() }) else {
        return;
    };
    s.remote_address = zero_address();
    s.is_connected = false;
    clog!(DEBUG, c"UDP socket disconnected");
}

/// `bool udp_socket_set_blocking(UDPSocket *, bool)`. Returns `fcntl`'s
/// result as a bool, as C does: true means it FAILED.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_set_blocking(socket: *mut UdpSocket, blocking: bool) -> bool {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_ref() }) else {
        return false;
    };
    // SAFETY: plain syscalls.
    unsafe {
        let flags = libc::fcntl(s.socket, libc::F_GETFL, 0);
        let flags = if blocking {
            flags & !libc::O_NONBLOCK
        } else {
            flags | libc::O_NONBLOCK
        };
        libc::fcntl(s.socket, libc::F_SETFL, flags) != 0
    }
}

/// `bool udp_socket_set_timeout(UDPSocket *, u32 timeout_ms)`: the receive
/// timeout.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_set_timeout(socket: *mut UdpSocket, timeout_ms: u32) -> bool {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_ref() }) else {
        return false;
    };
    let timeout = libc::timeval {
        tv_sec: (timeout_ms / 1000) as libc::time_t,
        tv_usec: ((timeout_ms % 1000) * 1000) as libc::suseconds_t,
    };
    // SAFETY: a timeval and its size.
    unsafe {
        libc::setsockopt(
            s.socket,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&raw const timeout).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        ) == 0
    }
}

/// `sendto` the C way: the result narrowed to `int`, counted, logged.
///
/// # Safety
/// `size` readable bytes at `data`.
unsafe fn send(
    s: &mut UdpSocket,
    to: &libc::sockaddr_in,
    data: *const c_void,
    size: u32,
) -> Option<c_int> {
    // SAFETY: the caller's buffer and a sockaddr_in.
    let bytes_sent = unsafe {
        libc::sendto(
            s.socket,
            data,
            size as usize,
            0,
            (to as *const libc::sockaddr_in).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    } as c_int;
    if bytes_sent == SOCKET_ERROR {
        return None;
    }
    s.packets_sent = s.packets_sent.wrapping_add(1);
    s.bytes_sent = s.bytes_sent.wrapping_add(bytes_sent as u32);
    Some(bytes_sent)
}

/// `bool udp_socket_send(UDPSocket *, const void *, u32)`: to the connected
/// remote address.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_send(
    socket: *mut UdpSocket,
    data: *const c_void,
    size: u32,
) -> bool {
    if socket.is_null() || data.is_null() || size == 0 {
        return false;
    }
    // SAFETY: a live socket.
    let s = unsafe { &mut *socket };
    if !s.is_connected {
        clog!(ERROR, c"UDP socket not connected");
        return false;
    }
    let to = s.remote_address.addr;
    // SAFETY: the caller's buffer.
    match unsafe { send(s, &to, data, size) } {
        None => {
            s.send_errors = s.send_errors.wrapping_add(1);
            clog!(ERROR, c"UDP send failed: %s", last_error());
            false
        }
        Some(n) => {
            clog!(DEBUG, c"UDP sent %u bytes", n as c_uint);
            true
        }
    }
}

/// `bool udp_socket_send_to(UDPSocket *, const NetworkAddress *, const void
/// *, u32)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_send_to(
    socket: *mut UdpSocket,
    address: *const NetworkAddress,
    data: *const c_void,
    size: u32,
) -> bool {
    if socket.is_null() || address.is_null() || data.is_null() || size == 0 {
        return false;
    }
    // SAFETY: a live socket and address; the caller's buffer.
    unsafe {
        let s = &mut *socket;
        let Some(n) = send(s, &(*address).addr, data, size) else {
            s.send_errors = s.send_errors.wrapping_add(1);
            clog!(ERROR, c"UDP send_to failed: %s", last_error());
            return false;
        };
        let mut text = [0 as c_char; 128];
        if udp_address_to_string(address, text.as_mut_ptr(), 128) {
            clog!(
                DEBUG,
                c"UDP sent %u bytes to %s",
                n as c_uint,
                text.as_ptr()
            );
        } else {
            clog!(DEBUG, c"UDP sent %u bytes", n as c_uint);
        }
    }
    true
}

/// The body of `udp_socket_receive` / `_receive_from`, which differ only in
/// the flags and the error text.
///
/// # Safety
/// Live pointers; `*size` writable bytes at `data`.
unsafe fn receive(
    socket: *mut UdpSocket,
    data: *mut c_void,
    size: *mut u32,
    from: *mut NetworkAddress,
    flags: c_int,
    failed: &CStr,
) -> bool {
    if socket.is_null() || data.is_null() || size.is_null() || from.is_null() {
        return false;
    }
    // SAFETY: the caller's contract.
    unsafe {
        let s = &mut *socket;
        let f = &mut *from;
        let mut addr_size = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        let n = libc::recvfrom(
            s.socket,
            data,
            *size as usize,
            flags,
            (&raw mut f.addr).cast(),
            &raw mut addr_size,
        ) as c_int;
        if n == SOCKET_ERROR {
            s.recv_errors = s.recv_errors.wrapping_add(1);
            let e = errno();
            if is_would_block(e) {
                return false;
            }
            clog!(ERROR, c"%s: %s", failed.as_ptr(), error_text(e).as_ptr());
            return false;
        }
        *size = n as u32;
        s.packets_received = s.packets_received.wrapping_add(1);
        s.bytes_received = s.bytes_received.wrapping_add(*size);
        f.addr.sin_family = libc::AF_INET as libc::sa_family_t;
        f.port = u16::from_be(f.addr.sin_port);
        inet_ntop(
            libc::AF_INET,
            (&raw const f.addr.sin_addr).cast(),
            f.address.as_mut_ptr(),
            64,
        );
        clog!(
            DEBUG,
            c"UDP received %u bytes from %s:%u",
            *size,
            f.address.as_ptr(),
            c_uint::from(f.port)
        );
    }
    true
}

/// `bool udp_socket_receive(UDPSocket *, void *, u32 *size, NetworkAddress
/// *from)`: `*size` is the buffer size in, the datagram size out.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_receive(
    socket: *mut UdpSocket,
    data: *mut c_void,
    size: *mut u32,
    from_address: *mut NetworkAddress,
) -> bool {
    // SAFETY: the caller's contract.
    unsafe { receive(socket, data, size, from_address, 0, c"UDP receive failed") }
}

/// `bool udp_socket_receive_from(...)`: the same with `MSG_WAITALL`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_receive_from(
    socket: *mut UdpSocket,
    data: *mut c_void,
    size: *mut u32,
    from_address: *mut NetworkAddress,
) -> bool {
    // SAFETY: the caller's contract.
    unsafe {
        receive(
            socket,
            data,
            size,
            from_address,
            libc::MSG_WAITALL,
            c"UDP receive_from failed",
        )
    }
}

/// `bool udp_address_from_string(NetworkAddress *, const char *)`:
/// "host:port", the host resolved with `gethostbyname`. On a resolver
/// failure the address is left zeroed with the family and port set, as in
/// C. A host of 256 characters or more overflows C's buffer (undefined
/// behaviour); here it is refused.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_address_from_string(
    address: *mut NetworkAddress,
    address_str: *const c_char,
) -> bool {
    if address.is_null() || address_str.is_null() {
        return false;
    }
    // SAFETY: a live address.
    let out = unsafe { &mut *address };
    *out = zero_address();
    // SAFETY: a C string.
    let text = unsafe { CStr::from_ptr(address_str) }.to_bytes();
    let Some(colon) = text.iter().position(|&b| b == b':') else {
        clog!(ERROR, c"Invalid address format: %s", address_str);
        return false;
    };
    if colon >= 256 {
        return false;
    }
    let mut host = [0 as c_char; 256];
    for (h, &b) in host.iter_mut().zip(&text[..colon]) {
        *h = b as c_char;
    }
    // SAFETY: the C string after the colon.
    let port = unsafe { libc::atoi(address_str.add(colon + 1)) } as u16;
    out.addr.sin_family = libc::AF_INET as libc::sa_family_t;
    out.addr.sin_port = port.to_be();
    // SAFETY: a NUL-terminated host.
    let entry = unsafe { gethostbyname(host.as_ptr()) };
    if entry.is_null() {
        clog!(ERROR, c"Failed to resolve host: %s", host.as_ptr());
        return false;
    }
    // SAFETY: the resolver's static result. macOS hands back an unaligned
    // address list, which C does not mind, so it is read unaligned.
    unsafe {
        let list = (&raw const (*entry).h_addr_list).read_unaligned();
        let first = list.read_unaligned();
        ptr::copy_nonoverlapping(
            first.cast::<u8>(),
            (&raw mut out.addr.sin_addr).cast::<u8>(),
            size_of::<libc::in_addr>(),
        );
    }
    // strncpy(address, host, 63): the rest is already zero.
    for (a, &h) in out.address[..63].iter_mut().zip(&host) {
        if h == 0 {
            break;
        }
        *a = h;
    }
    out.port = port;
    true
}

/// `bool udp_address_to_string(const NetworkAddress *, char *, u32)`:
/// "a.b.c.d:port".
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_address_to_string(
    address: *const NetworkAddress,
    buffer: *mut c_char,
    buffer_size: u32,
) -> bool {
    if address.is_null() || buffer.is_null() || buffer_size == 0 {
        return false;
    }
    // SAFETY: a live address.
    let a = unsafe { &*address };
    let mut host = [0 as c_char; 256];
    // SAFETY: a 4-byte address and a buffer of at least INET_ADDRSTRLEN.
    let ok = unsafe {
        inet_ntop(
            libc::AF_INET,
            (&raw const a.addr.sin_addr).cast(),
            host.as_mut_ptr(),
            INET_ADDRSTRLEN,
        )
    };
    if ok.is_null() {
        return false;
    }
    // SAFETY: `buffer_size` writable bytes at `buffer`.
    unsafe {
        libc::snprintf(
            buffer,
            buffer_size as usize,
            c"%s:%u".as_ptr(),
            host.as_ptr(),
            c_uint::from(a.port),
        );
    }
    true
}

/// `bool udp_address_equals(const NetworkAddress *, const NetworkAddress *)`:
/// same IPv4 address and port.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_address_equals(
    a: *const NetworkAddress,
    b: *const NetworkAddress,
) -> bool {
    // SAFETY: NULL or live addresses.
    match unsafe { (a.as_ref(), b.as_ref()) } {
        (Some(a), Some(b)) => {
            a.addr.sin_addr.s_addr == b.addr.sin_addr.s_addr && a.addr.sin_port == b.addr.sin_port
        }
        _ => false,
    }
}

/// `void udp_address_set_port(NetworkAddress *, u16)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_address_set_port(address: *mut NetworkAddress, port: u16) {
    // SAFETY: NULL or a live address.
    if let Some(a) = unsafe { address.as_mut() } {
        set_port(a, port);
    }
}

/// `void udp_socket_get_stats(const UDPSocket *, UDPStats *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_get_stats(socket: *const UdpSocket, stats: *mut UdpStats) {
    // SAFETY: NULL or live pointers.
    let (Some(s), Some(out)) = (unsafe { (socket.as_ref(), stats.as_mut()) }) else {
        return;
    };
    out.packets_sent = s.packets_sent;
    out.packets_received = s.packets_received;
    out.bytes_sent = s.bytes_sent;
    out.bytes_received = s.bytes_received;
    out.send_errors = s.send_errors;
    out.recv_errors = s.recv_errors;
    out.avg_latency_ms = if s.packets_received > 0 {
        (s.bytes_received as f32 / s.packets_received as f32) / 1024.0
    } else {
        0.0
    };
}

/// `void udp_socket_reset_stats(UDPSocket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn udp_socket_reset_stats(socket: *mut UdpSocket) {
    // SAFETY: NULL or a live socket.
    if let Some(s) = unsafe { socket.as_mut() } {
        reset_stats(s);
    }
}

/// `const char *udp_socket_get_last_error(void)`: text for `errno`.
#[unsafe(no_mangle)]
pub extern "C" fn udp_socket_get_last_error() -> *const c_char {
    last_error()
}

/// `bool udp_socket_would_block(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn udp_socket_would_block() -> bool {
    is_would_block(errno())
}
