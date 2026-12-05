//! Port of `src/engine/network/socket.c` (unix branch).
//!
//! `NetSocket` keeps the C layout and lives in `malloc`ed memory, as in C.
//! Every OS call is the one the C code makes, in the same order, so error
//! texts (`strerror(errno)`) and statistics match it.

use crate::c::clog;
use core::ffi::{c_char, c_int, c_void};
use core::mem::{size_of, zeroed};
use core::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
mod tests;

/// `NetAddressType` (a C enum).
pub type NetAddressType = c_int;
/// `NET_ADDR_IPV4`.
pub const NET_ADDR_IPV4: NetAddressType = 0;
/// `NET_ADDR_IPV6`.
pub const NET_ADDR_IPV6: NetAddressType = 1;

/// The address union of `NetAddress`: `host` / `ip4` alias the first four
/// bytes of `ip6`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union NetIp {
    /// IPv4 address, network byte order.
    pub ip4: u32,
    /// IPv6 address bytes.
    pub ip6: [u8; 16],
}

/// `NetAddress` (`network/network_types.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetAddress {
    /// `host` / `ip4` / `ip6`.
    pub ip: NetIp,
    /// Host byte order.
    pub port: u16,
    /// A `NetAddressType` value.
    pub r#type: u8,
}

/// `NetSocketStats`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct NetSocketStats {
    /// `bytes_sent`.
    pub bytes_sent: u64,
    /// `bytes_received`.
    pub bytes_received: u64,
    /// `packets_sent`.
    pub packets_sent: u64,
    /// `packets_received`.
    pub packets_received: u64,
    /// `send_errors`.
    pub send_errors: u32,
    /// `receive_errors`.
    pub receive_errors: u32,
}

/// `struct NetSocket` (private to socket.c; opaque in the header).
#[repr(C)]
pub struct NetSocket {
    /// The file descriptor.
    pub handle: c_int,
    /// The port asked for (0 for any).
    pub port: u16,
    /// `is_open`.
    pub is_open: bool,
    /// The type asked for; anything but `NET_ADDR_IPV6` is IPv4.
    pub r#type: NetAddressType,
    /// `stats`.
    pub stats: NetSocketStats,
}

const _: () = {
    assert!(size_of::<NetAddress>() == 20);
    assert!(size_of::<NetSocketStats>() == 40);
    assert!(size_of::<NetSocket>() == 56);
    assert!(core::mem::offset_of!(NetSocket, stats) == 16);
};

/// `socket_initialized`: Winsock start-up state in C; on unix the flag is
/// all there is (`cleanup_socket_system` is never called in C).
static INITIALIZED: AtomicBool = AtomicBool::new(false);

fn init_socket_system() -> bool {
    INITIALIZED.store(true, Ordering::Relaxed);
    true
}

fn errno() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// `const char *socket_get_error(void)`: `strerror(errno)`.
#[unsafe(no_mangle)]
pub extern "C" fn socket_get_error() -> *const c_char {
    // SAFETY: `strerror` accepts any value.
    unsafe { libc::strerror(errno()) }
}

/// Closes and frees a socket whose set-up failed.
///
/// # Safety
/// `sock` is a live socket from `malloc`.
unsafe fn discard(sock: *mut NetSocket, close: bool) {
    // SAFETY: the caller's contract.
    unsafe {
        if close {
            libc::close((*sock).handle);
        }
        libc::free(sock.cast());
    }
}

