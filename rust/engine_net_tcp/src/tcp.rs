//! Port of `src/engine/network/transport/tcp_socket.c` (unix branch).
//!
//! The structs keep the C layout (`include/network/transport/tcp_socket.h`)
//! and are allocated with `calloc`, so C code may read their fields.
//!
//! Parsing and formatting go through the same libc calls the C code makes
//! (`atoi`, `inet_pton`, `gethostbyname`, `inet_ntop`, `snprintf`), so the
//! results match it byte for byte, including `atoi`'s handling of signs,
//! leading blanks and trailing junk.

use crate::c::clog;
use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::mem::{size_of, zeroed};
use core::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// `typedef int socket_t` on unix.
pub type Socket = c_int;
/// `INVALID_SOCKET`.
pub const INVALID_SOCKET: Socket = -1;
/// `SOCKET_ERROR`.
const SOCKET_ERROR: c_int = -1;
/// `INET_ADDRSTRLEN`.
const INET_ADDRSTRLEN: libc::socklen_t = 16;

/// `TCPAddress`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TcpAddress {
    /// The host as text.
    pub address: [c_char; 64],
    /// The port, host byte order.
    pub port: u16,
    /// The socket address.
    pub addr: libc::sockaddr_in,
}

/// `TCPSocket`.
#[repr(C)]
pub struct TcpSocket {
    /// The file descriptor, or `INVALID_SOCKET`.
    pub socket: Socket,
    /// Set by bind, connect and accept.
    pub local_address: TcpAddress,
    /// Set by connect and accept.
    pub remote_address: TcpAddress,
    /// `is_bound`.
    pub is_bound: bool,
    /// `is_listening`.
    pub is_listening: bool,
    /// `is_connected`.
    pub is_connected: bool,
    /// `bytes_sent`.
    pub bytes_sent: u32,
    /// `bytes_received`.
    pub bytes_received: u32,
    /// `send_errors`.
    pub send_errors: u32,
    /// `recv_errors`.
    pub recv_errors: u32,
    /// `connections_accepted`.
    pub connections_accepted: u32,
    /// `connections_closed`.
    pub connections_closed: u32,
}

/// `TCPStats`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct TcpStats {
    /// `connections_accepted`.
    pub connections_accepted: u32,
    /// `connections_closed`.
    pub connections_closed: u32,
    /// `bytes_sent`.
    pub bytes_sent: u32,
    /// `bytes_received`.
    pub bytes_received: u32,
    /// `send_errors`.
    pub send_errors: u32,
    /// `recv_errors`.
    pub recv_errors: u32,
}

const _: () = {
    assert!(size_of::<libc::sockaddr_in>() == 16);
    assert!(size_of::<TcpAddress>() == 84);
    assert!(core::mem::offset_of!(TcpAddress, addr) == 68);
    assert!(size_of::<TcpSocket>() == 200);
    assert!(core::mem::offset_of!(TcpSocket, is_bound) == 172);
    assert!(core::mem::offset_of!(TcpSocket, bytes_sent) == 176);
    assert!(size_of::<TcpStats>() == 24);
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
    /// `<netdb.h>`; the C code's fallback resolver.
    fn gethostbyname(name: *const c_char) -> *mut HostEnt;
    /// `<arpa/inet.h>`.
    fn inet_pton(af: c_int, src: *const c_char, dst: *mut c_void) -> c_int;
    /// `<arpa/inet.h>`.
    fn inet_ntop(
        af: c_int,
        src: *const c_void,
        dst: *mut c_char,
        size: libc::socklen_t,
    ) -> *const c_char;
}

/// `g_tcp_network_initialized`: Winsock start-up state in C; on unix the
/// flag is all there is.
static INITIALIZED: AtomicBool = AtomicBool::new(false);
/// `g_tcp_socket_refcount`.
static REFCOUNT: AtomicU32 = AtomicU32::new(0);

fn network_initialize() -> bool {
    INITIALIZED.store(true, Ordering::Relaxed);
    true
}

