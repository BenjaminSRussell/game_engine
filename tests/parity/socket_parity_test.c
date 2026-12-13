/*
 * socket_parity_test.c
 *
 * Runs the original C UDP sockets (src/engine/network/socket.c) and the
 * Rust port (libengine_rs, rust/engine_net_socket) side by side over the
 * loopback interface, through the same random operation sequences: sockets
 * of every type (IPv4, dual-stack IPv6, unknown types), binds to a busy
 * port and to a fixed free port, sends between sockets over 127.0.0.1, ::1
 * and v4-mapped addresses (including the families the kernel refuses and
 * oversized datagrams), receives into short and long buffers, NULL
 * arguments, closes, stats and error texts.
 *
 * Each side has its own sockets, so their ports differ: sender ports are
 * compared as "which slot of this side sent it". Before a receive that
 * should find a datagram, the driver polls both sides' sockets so loopback
 * delivery timing can't differ. After every call it compares the return
 * value, every socket's fields and stats, received bytes and senders, and
 * every log line.
 */

#include "network/socket.h"
#include "include/core/logger.h"

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdarg.h>
#include <stddef.h>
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
NetSocket *c_ref_socket_create(uint16_t port);
NetSocket *c_ref_socket_create_typed(uint16_t port, NetAddressType type);
void c_ref_socket_close(NetSocket *sock);
bool c_ref_socket_send(NetSocket *sock, const NetAddress *addr,
                       const void *data, uint32_t size);
int c_ref_socket_receive(NetSocket *sock, NetAddress *from, void *buffer,
                         uint32_t buffer_size);
const char *c_ref_socket_get_error(void);
void c_ref_socket_get_stats(const NetSocket *sock, NetSocketStats *stats);

/* struct NetSocket is private to socket.c; this is its layout, which the
 * Rust port keeps (asserted there). */
typedef struct {
  int handle;
  uint16_t port;
  bool is_open;
  NetAddressType type;
  NetSocketStats stats;
} SocketView;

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

/* The last operations of the current seed, printed at the first mismatch
 * (loopback timing problems show up a few steps after their cause). */
#define TRACE_N 48
static char g_trace[TRACE_N][192];
static unsigned g_trace_count;

static void trace(const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = snprintf(g_trace[g_trace_count % TRACE_N], sizeof g_trace[0],
                   "step %u: ", g_step);
  vsnprintf(g_trace[g_trace_count % TRACE_N] + n, sizeof g_trace[0] - (size_t)n,
            fmt, ap);
  va_end(ap);
  g_trace_count++;
}

static void report(const char *what, unsigned long long c,
                   unsigned long long r) {
  g_fail++;
  if (g_fail <= 30)
    fprintf(stderr, "MISMATCH seed %u step %u (%s) %s: C %llu, Rust %llu\n",
            g_seed, g_step, g_op, what, c, r);
  if (g_fail == 1) {
    unsigned from = g_trace_count > TRACE_N ? g_trace_count - TRACE_N : 0;
    for (unsigned i = from; i < g_trace_count; i++)
      fprintf(stderr, "  trace %s\n", g_trace[i % TRACE_N]);
  }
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
  if (memcmp(c, r, n) != 0) {
    size_t i = 0;
    while (((const uint8_t *)c)[i] == ((const uint8_t *)r)[i])
      i++;
    report(what, ((const uint8_t *)c)[i], ((const uint8_t *)r)[i]);
    if (g_fail <= 30)
      fprintf(stderr, "  first difference at byte %zu of %zu\n", i, n);
  }
}

/* ---- the shared logger ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;

typedef struct {
  uint64_t log_hash;
  uint32_t logs;
  char first_log[200];
} Record;
static Record g_rec[2];

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const uint8_t *b = p;
  for (size_t i = 0; i < n; i++)
    h = (h ^ b[i]) * 1099511628211ull;
  return h;
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  int saved = errno;
  char text[512];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, text, strlen(text) + 1);
  if (rec->logs++ == 0) {
    size_t n = strlen(text);
    if (n >= sizeof rec->first_log)
      n = sizeof rec->first_log - 1;
    memcpy(rec->first_log, text, n);
    rec->first_log[n] = '\0';
  }
  errno = saved;
}

static void compare_records(void) {
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  g_checks++;
  if (g_rec[0].log_hash != g_rec[1].log_hash) {
    report("log text", g_rec[0].log_hash, g_rec[1].log_hash);
    if (g_fail <= 30)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_rec[0].first_log, g_rec[1].first_log);
  }
}

#define BOTH(CALL_C, CALL_R)                                                   \
  do {                                                                         \
    memset(g_rec, 0, sizeof g_rec);                                            \
    g_side = SIDE_C;                                                           \
    CALL_C;                                                                    \
    g_side = SIDE_RUST;                                                        \
    CALL_R;                                                                    \
    g_side = SIDE_C;                                                           \
    compare_records();                                                         \
  } while (0)

/* ---- the sockets ---- */
#define SLOTS 6
static NetSocket *g_s[2][SLOTS];
static uint16_t g_bound[2][SLOTS]; /* the port the system picked */
static uint32_t g_pending[SLOTS];  /* datagrams queued, same on both sides */
static int g_blocker = -1;
static uint16_t g_blocker_port;

