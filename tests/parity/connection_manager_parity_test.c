/*
 * connection_manager_parity_test.c
 *
 * Runs the original C connection manager (src/engine/network/
 * connection_manager.c) and the Rust port (libengine_rs,
 * rust/engine_net_connection) side by side on the same random operation
 * sequences over loopback: managers of every size, connects to good and bad
 * addresses, disconnects, unreliable, reliable, sequenced and fragmented
 * sends, bandwidth limits, updates (receive, ack, resend, timeout), packet
 * queues, callbacks, statistics and server sockets. The driver's own "raw"
 * sockets send crafted datagrams to the connections (data, acks, fragments,
 * duplicates, stale and sequenced packets, bad sizes, junk) and read what
 * the connections send them.
 *
 * Time is the driver's: it defines clock_gettime, so both sides see the
 * same clock, which moves forward by random steps (and jumps, for
 * timeouts and resends).
 *
 * Each side has its own sockets, so their ports differ. Ports are compared
 * as "which endpoint", where an endpoint is a raw socket, a connection's
 * socket or a server socket, recorded on both sides in lockstep.
 *
 * A datagram's sender is not looked up by its source port when it is read:
 * by then the sending socket may be closed and its port reused by another
 * socket on one side only (an unbound connection's ephemeral port taken by a
 * server socket, say), which named a different sender on each side. Instead
 * the sendto below records, per side and per target endpoint, which endpoint
 * sent each datagram (by descriptor, at send time) and from which port, and
 * a read takes the oldest record whose port matches the datagram's.
 *
 * The manager never binds a connection's socket, so nothing could reach
 * it: the driver finds the descriptor (the lowest free one when connect
 * runs) and binds it to a loopback port, on both sides.
 *
 * Loopback timing is made deterministic by also defining sendto: it
 * forwards to the real one and, on macOS (which can finish delivery after
 * sendto returns), waits until the datagram is in the target's queue.
 * Before an endpoint closes, every connection that sends to it is
 * disconnected, so no datagram is ever sent to a port that one side's
 * kernel may have reused.
 *
 * The C code overflows the heap on some datagrams (a size field smaller
 * than the data, fragments outside their buffer). The driver only sends
 * datagrams that stay in bounds, including the data datagrams the managers
 * send, which the receiver parses as headers of their own.
 */

#include "network/connection_manager.h"

#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* glibc defines RTLD_NEXT only with _GNU_SOURCE, which would also change
 * sendto's declared parameter type to a transparent union. */
#ifndef RTLD_NEXT
#define RTLD_NEXT ((void *)-1l)
#endif

/* ---- the original C implementation, renamed by the build ---- */
ConnectionManager *c_ref_connection_manager_create(uint16_t max_connections);
void c_ref_connection_manager_destroy(ConnectionManager *manager);
ConnectionID c_ref_connection_manager_connect(ConnectionManager *manager,
                                              const char *address,
                                              uint16_t port,
                                              uint32_t timeout_ms);
int c_ref_connection_manager_disconnect(ConnectionManager *manager,
                                        ConnectionID connection_id);
ConnectionState c_ref_connection_manager_get_state(ConnectionManager *manager,
                                                   ConnectionID connection_id);
int c_ref_connection_manager_get_info(ConnectionManager *manager,
                                      ConnectionID connection_id,
                                      ConnectionInfo *info);
void c_ref_connection_manager_set_bandwidth_limit(ConnectionManager *manager,
                                                  ConnectionID connection_id,
                                                  uint32_t bytes_per_second);
int c_ref_connection_manager_send_packet(ConnectionManager *manager,
                                         ConnectionID connection_id,
                                         const TransportPacket *packet);
int c_ref_connection_manager_receive_packets(ConnectionManager *manager,
                                             ConnectionID connection_id,
                                             TransportPacket **packets,
                                             uint32_t *packet_count);
void c_ref_connection_manager_free_packet(TransportPacket *packet);
void c_ref_connection_manager_free_packets(TransportPacket *packets,
                                           uint32_t count);
void c_ref_connection_manager_set_state_change_callback(
    ConnectionManager *manager, ConnectionStateChangeCallback callback,
    void *user_data);
void c_ref_connection_manager_set_packet_received_callback(
    ConnectionManager *manager, PacketReceivedCallback callback,
    void *user_data);
void c_ref_connection_manager_set_disconnection_callback(
    ConnectionManager *manager, DisconnectionCallback callback,
    void *user_data);
int c_ref_connection_manager_update(ConnectionManager *manager,
                                    float delta_time);
int c_ref_connection_manager_get_statistics(ConnectionManager *manager,
                                            ConnectionStats *stats);
int c_ref_connection_manager_create_server(ConnectionManager *manager,
                                           const char *bind_address,
                                           uint16_t port);
int c_ref_connection_manager_shutdown_server(ConnectionManager *manager);
bool c_ref_connection_manager_is_server(ConnectionManager *manager);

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

/* ---- the clock: both sides read the driver's ---- */
static struct timespec g_now = {1000, 0};

int clock_gettime(clockid_t clock_id, struct timespec *tp) {
  (void)clock_id;
  *tp = g_now;
  return 0;
}

static void advance(uint32_t ms, uint32_t ns) {
  long long nsec = (long long)g_now.tv_nsec + (long long)(ms % 1000) * 1000000 + ns;
  g_now.tv_sec += ms / 1000 + nsec / 1000000000;
  g_now.tv_nsec = (long)(nsec % 1000000000);
}

/* ---- sides ---- */
static int g_side;
#define BOTH(c_stmt, r_stmt)                                                   \
  do {                                                                         \
    g_side = 0;                                                                \
    c_stmt;                                                                    \
    g_side = 1;                                                                \
    r_stmt;                                                                    \
  } while (0)