/// `socket_create_typed`: a non-blocking UDP socket bound to `port` on every
/// interface; IPv6 when `type` is `NET_ADDR_IPV6` (dual-stack), else IPv4.
#[unsafe(no_mangle)]
pub extern "C" fn socket_create_typed(port: u16, r#type: NetAddressType) -> *mut NetSocket {
    if !init_socket_system() {
        return ptr::null_mut();
    }
    // SAFETY: `malloc` has no preconditions.
    let sock: *mut NetSocket = unsafe { libc::malloc(size_of::<NetSocket>()) }.cast();
    if sock.is_null() {
        clog!(ERROR, c"Failed to allocate socket");
        return ptr::null_mut();
    }
    // SAFETY: a fresh allocation of the right size; all-zero is valid.
    unsafe { ptr::write_bytes(sock, 0, 1) };
    // SAFETY: as above.
    let s = unsafe { &mut *sock };

    let v6 = r#type == NET_ADDR_IPV6;
    let domain = if v6 { libc::AF_INET6 } else { libc::AF_INET };
    // SAFETY: plain syscall.
    s.handle = unsafe { libc::socket(domain, libc::SOCK_DGRAM, 0) };
    if s.handle < 0 {
        clog!(ERROR, c"Failed to create socket: %s", socket_get_error());
        // SAFETY: the allocation above; no descriptor to close.
        unsafe { discard(sock, false) };
        return ptr::null_mut();
    }

    // SAFETY: plain syscalls on the descriptor just made.
    let bound = unsafe {
        if v6 {
            let no: c_int = 0;
            libc::setsockopt(
                s.handle,
                libc::IPPROTO_IPV6,
                libc::IPV6_V6ONLY,
                (&raw const no).cast(),
                size_of::<c_int>() as libc::socklen_t,
            );
        }
        let flags = libc::fcntl(s.handle, libc::F_GETFL, 0);
        libc::fcntl(s.handle, libc::F_SETFL, flags | libc::O_NONBLOCK);

        if v6 {
            let mut addr: libc::sockaddr_in6 = zeroed();
            addr.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            addr.sin6_port = port.to_be();
            libc::bind(
                s.handle,
                (&raw const addr).cast(),
                size_of::<libc::sockaddr_in6>() as libc::socklen_t,
            )
        } else {
            let mut addr: libc::sockaddr_in = zeroed();
            addr.sin_family = libc::AF_INET as libc::sa_family_t;
            addr.sin_addr.s_addr = libc::INADDR_ANY;
            addr.sin_port = port.to_be();
            libc::bind(
                s.handle,
                (&raw const addr).cast(),
                size_of::<libc::sockaddr_in>() as libc::socklen_t,
            )
        }
    };
    if bound < 0 {
        clog!(
            ERROR,
            c"Failed to bind socket to port %d: %s",
            c_int::from(port),
            socket_get_error()
        );
        // SAFETY: the descriptor and allocation above.
        unsafe { discard(sock, true) };
        return ptr::null_mut();
    }

    s.port = port;
    s.is_open = true;
    s.r#type = r#type;
    let family = if v6 { c"IPv6" } else { c"IPv4" };
    clog!(
        INFO,
        c"Created UDP socket on port %d (%s)",
        c_int::from(port),
        family.as_ptr()
    );
    sock
}

/// `socket_create`: an IPv4 socket.
#[unsafe(no_mangle)]
pub extern "C" fn socket_create(port: u16) -> *mut NetSocket {
    socket_create_typed(port, NET_ADDR_IPV4)
}

/// `socket_close`: closes and frees an open socket.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn socket_close(sock: *mut NetSocket) {
    // SAFETY: a live socket when non-null.
    if sock.is_null() || !unsafe { (*sock).is_open } {
        return;
    }
    // SAFETY: a live socket from `socket_create_typed`.
    let port = unsafe {
        libc::close((*sock).handle);
        (*sock).is_open = false;
        let port = (*sock).port;
        libc::free(sock.cast());
        port
    };
    clog!(INFO, c"Closed socket on port %d", c_int::from(port));
}