static int fd_of(NetSocket *s) { return ((SocketView *)s)->handle; }

static uint16_t port_of_fd(int fd) {
  struct sockaddr_in6 addr;
  socklen_t len = sizeof addr;
  memset(&addr, 0, sizeof addr);
  if (getsockname(fd, (struct sockaddr *)&addr, &len) != 0)
    return 0;
  return ntohs(addr.sin6_port); /* same offset as sin_port */
}

/* macOS only: true if some other socket on the machine (another process
 * included) holds `port` in the address family `fd` does not use. Such a
 * socket can take loopback datagrams meant for `fd`. That happens once in a
 * few CI runs, when a system daemon happens to hold the port. Linux's
 * dual-stack binding rules out the overlap, so there it is always false. */
static bool port_held_in_other_family(int fd, uint16_t port) {
#ifdef __APPLE__
  struct sockaddr_storage mine;
  socklen_t len = sizeof mine;
  memset(&mine, 0, sizeof mine);
  if (port == 0 || getsockname(fd, (struct sockaddr *)&mine, &len) != 0)
    return false;
  int probe;
  bool held;
  if (mine.ss_family == AF_INET6) {
    struct sockaddr_in a;
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_port = htons(port);
    probe = socket(AF_INET, SOCK_DGRAM, 0);
    held = probe >= 0 && bind(probe, (struct sockaddr *)&a, sizeof a) != 0;
  } else {
    struct sockaddr_in6 a;
    int one = 1;
    memset(&a, 0, sizeof a);
    a.sin6_family = AF_INET6;
    a.sin6_port = htons(port);
    probe = socket(AF_INET6, SOCK_DGRAM, 0);
    if (probe >= 0)
      setsockopt(probe, IPPROTO_IPV6, IPV6_V6ONLY, &one, sizeof one);
    held = probe >= 0 && bind(probe, (struct sockaddr *)&a, sizeof a) != 0;
  }
  if (probe >= 0)
    close(probe);
  return held;
#else
  (void)fd;
  (void)port;
  return false;
#endif
}

static int slot_of_port(int side, uint16_t port) {
  for (int i = 0; i < SLOTS; i++)
    if (g_s[side][i] && g_bound[side][i] == port)
      return i;
  return -1;
}

static void compare_sockets(void) {
  for (int i = 0; i < SLOTS; i++) {
    same_u64(g_s[0][i] != NULL, g_s[1][i] != NULL, "slot open");
    if (!g_s[0][i] || !g_s[1][i])
      continue;
    SocketView *c = (SocketView *)g_s[0][i], *r = (SocketView *)g_s[1][i];
    same_u64(c->port, r->port, "port");
    same_u64(c->is_open, r->is_open, "is_open");
    same_u64((unsigned)c->type, (unsigned)r->type, "type");
    same_bytes(&c->stats, &r->stats, sizeof c->stats, "stats");
  }
}

static void drain_all(void);

static void close_slot(int i) {
  drain_all();
  trace("close slot %d", i);
  g_op = "close";
  BOTH(c_ref_socket_close(g_s[0][i]), socket_close(g_s[1][i]));
  g_s[0][i] = g_s[1][i] = NULL;
  g_pending[i] = 0;
}

/* A port nothing holds right now. */
static uint16_t free_port(void) {
  int fd = socket(AF_INET, SOCK_DGRAM, 0);
  struct sockaddr_in addr;
  memset(&addr, 0, sizeof addr);
  addr.sin_family = AF_INET;
  bind(fd, (struct sockaddr *)&addr, sizeof addr);
  uint16_t port = port_of_fd(fd);
  close(fd);
  return port;
}