/* ---- endpoints: sockets on both sides that datagrams can reach ---- */
enum { EP_RAW, EP_CONN, EP_SERVER };
#define MAX_EP 2048
#define SENT_LOG 256
typedef struct {
  int fd[2];
  uint16_t port[2];
  int kind;
  bool live;
  int pending[2]; /* datagrams sent to it and not read since */
  /* Per side, who sent the datagrams queued at it, oldest first. */
  struct {
    uint16_t port; /* the sender's port, read after the send */
    int16_t from;  /* the sending endpoint, or -1 (none of the driver's) */
  } sent[2][SENT_LOG];
  int sent_head[2], sent_count[2];
} Endpoint;
static Endpoint g_ep[MAX_EP];
static int g_ep_count;

static uint16_t port_of_fd(int fd) {
  struct sockaddr_in a;
  socklen_t len = sizeof a;
  memset(&a, 0, sizeof a);
  if (getsockname(fd, (struct sockaddr *)&a, &len) != 0)
    return 0;
  return ntohs(a.sin_port);
}

static int add_endpoint(int kind, int fd_c, int fd_r) {
  if (g_ep_count >= MAX_EP)
    return -1;
  Endpoint *e = &g_ep[g_ep_count];
  memset(e, 0, sizeof *e);
  e->fd[0] = fd_c;
  e->fd[1] = fd_r;
  e->port[0] = port_of_fd(fd_c);
  e->port[1] = port_of_fd(fd_r);
  e->kind = kind;
  e->live = e->port[0] && e->port[1];
  return e->live ? g_ep_count++ : -1;
}

static int endpoint_by_port(int side, uint16_t port) {
  for (int i = g_ep_count - 1; i >= 0; i--)
    if (g_ep[i].live && g_ep[i].port[side] == port)
      return i;
  return -1;
}

/* The live endpoint whose socket on this side is fd, or -1. A live
 * endpoint's socket is open, so its descriptor names it alone. */
static int endpoint_by_fd(int side, int fd) {
  for (int i = g_ep_count - 1; i >= 0; i--)
    if (g_ep[i].live && g_ep[i].fd[side] == fd)
      return i;
  return -1;
}

static void note_sent(int e, int side, int from, uint16_t port) {
  Endpoint *t = &g_ep[e];
  if (t->sent_count[side] == SENT_LOG) { /* forget the oldest */
    t->sent_head[side] = (t->sent_head[side] + 1) % SENT_LOG;
    t->sent_count[side]--;
  }
  int at = (t->sent_head[side] + t->sent_count[side]++) % SENT_LOG;
  t->sent[side][at].port = port;
  t->sent[side][at].from = (int16_t)from;
}

/* Who sent a datagram that endpoint e just read on this side from port:
 * the endpoint index + 2, 1 for a socket that is none of the driver's
 * endpoints, 0 if no send from that port was recorded. Records before the
 * match are datagrams that never arrived, and are dropped. */
static unsigned take_sender(int e, int side, uint16_t port) {
  Endpoint *t = &g_ep[e];
  for (int i = 0; i < t->sent_count[side]; i++) {
    int at = (t->sent_head[side] + i) % SENT_LOG;
    if (t->sent[side][at].port == port) {
      unsigned from = (unsigned)(t->sent[side][at].from + 2);
      t->sent_head[side] = (at + 1) % SENT_LOG;
      t->sent_count[side] -= i + 1;
      return from;
    }
  }
  return 0;
}

/* Everything queued at e has been read (by the driver or a manager). */
static void inbox_read(int e) {
  for (int side = 0; side < 2; side++)
    g_ep[e].pending[side] = g_ep[e].sent_head[side] = g_ep[e].sent_count[side] = 0;
}

static int queued_bytes(int fd) {
  int n = 0;
  ioctl(fd, FIONREAD, &n);
  return n;
}

/* Every datagram either side sends goes through here (the C reference and
 * the Rust port both call sendto, and the definition in this executable
 * wins at link time). */
typedef ssize_t (*sendto_fn)(int, const void *, size_t, int,
                             const struct sockaddr *, socklen_t);

ssize_t sendto(int fd, const void *buf, size_t len, int flags,
               const struct sockaddr *to, socklen_t tolen) {
  static sendto_fn real;
  if (!real)
    real = (sendto_fn)dlsym(RTLD_NEXT, "sendto");
  int target = -1, before = 0;
  if (to && to->sa_family == AF_INET) {
    target = endpoint_by_port(
        g_side, ntohs(((const struct sockaddr_in *)to)->sin_port));
    if (target >= 0)
      before = queued_bytes(g_ep[target].fd[g_side]);
  }
  ssize_t r = real(fd, buf, len, flags, to, tolen);
  if (r >= 0 && target >= 0) {
    g_ep[target].pending[g_side]++;
    /* The port is read after the send, which binds an unbound socket. */
    note_sent(target, g_side, endpoint_by_fd(g_side, fd), port_of_fd(fd));
#ifdef __APPLE__
    if (len == 0)
      usleep(2000); /* an empty datagram does not grow the queue */
    else
      for (int t = 0;
           t < 1000 && queued_bytes(g_ep[target].fd[g_side]) <= before; t++)
        usleep(1000);
#else
    (void)before;
#endif
  }
  return r;
}

/* The descriptor the next socket() will get. */
static int lowest_free_fd(void) {
  int s = socket(AF_INET, SOCK_DGRAM, 0);
  if (s >= 0)
    close(s);
  return s;
}

/* Loopback endpoints get fixed ports, handed out in order from a range below
 * the ephemeral ports, instead of the OS's choice. The OS picks each side's
 * ports separately and reuses them at different times, so a datagram's source
 * port could name a different endpoint on each side. The driver makes these
 * calls in the same order on both sides, so fixed ports keep the mapping
 * identical. If a fixed port is taken, the bind falls back to an ephemeral one. */
#define PARITY_PORT_BASE 10000
#define PARITY_PORT_SPAN 20000
static uint32_t g_port_next;

static bool bind_loopback(int fd) {
  struct sockaddr_in a;
  memset(&a, 0, sizeof a);
  a.sin_family = AF_INET;
  a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  a.sin_port = htons((uint16_t)(PARITY_PORT_BASE + g_port_next++ % PARITY_PORT_SPAN));
  if (bind(fd, (struct sockaddr *)&a, sizeof a) == 0)
    return true;
  a.sin_port = 0;
  return bind(fd, (struct sockaddr *)&a, sizeof a) == 0;
}

