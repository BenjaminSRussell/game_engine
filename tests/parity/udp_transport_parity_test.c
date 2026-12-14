/*
 * udp_transport_parity_test.c
 *
 * Runs the original C UDP transport sockets (src/engine/network/transport/
 * udp_socket.c) and the Rust port (libengine_rs, rust/engine_net_udp) side
 * by side: address parsing and formatting on random "host:port" text (hosts
 * that resolve without DNS: dotted numbers, short forms, localhost), and the
 * same random socket operation sequences over loopback on each side: network
 * init and shutdown, create, bind (free, busy and bad addresses), connect,
 * send, send_to (to good and bad families), receive and receive_from into
 * buffers of every size, blocking mode, timeouts, stats, destroy.
 *
 * Each side has its own sockets, so their ports differ: ports are compared,
 * and masked in log text, as "the n-th port recorded", recorded in lockstep.
 * Before a receive that should find a datagram, the driver polls both
 * sides, so loopback timing can't differ. After every call it compares the
 * return value, every socket field, received bytes and senders, the error
 * text and would-block state, and every log line.
 */

#include "include/network/transport/udp_socket.h"
#include "loopback_barrier.h"

#include <errno.h>
#include <poll.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <unistd.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
bool c_ref_network_initialize(void);
void c_ref_network_shutdown(void);
bool c_ref_network_is_initialized(void);
UDPSocket *c_ref_udp_socket_create(void);
void c_ref_udp_socket_destroy(UDPSocket *socket);
bool c_ref_udp_socket_bind(UDPSocket *socket, const char *address, u16 port);
bool c_ref_udp_socket_connect(UDPSocket *socket, const char *address,
                              u16 port);
void c_ref_udp_socket_disconnect(UDPSocket *socket);
bool c_ref_udp_socket_set_blocking(UDPSocket *socket, bool blocking);
bool c_ref_udp_socket_set_timeout(UDPSocket *socket, u32 timeout_ms);
bool c_ref_udp_socket_send(UDPSocket *socket, const void *data, u32 size);
bool c_ref_udp_socket_send_to(UDPSocket *socket, const NetworkAddress *address,
                              const void *data, u32 size);
bool c_ref_udp_socket_receive(UDPSocket *socket, void *data, u32 *size,
                              NetworkAddress *from_address);
bool c_ref_udp_socket_receive_from(UDPSocket *socket, void *data, u32 *size,
                                   NetworkAddress *from_address);
bool c_ref_udp_address_from_string(NetworkAddress *address,
                                   const char *address_str);
bool c_ref_udp_address_to_string(const NetworkAddress *address, char *buffer,
                                 u32 buffer_size);
bool c_ref_udp_address_equals(const NetworkAddress *a,
                              const NetworkAddress *b);
void c_ref_udp_address_set_port(NetworkAddress *address, u16 port);
void c_ref_udp_socket_get_stats(const UDPSocket *socket, UDPStats *stats);
void c_ref_udp_socket_reset_stats(UDPSocket *socket);
const char *c_ref_udp_socket_get_last_error(void);
bool c_ref_udp_socket_would_block(void);

/* ---- comparison bookkeeping ---- */
static uint32_t g_rng = 1;
static unsigned long g_checks, g_fail;
static uint32_t g_seed, g_step;
static const char *g_op = "";

static uint32_t rnd(void) {
  uint32_t x = g_rng;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return g_rng = x;
}

static uint32_t below(uint32_t n) { return n ? rnd() % n : 0; }

static void report(const char *what, unsigned long long c,
                   unsigned long long r) {
  g_fail++;
  if (g_fail <= 30)
    fprintf(stderr, "MISMATCH seed %u step %u (%s) %s: C %llu, Rust %llu\n",
            g_seed, g_step, g_op, what, c, r);
}

static void same_u64(unsigned long long c, unsigned long long r,
                     const char *what) {
  g_checks++;
  if (c != r)
    report(what, c, r);
}

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *what) {
  g_checks++;
  if (n && memcmp(c, r, n) != 0)
    report(what, 0, 1);
}