static NetAddressType random_type(void) {
  switch (below(8)) {
  case 0:
    return (NetAddressType)(2 + below(5)); /* unknown: IPv4 */
  case 1:
  case 2:
  case 3:
    return NET_ADDR_IPV6;
  default:
    return NET_ADDR_IPV4;
  }
}

/* The destination forms. */
enum { TO_V4, TO_V6, TO_MAPPED, TO_V6_BAD_TYPE };

static NetAddress address_to(int form, uint16_t port) {
  NetAddress a;
  memset(&a, 0x5a, sizeof a);
  a.port = port;
  switch (form) {
  case TO_V4:
    a.type = NET_ADDR_IPV4;
    a.ip4 = htonl(INADDR_LOOPBACK);
    break;
  case TO_V6:
    a.type = NET_ADDR_IPV6;
    memset(a.ip6, 0, 16);
    a.ip6[15] = 1;
    break;
  case TO_MAPPED:
    a.type = NET_ADDR_IPV6;
    memset(a.ip6, 0, 16);
    a.ip6[10] = a.ip6[11] = 0xff;
    a.ip6[12] = 127;
    a.ip6[15] = 1;
    break;
  default:
    /* Not IPv6, so used as IPv4: whatever the first 4 bytes say. */
    a.type = (uint8_t)(2 + below(200));
    a.ip4 = htonl(INADDR_LOOPBACK);
  }
  return a;
}

static bool is_v6(NetSocket *s) {
  return ((SocketView *)s)->type == NET_ADDR_IPV6;
}