/* ---- managers and the connections the driver knows about ---- */
#define MANAGERS 2
#define TRACK 6
typedef struct {
  ConnectionID id; /* 0: empty */
  int ep;          /* its own endpoint, or -1 (never bound) */
  int peer;        /* the endpoint it sends to */
  uint32_t next_seq;
  uint32_t raw_seq; /* sequence numbers the raw sockets send it */
  int unacked;
  bool timed_out;
} Tracked;
typedef struct {
  ConnectionManager *m[2];
  Tracked t[TRACK];
  int server_ep;
  bool server_up;
} Mgr;
static Mgr g_mgr[MANAGERS];
static int g_raw[2];

/* ---- callbacks ---- */
static int g_tags[2][4];
static uint64_t g_cb_hash[2];
static unsigned g_cb_count[2];
static char g_cb_last[2][128];

static int tag_of(void *user_data) {
  if (!user_data)
    return -1;
  ptrdiff_t i = (int *)user_data - g_tags[g_side];
  return i >= 0 && i < 4 ? (int)i : 99;
}

static void log_event(const char *text) {
  uint64_t h = g_cb_hash[g_side] ? g_cb_hash[g_side] : 1469598103934665603ull;
  for (const char *p = text; *p; p++)
    h = (h ^ (uint8_t)*p) * 1099511628211ull;
  g_cb_hash[g_side] = h;
  g_cb_count[g_side]++;
  snprintf(g_cb_last[g_side], sizeof g_cb_last[0], "%s", text);
}

static void on_state(ConnectionID id, ConnectionState old_state,
                     ConnectionState new_state, void *user_data) {
  char b[128];
  snprintf(b, sizeof b, "state %u %d %d tag %d", id, (int)old_state,
           (int)new_state, tag_of(user_data));
  log_event(b);
}

static void on_down(ConnectionID id, const char *reason, void *user_data) {
  char b[128];
  snprintf(b, sizeof b, "down %u %s tag %d", id, reason ? reason : "(null)",
           tag_of(user_data));
  log_event(b);
}

static void on_packet(ConnectionID id, const TransportPacket *packet,
                      void *user_data) {
  (void)packet;
  char b[128];
  snprintf(b, sizeof b, "packet %u tag %d", id, tag_of(user_data));
  log_event(b);
}

static void compare_callbacks(void) {
  same_u64(g_cb_count[0], g_cb_count[1], "callback count");
  same_u64(g_cb_hash[0], g_cb_hash[1], "callback events");
  if (g_cb_hash[0] != g_cb_hash[1] && g_fail <= 30)
    fprintf(stderr, "  C last: %s\n  Rust last: %s\n", g_cb_last[0],
            g_cb_last[1]);
  memset(g_cb_hash, 0, sizeof g_cb_hash);
  memset(g_cb_count, 0, sizeof g_cb_count);
}

/* ---- reading the driver-readable endpoints ---- */
static uint8_t g_got[2][70000];

/* Reads one datagram on each side and compares them. False once both
 * sides are empty. */
static bool read_endpoint(int e) {
  ssize_t n[2];
  struct sockaddr_in from[2];
  for (int side = 0; side < 2; side++) {
    socklen_t len = sizeof from[side];
    memset(&from[side], 0, sizeof from[side]);
    n[side] = recvfrom(g_ep[e].fd[side], g_got[side], sizeof g_got[side],
                       MSG_DONTWAIT, (struct sockaddr *)&from[side], &len);
    if (n[side] >= 0 && g_ep[e].pending[side] > 0)
      g_ep[e].pending[side]--;
  }
  same_u64((unsigned long long)n[0], (unsigned long long)n[1],
           "datagram size");
  if (n[0] >= 0 && n[0] == n[1]) {
    if (n[0] == 16) {
      /* C sends header bytes 11..15 uninitialised; Rust sends zeros. */
      memset(g_got[0] + 11, 0, 5);
      memset(g_got[1] + 11, 0, 5);
    }
    same_bytes(g_got[0], g_got[1], (size_t)n[0], "datagram bytes");
  }
  /* Taken on every read, so a mismatch above does not shift the records. */
  unsigned sender[2] = {0, 0};
  for (int side = 0; side < 2; side++)
    if (n[side] >= 0)
      sender[side] = take_sender(e, side, ntohs(from[side].sin_port));
  if (n[0] >= 0 && n[0] == n[1])
    same_u64(sender[0], sender[1], "datagram sender");
  return n[0] >= 0 || n[1] >= 0;
}

static void read_all(int e) {
  for (int guard = 0; guard < 4096 && read_endpoint(e); guard++) {
  }
  inbox_read(e);
}

/* ---- closing: disconnect whatever sends to an endpoint first ---- */
static void disconnect_tracked(int k, int j);

static void cascade_from(int ep) {
  if (ep < 0)
    return;
  for (int k = 0; k < MANAGERS; k++)
    for (int j = 0; j < TRACK; j++)
      if (g_mgr[k].t[j].id && g_mgr[k].t[j].peer == ep)
        disconnect_tracked(k, j);
}

static void disconnect_tracked(int k, int j) {
  Tracked *t = &g_mgr[k].t[j];
  if (!t->id)
    return;
  ConnectionID id = t->id;
  int ep = t->ep;
  t->id = 0; /* before the cascade, so connections peering at each other end */
  cascade_from(ep);
  int rc = 0, rr = 0;
  g_op = "disconnect";
  BOTH(rc = c_ref_connection_manager_disconnect(g_mgr[k].m[0], id),
       rr = connection_manager_disconnect(g_mgr[k].m[1], id));
  same_u64((unsigned)rc, (unsigned)rr, "disconnect");
  if (ep >= 0)
    g_ep[ep].live = false;
  compare_callbacks();
}