static void same_text(const char *c, const char *r, const char *what) {
  g_checks++;
  if (strcmp(c, r) != 0) {
    report(what, 0, 1);
    if (g_fail <= 30)
      fprintf(stderr, "  C: \"%s\"\n  Rust: \"%s\"\n", c, r);
  }
}

/* ---- the shared logger ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;
typedef struct {
  uint64_t hash;
  uint32_t lines;
  char first[256];
} LogRecord;
static LogRecord g_log[2];

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const uint8_t *b = p;
  for (size_t i = 0; i < n; i++)
    h = (h ^ b[i]) * 1099511628211ull;
  return h;
}

/* Every port each side's sockets have had, recorded in lockstep, so
 * a port stays comparable after the socket that owned it is gone. */
#define MAX_PORTS 4096
static unsigned g_port_log[2][MAX_PORTS];
static unsigned g_port_count;

static void remember_ports(unsigned c, unsigned r) {
  if (c && r && g_port_count < MAX_PORTS) {
    g_port_log[0][g_port_count] = c;
    g_port_log[1][g_port_count] = r;
    g_port_count++;
  }
}

static unsigned map_port(int side, unsigned p) {
  if (!p)
    return 0;
  for (unsigned i = g_port_count; i-- > 0;)
    if (g_port_log[side][i] == p)
      return 1000000 + i;
  return p;
}

/* Replaces ":<port>" for this side's server and client ports. */
static void mask_ports(char *text, size_t cap) {
  char out[600];
  size_t o = 0;
  for (size_t i = 0; text[i] && o + 4 < sizeof out;) {
    if (text[i] == ':' && text[i + 1] >= '0' && text[i + 1] <= '9') {
      char *end;
      unsigned long v = strtoul(text + i + 1, &end, 10);
      out[o++] = ':';
      unsigned mapped = map_port(g_side, (unsigned)v);
      if (v && mapped != v) {
        o += (size_t)snprintf(out + o, sizeof out - o, "P%u", mapped - 1000000);
      } else {
        size_t n = (size_t)(end - (text + i + 1));
        if (o + n + 4 >= sizeof out)
          break;
        memcpy(out + o, text + i + 1, n);
        o += n;
      }
      i = (size_t)(end - text);
    } else {
      out[o++] = text[i++];
    }
  }
  out[o] = '\0';
  snprintf(text, cap, "%s", out);
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  int saved = errno;
  char text[600];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  mask_ports(text, sizeof text);
  LogRecord *rec = &g_log[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->hash = fnv(rec->hash, fields, sizeof fields);
  rec->hash = fnv(rec->hash, text, strlen(text) + 1);
  if (rec->lines++ == 0)
    snprintf(rec->first, sizeof rec->first, "%s", text);
  errno = saved;
}

/* After a call: what udp_socket_get_last_error / would_block say now. */
static const char *g_err_text[2];
static bool g_would_block[2];

static void settle_kernel(void);

#define BOTH(CALL_C, CALL_R)                                                   \
  do {                                                                         \
    settle_kernel();                                                           \
    memset(g_log, 0, sizeof g_log);                                            \
    g_side = SIDE_C;                                                           \
    errno = 0;                                                                 \
    CALL_C;                                                                    \
    g_err_text[0] = c_ref_udp_socket_get_last_error();                         \
    g_would_block[0] = c_ref_udp_socket_would_block();                         \
    g_side = SIDE_RUST;                                                        \
    errno = 0;                                                                 \
    CALL_R;                                                                    \
    g_err_text[1] = udp_socket_get_last_error();                               \
    g_would_block[1] = udp_socket_would_block();                               \
    g_side = SIDE_C;                                                           \
    compare_after_call();                                                      \
  } while (0)

/* Set around calls that return nothing: errno after them depends on what
 * the kernel has seen of the peer yet (shutdown on a reset connection), not
 * on the code. */
static bool g_skip_errno;

static void compare_after_call(void) {
  if (!g_skip_errno) {
    same_text(g_err_text[0], g_err_text[1], "last error text");
    same_u64(g_would_block[0], g_would_block[1], "would block");
  }
  same_u64(g_log[0].lines, g_log[1].lines, "log lines");
  g_checks++;
  if (g_log[0].hash != g_log[1].hash) {
    report("log text", g_log[0].hash, g_log[1].hash);
    if (g_fail <= 30)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_log[0].first, g_log[1].first);
  }
}