fn network_shutdown() {
    INITIALIZED.store(false, Ordering::Relaxed);
}

fn errno() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// `tcp_socket_would_block` for a saved `errno`.
fn is_would_block(e: c_int) -> bool {
    e == libc::EAGAIN || e == libc::EWOULDBLOCK
}

/// `tcp_socket_get_last_error` for a saved `errno`.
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

fn zero_address() -> TcpAddress {
    // SAFETY: plain C data; all zeros is valid.
    unsafe { zeroed() }
}

/// `tcp_address_from_sockaddr`.
fn address_from_sockaddr(addr: &libc::sockaddr_in) -> TcpAddress {
    let mut out = zero_address();
    out.addr = *addr;
    out.port = u16::from_be(addr.sin_port);
    // SAFETY: a 4-byte address and a 64-byte output buffer.
    unsafe {
        inet_ntop(
            libc::AF_INET,
            (&raw const addr.sin_addr).cast(),
            out.address.as_mut_ptr(),
            64,
        );
    }
    out
}

/// `getsockname` into a `TcpAddress`, if it succeeds.
fn local_name(fd: Socket) -> Option<TcpAddress> {
    // SAFETY: plain C data.
    let mut local: libc::sockaddr_in = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
    // SAFETY: a sockaddr_in and its length.
    let r = unsafe { libc::getsockname(fd, (&raw mut local).cast(), &raw mut len) };
    (r == 0).then(|| address_from_sockaddr(&local))
}

/// A zeroed `TCPSocket` from `calloc`, so C code can free it too.
fn alloc_socket() -> *mut TcpSocket {
    // SAFETY: calloc has no preconditions.
    unsafe { libc::calloc(1, size_of::<TcpSocket>()) }.cast()
}

/// `TCPSocket *tcp_socket_create(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn tcp_socket_create() -> *mut TcpSocket {
    if !network_initialize() {
        clog!(ERROR, c"TCP network initialization failed");
        return ptr::null_mut();
    }
    let s = alloc_socket();
    if s.is_null() {
        clog!(ERROR, c"Failed to allocate TCP socket");
        return ptr::null_mut();
    }
    // SAFETY: socket(2) has no memory preconditions.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, libc::IPPROTO_TCP) };
    if fd == INVALID_SOCKET {
        clog!(ERROR, c"Failed to create TCP socket: %s", last_error());
        // SAFETY: allocated above.
        unsafe { libc::free(s.cast()) };
        return ptr::null_mut();
    }
    // SAFETY: allocated above and zeroed.
    unsafe { (*s).socket = fd };
    REFCOUNT.fetch_add(1, Ordering::Relaxed);
    s
}

/// `void tcp_socket_destroy(TCPSocket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_destroy(socket: *mut TcpSocket) {
    if socket.is_null() {
        return;
    }
    // SAFETY: a socket from create or accept.
    unsafe {
        if (*socket).socket != INVALID_SOCKET {
            libc::close((*socket).socket);
            (*socket).socket = INVALID_SOCKET;
        }
        libc::free(socket.cast());
    }
    let count = REFCOUNT.load(Ordering::Relaxed);
    if count > 0 {
        REFCOUNT.store(count - 1, Ordering::Relaxed);
        if count == 1 {
            network_shutdown();
        }
    }
}

/// `bool tcp_socket_bind(TCPSocket *, const char *address, u16 port)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_bind(
    socket: *mut TcpSocket,
    address: *const c_char,
    port: u16,
) -> bool {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_mut() }) else {
        return false;
    };
    // SAFETY: NULL or a C string.
    let bind_address = if !address.is_null() && unsafe { *address } != 0 {
        address
    } else {
        c"0.0.0.0".as_ptr()
    };
    // SAFETY: a C string.
    if !unsafe { tcp_address_from_string(&raw mut s.local_address, bind_address) } {
        return false;
    }
    set_port(&mut s.local_address, port);
    s.local_address.addr.sin_family = libc::AF_INET as libc::sa_family_t;
    // SAFETY: a sockaddr_in and its length.
    let result = unsafe {
        libc::bind(
            s.socket,
            (&raw const s.local_address.addr).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    };
    if result == SOCKET_ERROR {
        let e = errno();
        s.send_errors = s.send_errors.wrapping_add(1);
        clog!(
            ERROR,
            c"Failed to bind TCP socket to %s:%u: %s",
            bind_address,
            c_uint::from(port),
            error_text(e).as_ptr()
        );
        return false;
    }
    s.is_bound = true;
    clog!(
        INFO,
        c"TCP socket bound to %s:%u",
        bind_address,
        c_uint::from(port)
    );
    true
}