static void destroy_manager(int k) {
  Mgr *g = &g_mgr[k];
  if (!g->m[0] && !g->m[1])
    return;
  int eps[TRACK + 1], n = 0;
  for (int j = 0; j < TRACK; j++)
    if (g->t[j].id) {
      g->t[j].id = 0;
      if (g->t[j].ep >= 0)
        eps[n++] = g->t[j].ep;
    }
  if (g->server_up)
    eps[n++] = g->server_ep;
  for (int i = 0; i < n; i++)
    cascade_from(eps[i]);
  g_op = "destroy";
  BOTH(c_ref_connection_manager_destroy(g->m[0]),
       connection_manager_destroy(g->m[1]));
  for (int i = 0; i < n; i++)
    g_ep[eps[i]].live = false;
  compare_callbacks();
  memset(g, 0, sizeof *g);
}

/* ---- comparing what the managers report ---- */
static void compare_info(int k, int j) {
  Mgr *g = &g_mgr[k];
  Tracked *t = &g->t[j];
  ConnectionInfo ic, ir;
  memset(&ic, 0x5a, sizeof ic);
  memset(&ir, 0x5a, sizeof ir);
  int rc = 0, rr = 0;
  ConnectionState sc = 0, sr = 0;
  BOTH((rc = c_ref_connection_manager_get_info(g->m[0], t->id, &ic),
        sc = c_ref_connection_manager_get_state(g->m[0], t->id)),
       (rr = connection_manager_get_info(g->m[1], t->id, &ir),
        sr = connection_manager_get_state(g->m[1], t->id)));
  same_u64((unsigned)rc, (unsigned)rr, "get_info");
  same_u64((unsigned)sc, (unsigned)sr, "state");
  t->timed_out = sc == CONNECTION_DISCONNECTED;
  if (rc != 0 || rr != 0)
    return;
  same_u64(ic.id, ir.id, "info id");
  same_u64(strcmp(ic.remote_address, ir.remote_address) == 0, 1,
           "info address");
  same_u64(ic.remote_port == g_ep[t->peer].port[0],
           ir.remote_port == g_ep[t->peer].port[1], "info port");
  same_u64((unsigned)ic.state, (unsigned)ir.state, "info state");
  same_u64(ic.packets_sent, ir.packets_sent, "info packets sent");
  same_u64(ic.packets_received, ir.packets_received, "info packets received");
  same_u64(ic.bytes_sent, ir.bytes_sent, "info bytes sent");
  same_u64(ic.bytes_received, ir.bytes_received, "info bytes received");
  same_bytes(&ic.latency_ms, &ir.latency_ms, 4, "info latency");
  same_bytes(&ic.packet_loss, &ir.packet_loss, 4, "info loss");
  same_bytes(&ic.jitter_ms, &ir.jitter_ms, 4, "info jitter");
  same_u64((unsigned long long)ic.connect_time.tv_sec,
           (unsigned long long)ir.connect_time.tv_sec, "info connect sec");
  same_u64((unsigned long long)ic.connect_time.tv_nsec,
           (unsigned long long)ir.connect_time.tv_nsec, "info connect nsec");
}

static void compare_all(void) {
  for (int k = 0; k < MANAGERS; k++) {
    Mgr *g = &g_mgr[k];
    if (!g->m[0] || !g->m[1])
      continue;
    ConnectionStats c, r;
    memset(&c, 0x33, sizeof c);
    memset(&r, 0x33, sizeof r);
    int rc = 0, rr = 0;
    bool ic = false, ir = false;
    BOTH((rc = c_ref_connection_manager_get_statistics(g->m[0], &c),
          ic = c_ref_connection_manager_is_server(g->m[0])),
         (rr = connection_manager_get_statistics(g->m[1], &r),
          ir = connection_manager_is_server(g->m[1])));
    same_u64((unsigned)rc, (unsigned)rr, "statistics");
    same_bytes(&c, &r, sizeof c, "statistics copy");
    same_u64(ic, ir, "is_server");
    for (int j = 0; j < TRACK; j++)
      if (g->t[j].id)
        compare_info(k, j);
  }
  compare_callbacks();
}

/* ---- picking things ---- */
static int pick_manager(void) {
  int k = (int)below(MANAGERS);
  return g_mgr[k].m[0] && g_mgr[k].m[1] ? k : -1;
}

/* A tracked connection of manager k, or -1. */
static int pick_tracked(int k) {
  int start = (int)below(TRACK);
  for (int i = 0; i < TRACK; i++) {
    int j = (start + i) % TRACK;
    if (g_mgr[k].t[j].id)
      return j;
  }
  return -1;
}

/* An id for manager k: mostly a tracked one, sometimes 0 or unknown. */
static ConnectionID pick_id(int k, int *j_out) {
  int j = pick_tracked(k);
  *j_out = -1;
  switch (below(12)) {
  case 0:
    return 0;
  case 1:
    return 100000 + below(5);
  default:
    if (j < 0)
      return 1 + below(4);
    *j_out = j;
    return g_mgr[k].t[j].id;
  }
}

/* A live endpoint a connection could send to. */
static int pick_target(void) {
  int candidates[MAX_EP], n = 0;
  for (int i = 0; i < g_ep_count; i++)
    if (g_ep[i].live)
      candidates[n++] = i;
  return n ? candidates[below((uint32_t)n)] : g_raw[0];
}

/* ---- payloads that keep the C reference in bounds ---- */
static uint8_t g_data[8192];

static void put32(uint8_t *p, uint32_t v) { memcpy(p, &v, 4); }
static void put16(uint8_t *p, uint16_t v) { memcpy(p, &v, 2); }

/* A payload sent whole (up to FRAGMENT_SIZE) arrives as its own datagram
 * and is parsed as a header: its size field must cover the bytes after
 * byte 16, or exceed the 64 KiB limit so it is skipped. Sometimes it is
 * made into a packet the receiver accepts. It is never a fragment. */
static void sanitize_whole(uint8_t *p, size_t n) {
  if (n < 16)
    return;
  uint32_t size;
  memcpy(&size, p + 7, 4);
  if (below(4) == 0) {
    size = (uint32_t)(n - 16) + below(64);
    put32(p + 3, below(300));
  } else if (size <= 65536 && size < n - 16) {
    size = 0x01000000u | rnd();
  }
  put32(p + 7, size);
  uint16_t type;
  memcpy(&type, p, 2);
  if (type == PACKET_TYPE_FRAGMENT)
    put16(p, PACKET_TYPE_FRAGMENT + 1);
}