/* ---- part 1: address helpers ---- */
static const char *const k_hosts[] = {
    "127.0.0.1", "10.1.2.3",  "255.255.255.255", "0.0.0.0",
    "localhost", "127.1",     "1.2.3",           "192.168.000.001"};
static const char *const k_ports[] = {
    "80",   "8080", " 42", "-1",    "70000", "",       "abc",
    "+9x",  "0",    "65535", "65536", "  -70000", "99999999999999999999",
    "\t7",  "007",  "1e3"};

static void same_address(const NetworkAddress *c, const NetworkAddress *r,
                         const char *what) {
  same_bytes(c->address, r->address, sizeof c->address, what);
  same_u64(map_port(0, c->port), map_port(1, r->port), what);
  same_u64(c->addr.sin_family, r->addr.sin_family, what);
  same_u64(map_port(0, ntohs(c->addr.sin_port)),
           map_port(1, ntohs(r->addr.sin_port)), what);
  same_u64(c->addr.sin_addr.s_addr, r->addr.sin_addr.s_addr, what);
  same_bytes(c->addr.sin_zero, r->addr.sin_zero, sizeof c->addr.sin_zero,
             what);
}

static void address_step(void) {
  char spec[400];
  uint32_t kind = below(10);
  if (kind == 0) {
    /* A host of 250..255 characters (longer is undefined behaviour in C). */
    size_t n = 250 + below(6);
    memset(spec, '1', n);
    snprintf(spec + n, sizeof spec - n, ":%s", k_ports[below(16)]);
  } else if (kind == 1) {
    snprintf(spec, sizeof spec, "%s", k_hosts[below(8)]); /* no colon */
  } else {
    snprintf(spec, sizeof spec, "%s:%s", k_hosts[below(8)],
             k_ports[below(16)]);
    if (below(8) == 0)
      strcat(spec, ":5"); /* a second colon goes to atoi */
  }

  NetworkAddress ac, ar;
  memset(&ac, 0x5A, sizeof ac);
  memset(&ar, 0x5A, sizeof ar);
  bool null_out = below(40) == 0, null_in = below(40) == 0;
  bool bc, br;
  g_op = "from_string";
  BOTH(bc = c_ref_udp_address_from_string(null_out ? NULL : &ac,
                                          null_in ? NULL : spec),
       br = udp_address_from_string(null_out ? NULL : &ar,
                                    null_in ? NULL : spec));
  same_u64(bc, br, "from_string result");
  same_address(&ac, &ar, "parsed address");

  g_op = "to_string";
  char oc[40], orr[40];
  memset(oc, 0x5A, sizeof oc);
  memset(orr, 0x5A, sizeof orr);
  u32 size = below(4) == 0 ? below(4) : below(sizeof oc + 1);
  bool null_buf = below(40) == 0;
  BOTH(bc = c_ref_udp_address_to_string(&ac, null_buf ? NULL : oc, size),
       br = udp_address_to_string(&ar, null_buf ? NULL : orr, size));
  same_u64(bc, br, "to_string result");
  same_bytes(oc, orr, sizeof oc, "formatted text");

  g_op = "set_port/equals";
  NetworkAddress bc2 = ac, br2 = ar;
  u16 port = (u16)(below(2) ? rnd() : 80);
  BOTH(c_ref_udp_address_set_port(&bc2, port),
       udp_address_set_port(&br2, port));
  same_address(&bc2, &br2, "set_port");
  bool ec, er;
  BOTH(ec = c_ref_udp_address_equals(&ac, &bc2),
       er = udp_address_equals(&ar, &br2));
  same_u64(ec, er, "equals");
  BOTH(ec = c_ref_udp_address_equals(NULL, &bc2),
       er = udp_address_equals(NULL, &br2));
  same_u64(ec, er, "equals NULL");
}