/* Whether a datagram the kernel accepted reaches the target socket. */
static bool reaches(int form, NetSocket *target) {
  if (form == TO_V6)
    return is_v6(target); /* ::1 only reaches IPv6 sockets */
  return true;           /* 127.0.0.1, plain or mapped, reaches both */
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

static void send_step(void) {
  int from = (int)below(SLOTS), to = (int)below(SLOTS);
  if (!g_s[0][from] || !g_s[0][to] || !g_s[1][from] || !g_s[1][to])
    return;
  int form = (int)below(4);
  uint32_t size;
  switch (below(20)) {
  case 0:
    size = 0;
    break;
  case 1:
    size = g_pending[to] < 2 ? 9000 + below(60000) : 100; /* some too big */
    break;
  case 2:
    size = 1;
    break;
  default:
    size = 1 + below(1400);
  }
  if (g_pending[to] >= 16)
    return;
  for (uint32_t i = 0; i < size; i++)
    g_data[i] = (uint8_t)rnd();
  NetAddress ac = address_to(form, g_bound[0][to]);
  NetAddress ar = address_to(form, g_bound[1][to]);
  ar.type = ac.type; /* the same unknown type on both sides */
  uint32_t null_arg = below(25);
  bool sc = false, sr = false;
  int before[2] = {queued_bytes(fd_of(g_s[0][to])),
                   queued_bytes(fd_of(g_s[1][to]))};
  g_op = "send";
  BOTH(sc = c_ref_socket_send(null_arg == 0 ? NULL : g_s[0][from],
                              null_arg == 1 ? NULL : &ac,
                              null_arg == 2 ? NULL : g_data, size),
       sr = socket_send(null_arg == 0 ? NULL : g_s[1][from],
                        null_arg == 1 ? NULL : &ar,
                        null_arg == 2 ? NULL : g_data, size));
  same_u64(sc, sr, "send");
  if (sc && sr) {
    int wait_ms = reaches(form, g_s[0][to]) ? 1000 : 20;
    for (int side = 0; side < 2; side++)
      await_delivery(fd_of(g_s[side][to]), before[side], wait_ms);
  }
  if (sc && sr && reaches(form, g_s[0][to]))
    g_pending[to]++;
  trace("send %d->%d form %d size %u sent %d/%d queued C %d->%d R %d->%d "
        "pending %d",
        from, to, form, size, sc, sr, before[0],
        queued_bytes(fd_of(g_s[0][to])), before[1],
        queued_bytes(fd_of(g_s[1][to])), g_pending[to]);
}

/* Waits until both sides agree on whether a datagram is waiting at slot
 * `at`: loopback delivery is not always done when sendto returns. */
static void settle(int at) {
  bool ready[2];
  for (int side = 0; side < 2; side++) {
    struct pollfd p = {fd_of(g_s[side][at]), POLLIN, 0};
    ready[side] = poll(&p, 1, g_pending[at] ? 1000 : 0) > 0;
  }
  for (int side = 0; side < 2; side++)
    if (!ready[side] && ready[!side]) {
      struct pollfd p = {fd_of(g_s[side][at]), POLLIN, 0};
      poll(&p, 1, 1000);
    }
}

static void receive_at(int at, bool drain) {
  if (!g_s[0][at] || !g_s[1][at])
    return;
  uint32_t size;
  switch (drain ? 1 : below(6)) {
  case 0:
    size = below(4); /* 0: refused */
    break;
  case 1:
    size = sizeof g_data;
    break;
  default:
    size = 1 + below(1500);
  }
  settle(at);
  static uint8_t got[2][sizeof g_data];
  NetAddress fc, fr;
  memset(&fc, 0xa5, sizeof fc);
  memset(&fr, 0xa5, sizeof fr);
  uint32_t null_arg = drain ? 30 : below(30);
  int rc = 0, rr = 0;
  g_op = drain ? "drain before close" : "receive";
  BOTH(rc = c_ref_socket_receive(null_arg == 0 ? NULL : g_s[0][at],
                                 null_arg == 1 ? NULL : &fc,
                                 null_arg == 2 ? NULL : got[0], size),
       rr = socket_receive(null_arg == 0 ? NULL : g_s[1][at],
                           null_arg == 1 ? NULL : &fr,
                           null_arg == 2 ? NULL : got[1], size));
  trace("%s at %d size %u null %u got C %d R %d pending %d",
        drain ? "drain" : "receive", at, size, null_arg, rc, rr, g_pending[at]);
  same_u64((unsigned)rc, (unsigned)rr, "received size");
  if (rc > 0 && rc == rr) {
    same_bytes(got[0], got[1], (size_t)rc, "received bytes");
    same_u64(fc.type, fr.type, "sender type");
    same_u64((unsigned)slot_of_port(0, fc.port) + 1,
             (unsigned)slot_of_port(1, fr.port) + 1, "sender slot");
    same_bytes(fc.ip6, fr.ip6, 16, "sender address");
  }
  /* A datagram left the queue (zero-length ones never queue here). */
  if (rc > 0 && g_pending[at])
    g_pending[at]--;
  else if (size && null_arg > 2 && rc == 0 && rr == 0)
    g_pending[at] = 0; /* nothing came after all: both sides agree */
}

static void receive_step(void) { receive_at((int)below(SLOTS), false); }

/* Receives everything still queued anywhere, so no queued datagram names a
 * port that closing a socket frees for reuse (each side's kernel reuses
 * ports in its own order). */
static bool waiting_anywhere(int j) {
  for (int side = 0; side < 2; side++) {
    struct pollfd p = {fd_of(g_s[side][j]), POLLIN, 0};
    if (poll(&p, 1, 0) > 0)
      return true;
  }
  return false;
}

static void drain_all(void) {
  for (int j = 0; j < SLOTS; j++)
    for (int guard = 0; guard < 64 && g_s[0][j] && g_s[1][j] &&
                        (g_pending[j] || waiting_anywhere(j));
         guard++)
      receive_at(j, true);
}

static void step(void) {
  switch (below(16)) {
  case 0:
  case 1: {
    int i = (int)below(SLOTS);
    if (g_s[0][i] || g_s[1][i])
      break;
    NetAddressType type = random_type();
    bool plain = below(4) == 0;
    NetSocket *sc = NULL, *sr = NULL;
    g_op = "create";
    if (plain && type == NET_ADDR_IPV4)
      BOTH(sc = c_ref_socket_create(0), sr = socket_create(0));
    else
      BOTH(sc = c_ref_socket_create_typed(0, type),
           sr = socket_create_typed(0, type));
    same_u64(sc != NULL, sr != NULL, "created");
    g_s[0][i] = sc;
    g_s[1][i] = sr;
    g_bound[0][i] = sc ? port_of_fd(fd_of(sc)) : 0;
    g_bound[1][i] = sr ? port_of_fd(fd_of(sr)) : 0;
    g_pending[i] = 0;
    /* macOS can give an IPv4 socket and an IPv6 socket the same ephemeral
     * port (Linux's dual-stack binding prevents it), including the port of
     * the driver's own dual-stack blocker socket. On one side only, that
     * would make a sender ambiguous and let a datagram reach a different
     * socket, so a socket whose port clashes is closed again on both sides.
     * Nothing has been sent to it yet. */
    /* Both sides share one kernel, so the check spans both: a C-side IPv6
     * socket and a Rust-side IPv4 socket on the same port number would let
     * a C datagram reach the Rust socket. */
    bool clash = g_bound[0][i] == g_blocker_port ||
                 g_bound[1][i] == g_blocker_port;
    for (int j = 0; j < SLOTS; j++)
      for (int side = 0; side < 2; side++)
        for (int other = 0; other < 2; other++)
          if (!(j == i && other == side) && g_s[other][j] &&
              g_bound[side][i] && g_bound[other][j] == g_bound[side][i])
            clash = true;
    if ((sc && port_held_in_other_family(fd_of(sc), g_bound[0][i])) ||
        (sr && port_held_in_other_family(fd_of(sr), g_bound[1][i])))
      clash = true;
    trace("create slot %d type %d ports C %u R %u%s", i, (int)type,
          g_bound[0][i], g_bound[1][i], clash ? " (clash)" : "");
    if (clash) {
      g_op = "close after port clash";
      BOTH(c_ref_socket_close(sc), socket_close(sr));
      g_s[0][i] = g_s[1][i] = NULL;
      g_bound[0][i] = g_bound[1][i] = 0;
    }
    break;
  }
  case 2: {
    /* The port the driver's own socket holds. */
    NetAddressType type = random_type();
    NetSocket *sc = NULL, *sr = NULL;
    g_op = "create on busy port";
    BOTH(sc = c_ref_socket_create_typed(g_blocker_port, type),
         sr = socket_create_typed(g_blocker_port, type));
    same_u64(sc != NULL, sr != NULL, "created on busy port");
    BOTH(c_ref_socket_close(sc), socket_close(sr));
    break;
  }
  case 3: {
    /* A fixed free port: each side binds it, then lets it go. */
    if (below(3))
      break;
    NetAddressType type = random_type();
    uint16_t port = free_port();
    NetSocket *sc = NULL, *sr = NULL;
    g_op = "create on fixed port";
    BOTH((sc = c_ref_socket_create_typed(port, type), c_ref_socket_close(sc)),
         (sr = socket_create_typed(port, type), socket_close(sr)));
    same_u64(sc != NULL, sr != NULL, "created on fixed port");
    break;
  }
  case 4: {
    int i = (int)below(SLOTS);
    if (below(10) == 0) {
      g_op = "close null";
      BOTH(c_ref_socket_close(NULL), socket_close(NULL));
    } else if (g_s[0][i] || g_s[1][i]) {
      close_slot(i);
    }
    break;
  }
  case 5:
  case 6:
  case 7:
  case 8:
  case 9:
    send_step();
    break;
  case 10:
  case 11:
  case 12:
  case 13:
    receive_step();
    break;
  case 14: {
    int i = (int)below(SLOTS);
    NetSocketStats c, r;
    memset(&c, 0x77, sizeof c);
    memset(&r, 0x77, sizeof r);
    bool null_stats = below(8) == 0;
    g_op = "stats";
    BOTH(c_ref_socket_get_stats(g_s[0][i], null_stats ? NULL : &c),
         socket_get_stats(g_s[1][i], null_stats ? NULL : &r));
    same_bytes(&c, &r, sizeof c, "stats copy");
    break;
  }
  case 15: {
    int e = below(4) ? (int)below(140) : (int)rnd();
    char tc[256], tr[256];
    g_op = "error text";
    BOTH((errno = e, snprintf(tc, sizeof tc, "%s", c_ref_socket_get_error())),
         (errno = e, snprintf(tr, sizeof tr, "%s", socket_get_error())));
    same_bytes(tc, tr, strlen(tc) + 1, "error text");
    break;
  }
  }
  compare_sockets();
}

int main(void) {
  /* Holds a port, so binds to it fail on both sides. */
  g_blocker = socket(AF_INET6, SOCK_DGRAM, 0);
  int no = 0;
  setsockopt(g_blocker, IPPROTO_IPV6, IPV6_V6ONLY, &no, sizeof no);
  struct sockaddr_in6 any;
  memset(&any, 0, sizeof any);
  any.sin6_family = AF_INET6;
  if (bind(g_blocker, (struct sockaddr *)&any, sizeof any) != 0) {
    fprintf(stderr, "cannot bind the blocker socket\n");
    return 1;
  }
  g_blocker_port = port_of_fd(g_blocker);

  const uint32_t seeds = 60, steps = 1500;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 77;
    g_trace_count = 0;
    for (g_step = 0; g_step < steps; g_step++)
      step();
    for (int i = 0; i < SLOTS; i++)
      if (g_s[0][i] || g_s[1][i])
        close_slot(i);
    compare_sockets();
  }
  close(g_blocker);
  printf("socket parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