/* A fragment datagram is parsed as a header too: byte 10 is the first
 * byte of its chunk, so a non-zero first byte puts the size field over the
 * limit and the datagram is skipped. */
static void sanitize_fragments(uint8_t *p, size_t n) {
  for (size_t at = 0; at < n; at += 1024)
    if (p[at] == 0)
      p[at] = 1;
}

/* A datagram from a raw socket to connection t. */
static size_t craft(uint8_t *d, Tracked *t) {
  uint32_t seq;
  switch (below(10)) {
  case 0:
    seq = below(8);
    break;
  case 1:
    seq = t->raw_seq += 33 + below(8); /* clears the ack bits */
    break;
  case 2:
    seq = t->raw_seq > 4 ? t->raw_seq - below(5) : 0; /* duplicate or old */
    break;
  default:
    seq = ++t->raw_seq;
  }
  uint8_t delivery = below(12) == 0 ? (uint8_t)rnd() : (uint8_t)below(3);
  size_t body;
  uint16_t type;
  uint32_t size_field;
  switch (below(10)) {
  case 0: { /* too short to be a header */
    size_t n = below(16);
    for (size_t i = 0; i < n; i++)
      d[i] = (uint8_t)rnd();
    return n;
  }
  case 1:
  case 2: { /* an ack for what t sent */
    type = PACKET_TYPE_ACK;
    body = 8 + below(4);
    uint32_t ack = t->next_seq > 1 ? t->next_seq - 1 - below(3) : below(3);
    put32(d + 16, ack);
    put32(d + 20, below(3) ? 0xFFFFFFFFu : rnd());
    for (size_t i = 8; i < body; i++)
      d[16 + i] = (uint8_t)rnd();
    size_field = (uint32_t)body + below(8);
    t->unacked = t->unacked > 16 ? t->unacked - 16 : 0;
    break;
  }
  case 3: { /* a fragment; each group has a fixed count */
    type = PACKET_TYPE_FRAGMENT;
    uint32_t group = below(6);
    uint16_t total = (uint16_t)(group % 3 + 1);
    uint16_t index = (uint16_t)below(total);
    size_t chunk = below(3) == 0 ? 1024 : below(1025);
    put32(d + 16, group);
    put16(d + 20, index);
    put16(d + 22, total);
    put16(d + 24, (uint16_t)below(24));
    for (size_t i = 0; i < chunk; i++)
      d[26 + i] = (uint8_t)rnd();
    body = 10 + chunk;
    size_field = (uint32_t)body + below(4);
    break;
  }
  case 4: /* a size field over 64 KiB */
    type = (uint16_t)below(24);
    body = below(40);
    for (size_t i = 0; i < body; i++)
      d[16 + i] = (uint8_t)rnd();
    size_field = 65537 + below(100000);
    break;
  default:
    type = (uint16_t)below(24);
    if (type == PACKET_TYPE_FRAGMENT)
      type = PACKET_TYPE_ACK;
    body = below(4) == 0 ? 0 : below(1100);
    for (size_t i = 0; i < body; i++)
      d[16 + i] = (uint8_t)rnd();
    size_field = (uint32_t)body + (below(2) ? 0 : below(32));
  }
  put16(d, type);
  d[2] = delivery;
  put32(d + 3, seq);
  put32(d + 7, size_field);
  for (int i = 11; i < 16; i++)
    d[i] = (uint8_t)rnd();
  return 16 + body;
}

/* ---- operations ---- */
static void op_create(void) {
  int k = (int)below(MANAGERS);
  Mgr *g = &g_mgr[k];
  if (g->m[0] || g->m[1])
    return;
  uint16_t max = below(5) == 0 ? 0 : (uint16_t)(1 + below(5));
  g_op = "create";
  BOTH(g->m[0] = c_ref_connection_manager_create(max),
       g->m[1] = connection_manager_create(max));
  same_u64(g->m[0] != NULL, g->m[1] != NULL, "create");
  if (below(4)) {
    BOTH(
        (c_ref_connection_manager_set_state_change_callback(g->m[0], on_state,
                                                            &g_tags[0][k]),
         c_ref_connection_manager_set_disconnection_callback(g->m[0], on_down,
                                                             &g_tags[0][k])),
        (connection_manager_set_state_change_callback(g->m[1], on_state,
                                                      &g_tags[1][k]),
         connection_manager_set_disconnection_callback(g->m[1], on_down,
                                                       &g_tags[1][k])));
  }
}

static void op_connect(void) {
  int k = pick_manager();
  if (k < 0)
    return;
  Mgr *g = &g_mgr[k];
  int j = -1;
  for (int i = 0; i < TRACK; i++)
    if (!g->t[i].id) {
      j = i;
      break;
    }
  if (j < 0)
    return;
  const char *address;
  switch (below(14)) {
  case 0:
    address = NULL;
    break;
  case 1:
    address = "not-an-ip";
    break;
  case 2:
    address = "999.1.1.1";
    break;
  case 3:
    address = "::1";
    break;
  case 4:
    address = "127.0.0.1 ";
    break;
  default:
    address = "127.0.0.1";
  }
  int target = pick_target();
  uint32_t timeout = below(3) == 0   ? 0
                     : below(2) == 0 ? 50 + below(3000)
                                     : 5000 + below(60000);
  int fd[2];
  ConnectionID id[2];
  bool null_manager = below(40) == 0;
  g_op = "connect";
  BOTH((fd[0] = lowest_free_fd(),
        id[0] = c_ref_connection_manager_connect(
            null_manager ? NULL : g->m[0], address, g_ep[target].port[0],
            timeout)),
       (fd[1] = lowest_free_fd(),
        id[1] = connection_manager_connect(null_manager ? NULL : g->m[1],
                                           address, g_ep[target].port[1],
                                           timeout)));
  same_u64(id[0], id[1], "connect id");
  if (!id[0] || !id[1])
    return;
  Tracked *t = &g->t[j];
  memset(t, 0, sizeof *t);
  t->id = id[0];
  t->ep = -1;
  t->peer = target;
  t->next_seq = 1;
  if (below(8) != 0 && bind_loopback(fd[0]) && bind_loopback(fd[1]))
    t->ep = add_endpoint(EP_CONN, fd[0], fd[1]);
}