/* ---- part 2: sockets ---- */
#define NS 4
static UDPSocket *g_s[2][NS];

/* Before every compared call: wait until loopback has processed what both
 * sides sent (loopback_barrier.h), then discard any pending socket error on
 * every socket of both sides.
 *
 * Neither port calls connect() on its socket (udp_socket_connect only
 * stores the address send() uses), and macOS and Linux report a datagram's
 * port-unreachable error only to sockets connected in the kernel. Except
 * that macOS now and then reports one to an unconnected socket that its
 * first sendto bound to a port: in a standalone test of 20000 pairs of such
 * sockets sending to a closed loopback port, 39 sockets got ECONNREFUSED on
 * their next call and the rest got nothing, at random (sockets bound with
 * bind() never got one). So one side would report "Connection refused" and
 * the other would not. Discarding makes both behave as the kernel almost
 * always does; no error either port causes itself is pending between calls.
 * Leaves errno as it found it. */
static void settle_kernel(void) {
  loopback_barrier();
  int saved = errno;
  for (int side = 0; side < 2; side++)
    for (int i = 0; i < NS; i++)
      if (g_s[side][i]) {
        int err;
        socklen_t len = sizeof err;
        getsockopt(g_s[side][i]->socket, SOL_SOCKET, SO_ERROR, &err, &len);
      }
  errno = saved;
}
static unsigned g_bound[2][NS]; /* the port the system gave each socket */
static bool g_blocking[NS];     /* same on both sides */
static uint32_t g_pending[NS];  /* datagrams queued, same on both sides */
static unsigned g_blocker_port;

static unsigned port_of_fd(int fd) {
  struct sockaddr_in addr;
  socklen_t len = sizeof addr;
  memset(&addr, 0, sizeof addr);
  if (getsockname(fd, (struct sockaddr *)&addr, &len) != 0)
    return 0;
  return ntohs(addr.sin_port);
}

/* Learns the ports a bind or a first send gave the sockets. */
static void learn_ports(int i) {
  if (!g_s[0][i] || !g_s[1][i])
    return;
  unsigned c = port_of_fd(g_s[0][i]->socket);
  unsigned r = port_of_fd(g_s[1][i]->socket);
  if (c != g_bound[0][i] || r != g_bound[1][i]) {
    g_bound[0][i] = c;
    g_bound[1][i] = r;
    remember_ports(c, r);
  }
}

static void compare_sockets(void) {
  for (int i = 0; i < NS; i++) {
    same_u64(g_s[0][i] != NULL, g_s[1][i] != NULL, "socket exists");
    if (!g_s[0][i] || !g_s[1][i])
      continue;
    UDPSocket *c = g_s[0][i], *r = g_s[1][i];
    same_address(&c->local_address, &r->local_address, "local address");
    same_address(&c->remote_address, &r->remote_address, "remote address");
    same_u64(c->is_bound, r->is_bound, "is_bound");
    same_u64(c->is_connected, r->is_connected, "is_connected");
    same_u64(c->packets_sent, r->packets_sent, "packets_sent");
    same_u64(c->packets_received, r->packets_received, "packets_received");
    same_u64(c->bytes_sent, r->bytes_sent, "bytes_sent");
    same_u64(c->bytes_received, r->bytes_received, "bytes_received");
    same_u64(c->send_errors, r->send_errors, "send_errors");
    same_u64(c->recv_errors, r->recv_errors, "recv_errors");
    same_u64(c->send_buffer_size, r->send_buffer_size, "send_buffer_size");
    same_u64(c->recv_buffer_size, r->recv_buffer_size, "recv_buffer_size");
  }
}