/// `bool tcp_socket_listen(TCPSocket *, u32 backlog)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_listen(socket: *mut TcpSocket, backlog: u32) -> bool {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_mut() }) else {
        return false;
    };
    if !s.is_bound {
        return false;
    }
    let backlog = if backlog > 0 {
        backlog as c_int
    } else {
        libc::SOMAXCONN
    };
    // SAFETY: listen(2) has no memory preconditions.
    if unsafe { libc::listen(s.socket, backlog) } == SOCKET_ERROR {
        clog!(ERROR, c"TCP listen failed: %s", last_error());
        return false;
    }
    s.is_listening = true;
    true
}

/// `TCPSocket *tcp_socket_accept(TCPSocket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_accept(socket: *mut TcpSocket) -> *mut TcpSocket {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_mut() }) else {
        return ptr::null_mut();
    };
    if !s.is_listening {
        return ptr::null_mut();
    }
    // SAFETY: plain C data.
    let mut client_addr: libc::sockaddr_in = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
    // SAFETY: a sockaddr_in and its length.
    let fd = unsafe { libc::accept(s.socket, (&raw mut client_addr).cast(), &raw mut len) };
    if fd == INVALID_SOCKET {
        let e = errno();
        if !is_would_block(e) {
            clog!(ERROR, c"TCP accept failed: %s", error_text(e).as_ptr());
            s.recv_errors = s.recv_errors.wrapping_add(1);
        }
        return ptr::null_mut();
    }
    let client = alloc_socket();
    if client.is_null() {
        // SAFETY: the descriptor accept returned.
        unsafe { libc::close(fd) };
        return ptr::null_mut();
    }
    // SAFETY: allocated above and zeroed.
    let c = unsafe { &mut *client };
    c.socket = fd;
    c.is_connected = true;
    c.remote_address = address_from_sockaddr(&client_addr);
    if let Some(local) = local_name(fd) {
        c.local_address = local;
        c.is_bound = true;
    }
    s.connections_accepted = s.connections_accepted.wrapping_add(1);
    REFCOUNT.fetch_add(1, Ordering::Relaxed);
    client
}

/// `bool tcp_socket_connect(TCPSocket *, const char *address, u16 port)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_connect(
    socket: *mut TcpSocket,
    address: *const c_char,
    port: u16,
) -> bool {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_mut() }) else {
        return false;
    };
    if address.is_null() {
        return false;
    }
    // SAFETY: a C string.
    if !unsafe { tcp_address_from_string(&raw mut s.remote_address, address) } {
        return false;
    }
    set_port(&mut s.remote_address, port);
    s.remote_address.addr.sin_family = libc::AF_INET as libc::sa_family_t;
    // SAFETY: a sockaddr_in and its length.
    let result = unsafe {
        libc::connect(
            s.socket,
            (&raw const s.remote_address.addr).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    };
    if result == SOCKET_ERROR {
        let e = errno();
        if !is_would_block(e) {
            clog!(ERROR, c"TCP connect failed: %s", error_text(e).as_ptr());
        }
        return false;
    }
    if let Some(local) = local_name(s.socket) {
        s.local_address = local;
        s.is_bound = true;
    }
    s.is_connected = true;
    true
}