static void op_disconnect(void) {
  int k = pick_manager();
  if (k < 0)
    return;
  int j;
  ConnectionID id = pick_id(k, &j);
  if (j >= 0) {
    disconnect_tracked(k, j);
    return;
  }
  /* Not a tracked connection: nothing closes. */
  int rc = 0, rr = 0;
  bool null_manager = below(6) == 0;
  g_op = "disconnect unknown";
  BOTH(rc = c_ref_connection_manager_disconnect(
           null_manager ? NULL : g_mgr[k].m[0], id),
       rr = connection_manager_disconnect(null_manager ? NULL : g_mgr[k].m[1],
                                          id));
  same_u64((unsigned)rc, (unsigned)rr, "disconnect unknown");
}

static void op_send(void) {
  int k = pick_manager();
  if (k < 0)
    return;
  int j;
  ConnectionID id = pick_id(k, &j);
  Tracked *t = j >= 0 ? &g_mgr[k].t[j] : NULL;
  size_t size;
  switch (below(16)) {
  case 0:
    size = 0;
    break;
  case 1:
  case 2:
    size = 1025 + below(4000);
    break;
  case 3:
    size = 1024;
    break;
  default:
    size = 1 + below(1024);
  }
  /* Unacked reliable packets go out again on every update, so keep few of
   * them: only the raw sockets ever ack (a manager's own ack arrives as an
   * empty packet and is never processed). */
  int delivery = below(12) == 0 ? (int)(3 + below(3)) : (int)below(3);
  int cap = t && g_ep[t->peer].kind == EP_RAW ? 6 : 2;
  if (delivery == PACKET_DELIVERY_RELIABLE && t && t->unacked >= cap)
    delivery = PACKET_DELIVERY_UNRELIABLE;
  for (size_t i = 0; i < size; i++)
    g_data[i] = (uint8_t)rnd();
  if (size > 1024)
    sanitize_fragments(g_data, size);
  else
    sanitize_whole(g_data, size);
  uint32_t null_case = below(30);
  TransportPacket p;
  memset(&p, 0, sizeof p);
  p.data = null_case == 1 && size <= 1024 ? NULL : g_data;
  p.size = size;
  p.type = (PacketType)below(24);
  p.delivery_type = (PacketDeliveryType)delivery;
  p.sequence_number = rnd();
  p.timestamp.tv_sec = below(100);
  int rc = 0, rr = 0;
  g_op = "send";
  BOTH(rc = c_ref_connection_manager_send_packet(
           null_case == 2 ? NULL : g_mgr[k].m[0], id,
           null_case == 0 ? NULL : &p),
       rr = connection_manager_send_packet(null_case == 2 ? NULL
                                                          : g_mgr[k].m[1],
                                           id, null_case == 0 ? NULL : &p));
  same_u64((unsigned)rc, (unsigned)rr, "send");
  if (t && null_case != 0 && null_case != 2 && rc != -2 && rc != -4) {
    uint32_t used = size > 1024 ? (uint32_t)((size + 1023) / 1024) : 1;
    t->next_seq += used;
    if (delivery == PACKET_DELIVERY_RELIABLE)
      t->unacked += (int)used;
  }
}

static void after_update(int k) {
  compare_all();
  /* The update read every connection that was still connecting or
   * connected. */
  for (int j = 0; j < TRACK; j++) {
    Tracked *t = &g_mgr[k].t[j];
    if (t->id && !t->timed_out && t->ep >= 0)
      inbox_read(t->ep);
  }
}

static void update_manager(int k, const char *why) {
  int rc = 0, rr = 0;
  float dt = (float)below(100) / 1000.0f;
  bool null_manager = below(50) == 0;
  g_op = why;
  BOTH(rc = c_ref_connection_manager_update(
           null_manager ? NULL : g_mgr[k].m[0], dt),
       rr = connection_manager_update(null_manager ? NULL : g_mgr[k].m[1],
                                      dt));
  same_u64((unsigned)rc, (unsigned)rr, "update");
  after_update(k);
}

static void op_update(void) {
  int k = pick_manager();
  if (k >= 0)
    update_manager(k, "update");
}

static void op_receive(void) {
  int k = pick_manager();
  if (k < 0)
    return;
  int j;
  ConnectionID id = pick_id(k, &j);
  TransportPacket *pc = (TransportPacket *)&g_data, *pr = pc;
  uint32_t nc = 77, nr = 77;
  uint32_t null_case = below(25);
  int rc = 0, rr = 0;
  g_op = "receive";
  BOTH(rc = c_ref_connection_manager_receive_packets(
           null_case == 2 ? NULL : g_mgr[k].m[0], id,
           null_case == 0 ? NULL : &pc, null_case == 1 ? NULL : &nc),
       rr = connection_manager_receive_packets(
           null_case == 2 ? NULL : g_mgr[k].m[1], id,
           null_case == 0 ? NULL : &pr, null_case == 1 ? NULL : &nr));
  same_u64((unsigned)rc, (unsigned)rr, "receive");
  if (rc != 0 || rr != 0 || null_case <= 2)
    return;
  same_u64(nc, nr, "receive count");
  same_u64(pc == NULL, pr == NULL, "receive array");
  uint32_t n = nc < nr ? nc : nr;
  for (uint32_t i = 0; i < n; i++) {
    same_u64(pc[i].size, pr[i].size, "packet size");
    same_u64((unsigned)pc[i].type, (unsigned)pr[i].type, "packet type");
    same_u64((unsigned)pc[i].delivery_type, (unsigned)pr[i].delivery_type,
             "packet delivery");
    same_u64(pc[i].sequence_number, pr[i].sequence_number, "packet sequence");
    same_u64((unsigned long long)pc[i].timestamp.tv_sec,
             (unsigned long long)pr[i].timestamp.tv_sec, "packet time sec");
    same_u64((unsigned long long)pc[i].timestamp.tv_nsec,
             (unsigned long long)pr[i].timestamp.tv_nsec, "packet time nsec");
    if (pc[i].size == pr[i].size)
      same_bytes(pc[i].data, pr[i].data, pc[i].size, "packet bytes");
  }
  if (below(3) == 0) {
    for (uint32_t i = 0; i < nc; i++)
      c_ref_connection_manager_free_packet(&pc[i]);
    for (uint32_t i = 0; i < nr; i++)
      connection_manager_free_packet(&pr[i]);
    free(pc);
    free(pr);
  } else {
    c_ref_connection_manager_free_packets(pc, nc);
    connection_manager_free_packets(pr, nr);
  }
}