static void destroy_slot(int i) {
  g_op = "destroy";
  g_skip_errno = true;
  BOTH(c_ref_udp_socket_destroy(g_s[0][i]), udp_socket_destroy(g_s[1][i]));
  g_skip_errno = false;
  g_s[0][i] = g_s[1][i] = NULL;
  g_bound[0][i] = g_bound[1][i] = 0;
  g_pending[i] = 0;
  g_blocking[i] = false;
}

/* "host:port" for one side: the loopback port of a slot, or other text. */
static void endpoint(char *out, size_t cap, int side, int kind, int target) {
  switch (kind) {
  case 0:
    snprintf(out, cap, "127.0.0.1:%u", g_bound[side][target]);
    break;
  case 1:
    snprintf(out, cap, "127.0.0.1:%u", g_blocker_port); /* busy */
    break;
  case 2:
    snprintf(out, cap, "127.0.0.2:0"); /* loopback, but not 127.0.0.1 */
    break;
  case 3:
    snprintf(out, cap, "0.0.0.0:0");
    break;
  case 4:
    snprintf(out, cap, "localhost");  /* no colon */
    break;
  default:
    snprintf(out, cap, "127.0.0.1:0");
  }
}

static uint8_t g_data[70000];

static int queued_bytes(int fd) {
  int n = 0;
  ioctl(fd, FIONREAD, &n);
  return n;
}

/* macOS can finish loopback delivery after sendto returns, so datagrams
 * from different senders could land in a different order on each side:
 * wait until the target's queue has grown (Linux delivers before sendto
 * returns). */
static void await_delivery(int fd, int before, int max_ms) {
#ifdef __APPLE__
  for (int t = 0; t < max_ms && queued_bytes(fd) <= before; t++)
    usleep(1000);
#else
  (void)fd;
  (void)before;
  (void)max_ms;
#endif
}
static uint8_t g_got[2][70000];

static void send_step(bool to_address) {
  int from = (int)below(NS), to = (int)below(NS);
  if (!g_s[0][from] || !g_s[1][from])
    return;
  uint32_t size;
  switch (below(16)) {
  case 0:
    size = 0;
    break;
  case 1:
    size = 60000 + below(10000); /* some too big for UDP */
    break;
  default:
    size = 1 + below(1400);
  }
  if (g_pending[to] >= 12)
    size = 0;
  for (uint32_t i = 0; i < size; i++)
    g_data[i] = (uint8_t)rnd();
  bool null_data = below(25) == 0;
  bool sc = false, sr = false;
  int g_before[2] = {0, 0};
  bool target_open = g_s[0][to] && g_bound[0][to] && g_s[1][to];
  bool delivers;
  if (to_address) {
    NetworkAddress ac, ar;
    memset(&ac, 0, sizeof ac);
    ac.addr.sin_family = below(10) ? AF_INET : (sa_family_t)below(40);
    /* Loopback only: never a packet off this machine. */
    ac.addr.sin_addr.s_addr =
        htonl(below(10) ? 0x7f000001u : 0x7f000000u | below(256));
    snprintf(ac.address, sizeof ac.address, "127.0.0.1");
    ar = ac;
    unsigned pc = target_open ? g_bound[0][to] : 9, pr = target_open ? g_bound[1][to] : 9;
    ac.port = (u16)pc;
    ar.port = (u16)pr;
    ac.addr.sin_port = htons((u16)pc);
    ar.addr.sin_port = htons((u16)pr);
    delivers = target_open && ac.addr.sin_family == AF_INET &&
               ac.addr.sin_addr.s_addr == htonl(0x7f000001u);
    if (g_s[0][to] && g_s[1][to]) {
      g_before[0] = queued_bytes(g_s[0][to]->socket);
      g_before[1] = queued_bytes(g_s[1][to]->socket);
    }
    bool null_address = below(30) == 0;
    if (null_address)
      delivers = false;
    g_op = "send_to";
    BOTH(sc = c_ref_udp_socket_send_to(g_s[0][from], null_address ? NULL : &ac,
                                       null_data ? NULL : g_data, size),
         sr = udp_socket_send_to(g_s[1][from], null_address ? NULL : &ar,
                                 null_data ? NULL : g_data, size));
  } else {
    /* Where connect pointed it: delivered if that is an open socket. */
    UDPSocket *c = g_s[0][from];
    delivers = false;
    for (int t = 0; t < NS; t++)
      if (c->is_connected && g_s[0][t] && g_bound[0][t] &&
          map_port(0, c->remote_address.port) ==
              map_port(0, g_bound[0][t]) &&
          c->remote_address.addr.sin_addr.s_addr == htonl(0x7f000001u)) {
        delivers = true;
        to = t;
      }
    if (g_s[0][to] && g_s[1][to]) {
      g_before[0] = queued_bytes(g_s[0][to]->socket);
      g_before[1] = queued_bytes(g_s[1][to]->socket);
    }
    g_op = "send";
    BOTH(sc = c_ref_udp_socket_send(g_s[0][from], null_data ? NULL : g_data,
                                    size),
         sr = udp_socket_send(g_s[1][from], null_data ? NULL : g_data, size));
  }
  same_u64(sc, sr, "send result");
  if (sc && sr && to >= 0 && g_s[0][to] && g_s[1][to])
    for (int side = 0; side < 2; side++)
      await_delivery(g_s[side][to]->socket, g_before[side],
                     delivers ? 1000 : 20);
  learn_ports(from);
  if (sc && sr && delivers)
    g_pending[to]++;
}