/// `socket_send`: one datagram to `addr`; true only when all of it went.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn socket_send(
    sock: *mut NetSocket,
    addr: *const NetAddress,
    data: *const c_void,
    size: u32,
) -> bool {
    // SAFETY: a live socket when non-null.
    if sock.is_null()
        || !unsafe { (*sock).is_open }
        || addr.is_null()
        || data.is_null()
        || size == 0
    {
        return false;
    }
    // SAFETY: a live socket and address; `size` readable bytes at `data`.
    unsafe {
        let s = &mut *sock;
        let a = &*addr;
        // `int bytes_sent = sendto(...)`: the C code narrows to int.
        let bytes_sent = if a.r#type == NET_ADDR_IPV6 as u8 {
            let mut dest: libc::sockaddr_in6 = zeroed();
            dest.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            dest.sin6_port = a.port.to_be();
            dest.sin6_addr.s6_addr = a.ip.ip6;
            libc::sendto(
                s.handle,
                data,
                size as usize,
                0,
                (&raw const dest).cast(),
                size_of::<libc::sockaddr_in6>() as libc::socklen_t,
            ) as c_int
        } else {
            let mut dest: libc::sockaddr_in = zeroed();
            dest.sin_family = libc::AF_INET as libc::sa_family_t;
            dest.sin_port = a.port.to_be();
            dest.sin_addr.s_addr = a.ip.ip4;
            libc::sendto(
                s.handle,
                data,
                size as usize,
                0,
                (&raw const dest).cast(),
                size_of::<libc::sockaddr_in>() as libc::socklen_t,
            ) as c_int
        };

        if bytes_sent < 0 {
            s.stats.send_errors = s.stats.send_errors.wrapping_add(1);
            clog!(ERROR, c"Socket send failed: %s", socket_get_error());
            return false;
        }
        if bytes_sent as u32 == size {
            s.stats.packets_sent = s.stats.packets_sent.wrapping_add(1);
            s.stats.bytes_sent = s.stats.bytes_sent.wrapping_add(u64::from(size));
            return true;
        }
    }
    false
}

/// `socket_receive`: one waiting datagram into `buffer` (cut to
/// `buffer_size`), with its sender in `from`; 0 when none is waiting.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn socket_receive(
    sock: *mut NetSocket,
    from: *mut NetAddress,
    buffer: *mut c_void,
    buffer_size: u32,
) -> c_int {
    if sock.is_null()
        // SAFETY: a live socket.
        || !unsafe { (*sock).is_open }
        || from.is_null()
        || buffer.is_null()
        || buffer_size == 0
    {
        return 0;
    }
    // SAFETY: a live socket and address; `buffer_size` writable bytes.
    unsafe {
        let s = &mut *sock;
        let f = &mut *from;
        let bytes_received = if s.r#type == NET_ADDR_IPV6 {
            let mut sender: libc::sockaddr_in6 = zeroed();
            let mut len = size_of::<libc::sockaddr_in6>() as libc::socklen_t;
            let n = libc::recvfrom(
                s.handle,
                buffer,
                buffer_size as usize,
                0,
                (&raw mut sender).cast(),
                &raw mut len,
            ) as c_int;
            if n >= 0 {
                f.r#type = NET_ADDR_IPV6 as u8;
                f.port = u16::from_be(sender.sin6_port);
                f.ip.ip6 = sender.sin6_addr.s6_addr;
            }
            n
        } else {
            let mut sender: libc::sockaddr_in = zeroed();
            let mut len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
            let n = libc::recvfrom(
                s.handle,
                buffer,
                buffer_size as usize,
                0,
                (&raw mut sender).cast(),
                &raw mut len,
            ) as c_int;
            if n >= 0 {
                f.r#type = NET_ADDR_IPV4 as u8;
                f.port = u16::from_be(sender.sin_port);
                f.ip.ip4 = sender.sin_addr.s_addr;
            }
            n
        };

        if bytes_received < 0 {
            let e = errno();
            if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                return 0;
            }
            s.stats.receive_errors = s.stats.receive_errors.wrapping_add(1);
            clog!(ERROR, c"Socket receive failed: %s", socket_get_error());
            return 0;
        }
        s.stats.packets_received = s.stats.packets_received.wrapping_add(1);
        s.stats.bytes_received = s.stats.bytes_received.wrapping_add(bytes_received as u64);
        bytes_received
    }
}

/// `socket_get_stats`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn socket_get_stats(sock: *const NetSocket, stats: *mut NetSocketStats) {
    if !sock.is_null() && !stats.is_null() {
        // SAFETY: a live socket and a writable stats struct.
        unsafe { *stats = (*sock).stats };
    }
}