/// `void tcp_socket_disconnect(TCPSocket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_disconnect(socket: *mut TcpSocket) {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_mut() }) else {
        return;
    };
    if s.socket == INVALID_SOCKET {
        return;
    }
    // SAFETY: the socket's own descriptor.
    unsafe {
        libc::shutdown(s.socket, libc::SHUT_RDWR);
        libc::close(s.socket);
    }
    s.socket = INVALID_SOCKET;
    s.is_connected = false;
    s.is_listening = false;
    s.connections_closed = s.connections_closed.wrapping_add(1);
}

/// `bool tcp_socket_set_blocking(TCPSocket *, bool)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_set_blocking(socket: *mut TcpSocket, blocking: bool) -> bool {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_ref() }) else {
        return false;
    };
    // SAFETY: fcntl(2) on the socket's descriptor.
    let flags = unsafe { libc::fcntl(s.socket, libc::F_GETFL, 0) };
    if flags < 0 {
        return false;
    }
    let flags = if blocking {
        flags & !libc::O_NONBLOCK
    } else {
        flags | libc::O_NONBLOCK
    };
    // SAFETY: as above.
    unsafe { libc::fcntl(s.socket, libc::F_SETFL, flags) == 0 }
}

/// `bool tcp_socket_set_timeout(TCPSocket *, u32 timeout_ms)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_set_timeout(socket: *mut TcpSocket, timeout_ms: u32) -> bool {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_ref() }) else {
        return false;
    };
    let timeout = libc::timeval {
        tv_sec: (timeout_ms / 1000) as libc::time_t,
        tv_usec: ((timeout_ms % 1000) * 1000) as libc::suseconds_t,
    };
    let set = |option| {
        // SAFETY: a timeval and its size.
        unsafe {
            libc::setsockopt(
                s.socket,
                libc::SOL_SOCKET,
                option,
                (&raw const timeout).cast(),
                size_of::<libc::timeval>() as libc::socklen_t,
            )
        }
    };
    if set(libc::SO_RCVTIMEO) != 0 {
        return false;
    }
    set(libc::SO_SNDTIMEO) == 0
}

/// `int tcp_socket_send(TCPSocket *, const void *data, u32 size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_send(
    socket: *mut TcpSocket,
    data: *const c_void,
    size: u32,
) -> c_int {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_mut() }) else {
        return -1;
    };
    if data.is_null() || size == 0 {
        return -1;
    }
    // SAFETY: `size` readable bytes at `data`.
    let sent = unsafe { libc::send(s.socket, data, size as usize, 0) } as c_int;
    if sent == SOCKET_ERROR {
        let e = errno();
        if is_would_block(e) {
            return 0;
        }
        s.send_errors = s.send_errors.wrapping_add(1);
        clog!(ERROR, c"TCP send failed: %s", error_text(e).as_ptr());
        return -1;
    }
    s.bytes_sent = s.bytes_sent.wrapping_add(sent as u32);
    sent
}

/// `int tcp_socket_receive(TCPSocket *, void *data, u32 size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_receive(
    socket: *mut TcpSocket,
    data: *mut c_void,
    size: u32,
) -> c_int {
    // SAFETY: NULL or a live socket.
    let Some(s) = (unsafe { socket.as_mut() }) else {
        return -1;
    };
    if data.is_null() || size == 0 {
        return -1;
    }
    // SAFETY: `size` writable bytes at `data`.
    let got = unsafe { libc::recv(s.socket, data, size as usize, 0) } as c_int;
    if got == 0 {
        s.is_connected = false;
        return 0;
    }
    if got == SOCKET_ERROR {
        let e = errno();
        if is_would_block(e) {
            return 0;
        }
        s.recv_errors = s.recv_errors.wrapping_add(1);
        clog!(ERROR, c"TCP receive failed: %s", error_text(e).as_ptr());
        return -1;
    }
    s.bytes_received = s.bytes_received.wrapping_add(got as u32);
    got
}