static bool readable(int side, int i, int timeout_ms) {
  struct pollfd p = {g_s[side][i]->socket, POLLIN, 0};
  return poll(&p, 1, timeout_ms) > 0;
}

/* Waits until both sides agree on whether a datagram is waiting. */
static void settle(int at) {
  bool ready[2];
  for (int side = 0; side < 2; side++)
    ready[side] = readable(side, at, g_pending[at] ? 1000 : 0);
  for (int side = 0; side < 2; side++)
    if (!ready[side] && ready[!side])
      readable(side, at, 1000);
}

static void receive_at(int at, bool drain) {
  if (!g_s[0][at] || !g_s[1][at])
    return;
  /* A blocking socket with nothing queued would wait forever. */
  settle(at);
  bool waiting = readable(0, at, 0) && readable(1, at, 0);
  if (g_blocking[at] && !waiting)
    return;
  u32 size;
  switch (drain ? 1 : below(6)) {
  case 0:
    size = below(3); /* 0 takes the datagram and keeps none of it */
    break;
  case 1:
    size = sizeof g_got[0];
    break;
  default:
    size = 1 + below(1500);
  }
  bool wait_all = !drain && below(3) == 0;
  uint32_t null_arg = drain ? 40 : below(40);
  NetworkAddress fc, fr;
  memset(&fc, 0x5A, sizeof fc);
  memset(&fr, 0x5A, sizeof fr);
  u32 sc = size, sr = size;
  bool bc = false, br = false;
  g_op = drain ? "drain" : wait_all ? "receive_from" : "receive";
  if (wait_all)
    BOTH(bc = c_ref_udp_socket_receive_from(
             null_arg == 0 ? NULL : g_s[0][at], null_arg == 1 ? NULL : g_got[0],
             null_arg == 2 ? NULL : &sc, null_arg == 3 ? NULL : &fc),
         br = udp_socket_receive_from(
             null_arg == 0 ? NULL : g_s[1][at], null_arg == 1 ? NULL : g_got[1],
             null_arg == 2 ? NULL : &sr, null_arg == 3 ? NULL : &fr));
  else
    BOTH(bc = c_ref_udp_socket_receive(
             null_arg == 0 ? NULL : g_s[0][at], null_arg == 1 ? NULL : g_got[0],
             null_arg == 2 ? NULL : &sc, null_arg == 3 ? NULL : &fc),
         br = udp_socket_receive(
             null_arg == 0 ? NULL : g_s[1][at], null_arg == 1 ? NULL : g_got[1],
             null_arg == 2 ? NULL : &sr, null_arg == 3 ? NULL : &fr));
  same_u64(bc, br, "receive result");
  same_u64(sc, sr, "received size");
  if (bc && br) {
    same_bytes(g_got[0], g_got[1], sc < sr ? sc : sr, "received bytes");
    same_address(&fc, &fr, "sender");
    if (g_pending[at])
      g_pending[at]--;
  } else if (null_arg > 3 && !bc && !br) {
    g_pending[at] = 0; /* nothing came after all: both sides agree */
  }
}