static void op_raw_send(void) {
  /* A connection with a socket of its own, in any manager. */
  int k = (int)below(MANAGERS), j = pick_tracked(k);
  if (j < 0 || g_mgr[k].t[j].ep < 0)
    return;
  Tracked *t = &g_mgr[k].t[j];
  static uint8_t d[2048];
  size_t n = craft(d, t);
  int raw = g_raw[below(2)];
  ssize_t sent[2];
  g_op = "raw send";
  for (int side = 0; side < 2; side++) {
    struct sockaddr_in to;
    memset(&to, 0, sizeof to);
    to.sin_family = AF_INET;
    to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    to.sin_port = htons(g_ep[t->ep].port[side]);
    g_side = side;
    sent[side] = sendto(g_ep[raw].fd[side], d, n, 0, (struct sockaddr *)&to,
                        sizeof to);
  }
  same_u64((unsigned long long)sent[0], (unsigned long long)sent[1],
           "raw send");
}

/* A raw socket, a server socket, or a connection that timed out (its
 * manager never reads it again). */
static void op_read(void) {
  int candidates[MAX_EP], n = 0;
  for (int i = 0; i < g_ep_count; i++)
    if (g_ep[i].live && g_ep[i].kind != EP_CONN)
      candidates[n++] = i;
  for (int k = 0; k < MANAGERS; k++)
    for (int j = 0; j < TRACK; j++) {
      Tracked *t = &g_mgr[k].t[j];
      if (t->id && t->timed_out && t->ep >= 0)
        candidates[n++] = t->ep;
    }
  if (!n)
    return;
  int e = candidates[below((uint32_t)n)];
  g_op = "read";
  if (below(4) == 0)
    read_all(e);
  else
    read_endpoint(e);
}

static void op_callbacks(void) {
  int k = pick_manager();
  if (k < 0)
    return;
  Mgr *g = &g_mgr[k];
  int tag = (int)below(5) - 1;
  void *uc = tag >= 0 ? &g_tags[0][tag] : NULL;
  void *ur = tag >= 0 ? &g_tags[1][tag] : NULL;
  g_op = "callbacks";
  switch (below(3)) {
  case 0: {
    ConnectionStateChangeCallback cb = below(4) ? on_state : NULL;
    BOTH(c_ref_connection_manager_set_state_change_callback(g->m[0], cb, uc),
         connection_manager_set_state_change_callback(g->m[1], cb, ur));
    break;
  }
  case 1: {
    DisconnectionCallback cb = below(4) ? on_down : NULL;
    BOTH(c_ref_connection_manager_set_disconnection_callback(g->m[0], cb, uc),
         connection_manager_set_disconnection_callback(g->m[1], cb, ur));
    break;
  }
  default: {
    PacketReceivedCallback cb = below(2) ? on_packet : NULL;
    BOTH(c_ref_connection_manager_set_packet_received_callback(g->m[0], cb, uc),
         connection_manager_set_packet_received_callback(g->m[1], cb, ur));
  }
  }
  BOTH(c_ref_connection_manager_set_state_change_callback(NULL, on_state, uc),
       connection_manager_set_state_change_callback(NULL, on_state, ur));
}

static void op_bandwidth(void) {
  int k = pick_manager();
  if (k < 0)
    return;
  int j;
  ConnectionID id = pick_id(k, &j);
  uint32_t limit = below(4) == 0   ? 0
                   : below(2) == 0 ? 100 + below(5000)
                                   : below(1u << 20);
  bool null_manager = below(20) == 0;
  g_op = "bandwidth";
  BOTH(c_ref_connection_manager_set_bandwidth_limit(
           null_manager ? NULL : g_mgr[k].m[0], id, limit),
       connection_manager_set_bandwidth_limit(
           null_manager ? NULL : g_mgr[k].m[1], id, limit));
}

static void op_server(void) {
  int k = pick_manager();
  if (k < 0)
    return;
  Mgr *g = &g_mgr[k];
  int rc = 0, rr = 0;
  switch (below(3)) {
  case 0: {
    /* With a server up, only creates that fail (a second one would leak
     * the first socket, in C and Rust alike). */
    uint32_t kind = g->server_up ? 1 + below(3) : below(6);
    const char *address = kind == 1 ? "bogus" : kind == 2 ? NULL : "127.0.0.1";
    uint16_t pc = 0, pr = 0;
    if (kind == 3) { /* a port a raw socket holds */
      pc = g_ep[g_raw[0]].port[0];
      pr = g_ep[g_raw[0]].port[1];
    }
    int fd[2];
    g_op = "create server";
    BOTH((fd[0] = lowest_free_fd(),
          rc = c_ref_connection_manager_create_server(g->m[0], address, pc)),
         (fd[1] = lowest_free_fd(),
          rr = connection_manager_create_server(g->m[1], address, pr)));
    same_u64((unsigned)rc, (unsigned)rr, "create server");
    if (rc == 0 && rr == 0 && !g->server_up) {
      g->server_ep = add_endpoint(EP_SERVER, fd[0], fd[1]);
      g->server_up = g->server_ep >= 0;
    }
    break;
  }
  case 1: {
    if (g->server_up)
      cascade_from(g->server_ep);
    bool null_manager = below(10) == 0;
    g_op = "shutdown server";
    BOTH(rc = c_ref_connection_manager_shutdown_server(null_manager ? NULL
                                                                    : g->m[0]),
         rr = connection_manager_shutdown_server(null_manager ? NULL
                                                              : g->m[1]));
    same_u64((unsigned)rc, (unsigned)rr, "shutdown server");
    if (!null_manager && g->server_up) {
      g_ep[g->server_ep].live = false;
      g->server_up = false;
    }
    break;
  }
  default: {
    bool c = false, r = false;
    bool null_manager = below(8) == 0;
    g_op = "is_server";
    BOTH(c = c_ref_connection_manager_is_server(null_manager ? NULL : g->m[0]),
         r = connection_manager_is_server(null_manager ? NULL : g->m[1]));
    same_u64(c, r, "is_server");
  }
  }
}