/// `bool tcp_address_from_string(TCPAddress *, const char *)`: "host:port".
/// On failure after the format check the address is left zeroed with the
/// family and port set, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_address_from_string(
    address: *mut TcpAddress,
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
    // SAFETY: a NUL-terminated host and a 4-byte output.
    let parsed = unsafe {
        inet_pton(
            libc::AF_INET,
            host.as_ptr(),
            (&raw mut out.addr.sin_addr).cast(),
        )
    };
    if parsed != 1 {
        // SAFETY: a NUL-terminated host.
        let entry = unsafe { gethostbyname(host.as_ptr()) };
        // SAFETY: NULL or the resolver's static result.
        // macOS hands back an unaligned address list, which C does not mind,
        // so everything here is read unaligned.
        let list = if entry.is_null() {
            ptr::null_mut()
        } else {
            // SAFETY: the resolver's static result.
            unsafe { (&raw const (*entry).h_addr_list).read_unaligned() }
        };
        let first = if list.is_null() {
            ptr::null_mut()
        } else {
            // SAFETY: a NULL-terminated list.
            unsafe { list.read_unaligned() }
        };
        if first.is_null() {
            clog!(ERROR, c"Failed to resolve host: %s", host.as_ptr());
            return false;
        }
        // SAFETY: an IPv4 address of 4 bytes.
        unsafe {
            ptr::copy_nonoverlapping(
                first.cast::<u8>(),
                (&raw mut out.addr.sin_addr).cast::<u8>(),
                size_of::<libc::in_addr>(),
            );
        }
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

/// `bool tcp_address_to_string(const TCPAddress *, char *buffer, u32 size)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_address_to_string(
    address: *const TcpAddress,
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

/// `bool tcp_address_equals(const TCPAddress *, const TCPAddress *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_address_equals(a: *const TcpAddress, b: *const TcpAddress) -> bool {
    // SAFETY: NULL or live addresses.
    match unsafe { (a.as_ref(), b.as_ref()) } {
        (Some(a), Some(b)) => {
            a.addr.sin_addr.s_addr == b.addr.sin_addr.s_addr && a.addr.sin_port == b.addr.sin_port
        }
        _ => false,
    }
}

fn set_port(address: &mut TcpAddress, port: u16) {
    address.port = port;
    address.addr.sin_port = port.to_be();
}

/// `void tcp_address_set_port(TCPAddress *, u16)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_address_set_port(address: *mut TcpAddress, port: u16) {
    // SAFETY: NULL or a live address.
    if let Some(a) = unsafe { address.as_mut() } {
        set_port(a, port);
    }
}

impl TcpSocket {
    /// The counters as `TCPStats`.
    pub fn stats(&self) -> TcpStats {
        TcpStats {
            connections_accepted: self.connections_accepted,
            connections_closed: self.connections_closed,
            bytes_sent: self.bytes_sent,
            bytes_received: self.bytes_received,
            send_errors: self.send_errors,
            recv_errors: self.recv_errors,
        }
    }
}

/// `void tcp_socket_get_stats(const TCPSocket *, TCPStats *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_get_stats(socket: *const TcpSocket, stats: *mut TcpStats) {
    // SAFETY: NULL or live pointers.
    if let (Some(s), Some(out)) = unsafe { (socket.as_ref(), stats.as_mut()) } {
        *out = s.stats();
    }
}

/// `void tcp_socket_reset_stats(TCPSocket *)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcp_socket_reset_stats(socket: *mut TcpSocket) {
    // SAFETY: NULL or a live socket.
    if let Some(s) = unsafe { socket.as_mut() } {
        s.bytes_sent = 0;
        s.bytes_received = 0;
        s.send_errors = 0;
        s.recv_errors = 0;
        s.connections_accepted = 0;
        s.connections_closed = 0;
    }
}

/// `const char *tcp_socket_get_last_error(void)`: text for `errno`.
#[unsafe(no_mangle)]
pub extern "C" fn tcp_socket_get_last_error() -> *const c_char {
    last_error()
}

/// `bool tcp_socket_would_block(void)`.
#[unsafe(no_mangle)]
pub extern "C" fn tcp_socket_would_block() -> bool {
    is_would_block(errno())
}

#[cfg(test)]
mod tests;