/* Receives everything still queued anywhere, so no queued datagram names a
 * port that destroying a socket frees for reuse. */
static void drain_all(void) {
  for (int j = 0; j < NS; j++)
    for (int guard = 0;
         guard < 64 && g_s[0][j] && g_s[1][j] && !g_blocking[j] &&
         (g_pending[j] || readable(0, j, 0) || readable(1, j, 0));
         guard++)
      receive_at(j, true);
}

static void socket_step(void) {
  int i = (int)below(NS);
  char ec[64], er[64];
  bool bc = false, br = false;
  switch (below(22)) {
  case 0:
    g_op = "network_initialize";
    BOTH(bc = c_ref_network_initialize(), br = network_initialize());
    same_u64(bc, br, "initialize");
    break;
  case 1:
    if (below(3))
      break;
    g_op = "network_shutdown";
    g_skip_errno = true;
    BOTH(c_ref_network_shutdown(), network_shutdown());
    g_skip_errno = false;
    BOTH(bc = c_ref_network_is_initialized(), br = network_is_initialized());
    same_u64(bc, br, "is_initialized");
    break;
  case 2:
  case 3: {
    if (g_s[0][i] || g_s[1][i])
      break;
    UDPSocket *c = NULL, *r = NULL;
    g_op = "create";
    BOTH(c = c_ref_udp_socket_create(), r = udp_socket_create());
    same_u64(c != NULL, r != NULL, "created");
    g_s[0][i] = c;
    g_s[1][i] = r;
    g_bound[0][i] = g_bound[1][i] = 0;
    g_pending[i] = 0;
    g_blocking[i] = false;
    break;
  }
  case 4:
    if (below(8) == 0) {
      g_op = "destroy NULL";
      g_skip_errno = true;
      BOTH(c_ref_udp_socket_destroy(NULL), udp_socket_destroy(NULL));
      g_skip_errno = false;
    } else if (g_s[0][i] || g_s[1][i]) {
      drain_all();
      destroy_slot(i);
    }
    break;
  case 5:
  case 6: {
    if (!g_s[0][i] || !g_s[1][i])
      break;
    int kind = below(3) ? 5 : (int)below(5);
    if (kind == 0)
      kind = 5;
    endpoint(ec, sizeof ec, 0, kind, i);
    endpoint(er, sizeof er, 1, kind, i);
    u16 port = kind == 1 ? (u16)g_blocker_port : 0;
    g_op = "bind";
    g_skip_errno = true; /* the resolver may leave errno behind */
    BOTH(bc = c_ref_udp_socket_bind(g_s[0][i], ec, port),
         br = udp_socket_bind(g_s[1][i], er, port));
    g_skip_errno = false;
    same_u64(bc, br, "bind");
    learn_ports(i);
    break;
  }
  case 7: {
    if (!g_s[0][i] || !g_s[1][i])
      break;
    int target = (int)below(NS);
    int kind = (g_s[0][target] && g_bound[0][target] && below(4))
                   ? 0
                   : 2 + (int)below(4);
    endpoint(ec, sizeof ec, 0, kind, target);
    endpoint(er, sizeof er, 1, kind, target);
    bool same_port = below(5) != 0;
    u16 pc = kind == 0 && same_port ? (u16)g_bound[0][target] : 9;
    u16 pr = kind == 0 && same_port ? (u16)g_bound[1][target] : 9;
    g_op = "connect";
    g_skip_errno = true;
    BOTH(bc = c_ref_udp_socket_connect(g_s[0][i], ec, pc),
         br = udp_socket_connect(g_s[1][i], er, pr));
    g_skip_errno = false;
    same_u64(bc, br, "connect");
    break;
  }
  case 8:
    if (!g_s[0][i] || !g_s[1][i])
      break;
    g_op = "disconnect";
    g_skip_errno = true;
    BOTH(c_ref_udp_socket_disconnect(g_s[0][i]),
         udp_socket_disconnect(g_s[1][i]));
    g_skip_errno = false;
    break;
  case 9:
  case 10:
  case 11:
    send_step(false);
    break;
  case 12:
  case 13:
  case 14:
    send_step(true);
    break;
  case 15:
  case 16:
  case 17:
  case 18:
    receive_at(i, false);
    break;
  case 19: {
    if (!g_s[0][i] || !g_s[1][i])
      break;
    bool blocking = below(3) == 0;
    g_op = "set_blocking";
    BOTH(bc = c_ref_udp_socket_set_blocking(g_s[0][i], blocking),
         br = udp_socket_set_blocking(g_s[1][i], blocking));
    same_u64(bc, br, "set_blocking");
    g_blocking[i] = blocking;
    u32 ms = below(4) ? below(3000) : rnd();
    g_op = "set_timeout";
    BOTH(bc = c_ref_udp_socket_set_timeout(g_s[0][i], ms),
         br = udp_socket_set_timeout(g_s[1][i], ms));
    same_u64(bc, br, "set_timeout");
    break;
  }
  case 20: {
    UDPStats c, r;
    memset(&c, 0x77, sizeof c);
    memset(&r, 0x77, sizeof r);
    g_op = "get_stats";
    g_skip_errno = true;
    BOTH(c_ref_udp_socket_get_stats(g_s[0][i], &c),
         udp_socket_get_stats(g_s[1][i], &r));
    same_bytes(&c, &r, sizeof c, "stats");
    if (below(4) == 0) {
      g_op = "reset_stats";
      BOTH(c_ref_udp_socket_reset_stats(g_s[0][i]),
           udp_socket_reset_stats(g_s[1][i]));
    }
    g_skip_errno = false;
    break;
  }
  default:
    break;
  }
  compare_sockets();
}