static void op_queries(void) {
  int k = pick_manager();
  if (k < 0)
    return;
  int j;
  ConnectionID id = pick_id(k, &j);
  ConnectionInfo ic, ir;
  ConnectionStats sc, sr;
  int rc = 0, rr = 0;
  ConnectionState stc = 0, str = 0;
  uint32_t null_case = below(4);
  g_op = "queries";
  BOTH((rc = c_ref_connection_manager_get_info(
            null_case == 0 ? NULL : g_mgr[k].m[0], id,
            null_case == 1 ? NULL : &ic),
        stc = c_ref_connection_manager_get_state(
            null_case == 0 ? NULL : g_mgr[k].m[0], id)),
       (rr = connection_manager_get_info(null_case == 0 ? NULL : g_mgr[k].m[1],
                                         id, null_case == 1 ? NULL : &ir),
        str = connection_manager_get_state(
            null_case == 0 ? NULL : g_mgr[k].m[1], id)));
  same_u64((unsigned)rc, (unsigned)rr, "query info");
  same_u64((unsigned)stc, (unsigned)str, "query state");
  BOTH(rc = c_ref_connection_manager_get_statistics(
           null_case == 2 ? NULL : g_mgr[k].m[0], null_case == 3 ? NULL : &sc),
       rr = connection_manager_get_statistics(
           null_case == 2 ? NULL : g_mgr[k].m[1], null_case == 3 ? NULL : &sr));
  same_u64((unsigned)rc, (unsigned)rr, "query statistics");
  BOTH(c_ref_connection_manager_free_packet(NULL),
       connection_manager_free_packet(NULL));
  BOTH(c_ref_connection_manager_free_packets(NULL, 3),
       connection_manager_free_packets(NULL, 3));
  BOTH(c_ref_connection_manager_destroy(NULL),
       connection_manager_destroy(NULL));
}

/* Keeps receive queues short: Linux drops datagrams once a socket's
 * buffer is full, and the two sides must never differ in what they drop. */
static void maintain(void) {
  for (int k = 0; k < MANAGERS; k++)
    for (int j = 0; j < TRACK; j++) {
      Tracked *t = &g_mgr[k].t[j];
      if (!t->id || t->ep < 0)
        continue;
      Endpoint *e = &g_ep[t->ep];
      if (e->pending[0] <= 48 && e->pending[1] <= 48)
        continue;
      if (t->timed_out) {
        g_op = "drain timed out";
        read_all(t->ep);
      } else {
        update_manager(k, "update to drain");
      }
    }
  for (int i = 0; i < g_ep_count; i++)
    if (g_ep[i].live && g_ep[i].kind != EP_CONN &&
        (g_ep[i].pending[0] > 48 || g_ep[i].pending[1] > 48)) {
      g_op = "drain";
      read_all(i);
    }
}

static void step(void) {
  advance(below(25), below(1000000));
  maintain();
  switch (below(32)) {
  case 0:
    op_create();
    break;
  case 1:
    if (below(6) == 0) {
      int k = pick_manager();
      if (k >= 0)
        destroy_manager(k);
    }
    break;
  case 2:
  case 3:
  case 4:
    op_connect();
    break;
  case 5:
    op_disconnect();
    break;
  case 6:
  case 7:
  case 8:
  case 9:
  case 10:
    op_send();
    break;
  case 11:
  case 12:
  case 13:
  case 14:
    op_update();
    break;
  case 15:
  case 16:
  case 17:
    op_receive();
    break;
  case 18:
  case 19:
  case 20:
  case 21:
    op_raw_send();
    break;
  case 22:
  case 23:
    op_read();
    break;
  case 24:
    op_callbacks();
    break;
  case 25:
    op_bandwidth();
    break;
  case 26:
    op_server();
    break;
  case 27:
    op_queries();
    break;
  default:
    if (below(40) == 0)
      advance(1000 + below(9000), below(1000000)); /* timeouts */
    else
      advance(below(300), 0); /* resends */
  }
  compare_all();
}

static int raw_socket(void) {
  int s = socket(AF_INET, SOCK_DGRAM, 0);
  if (s < 0 || !bind_loopback(s)) {
    fprintf(stderr, "cannot bind a loopback socket\n");
    exit(1);
  }
  return s;
}

int main(void) {
  const uint32_t seeds = 40, steps = 1500;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2654435761u + 13;
    g_ep_count = 0;
    memset(g_mgr, 0, sizeof g_mgr);
    for (int i = 0; i < 2; i++) {
      int c = raw_socket(), r = raw_socket();
      g_raw[i] = add_endpoint(EP_RAW, c, r);
    }
    for (g_step = 0; g_step < steps; g_step++)
      step();
    for (int k = 0; k < MANAGERS; k++)
      destroy_manager(k);
    for (int i = 0; i < 2; i++) {
      g_op = "read before close";
      read_all(g_raw[i]);
      close(g_ep[g_raw[i]].fd[0]);
      close(g_ep[g_raw[i]].fd[1]);
    }
  }
  printf("connection manager parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  return g_fail && !PARITY_REPORT_ONLY ? 1 : 0;
}