int main(void) {
  /* Holds a port, so binds to 127.0.0.1 on it fail on both sides. It is
   * bound on every address (0.0.0.0): on 127.0.0.1 alone, the kernel could
   * also give its port number to a socket bound to 127.0.0.2:0 on one side
   * only. A failed busy bind still stores the blocker's port in
   * local_address, and map_port would then find that side's newer entry
   * for the same number: a false "local address" and log text mismatch.
   * Bound on 0.0.0.0, no other socket can ever get this port number. */
  int blocker = socket(AF_INET, SOCK_DGRAM, 0);
  struct sockaddr_in any;
  memset(&any, 0, sizeof any);
  any.sin_family = AF_INET;
  any.sin_addr.s_addr = htonl(INADDR_ANY);
  if (bind(blocker, (struct sockaddr *)&any, sizeof any) != 0) {
    fprintf(stderr, "cannot bind the blocker socket\n");
    return 1;
  }
  g_blocker_port = port_of_fd(blocker);
  remember_ports(g_blocker_port, g_blocker_port);

  const uint32_t address_cases = 20000;
  for (g_step = 0; g_step < address_cases; g_step++) {
    g_rng = g_step * 2654435761u + 12345;
    address_step();
  }

  const uint32_t seeds = 40, steps = 1500;
  /* The socket part settles loopback before every compared call. */
  loopback_barrier_open();
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 77;
    g_op = "network_initialize";
    bool bc, br;
    BOTH(bc = c_ref_network_initialize(), br = network_initialize());
    same_u64(bc, br, "initialize");
    for (g_step = 0; g_step < steps; g_step++)
      socket_step();
    drain_all();
    for (int i = 0; i < NS; i++)
      if (g_s[0][i] || g_s[1][i])
        destroy_slot(i);
    compare_sockets();
  }

  close(blocker);
  printf("udp transport parity: %u address cases, %u seeds x %u socket "
         "steps, %lu comparisons, %lu mismatches\n",
         address_cases, seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
