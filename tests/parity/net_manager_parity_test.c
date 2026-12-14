/*
 * net_manager_parity_test.c
 *
 * Runs the original C network manager (src/engine/network/network_manager.c)
 * and the Rust port (libengine_rs, rust/engine_net_manager) side by side on
 * the same random operation sequences over loopback: server start and stop,
 * client connect (good, bad and IPv6 addresses), disconnect, backups and
 * failover, sends of every size (fragmented above one packet), broadcasts,
 * updates with every kind of time step (heartbeats, timeouts), and the RPC
 * and replication calls that come back into the manager. The driver's own
 * "raw" sockets play the clients of a server and the servers of a client:
 * they send crafted datagrams (CONNECT, DISCONNECT, HEARTBEAT, AUTH_RESPONSE,
 * RPC, SNAPSHOT, SNAPSHOT_ACK, ENTITY_DESTROY, fragments, compressed packets,
 * junk) and read everything the managers send.
 *
 * Compared after every step: each return value, every datagram each raw
 * socket received (bytes and order), the client count and list, connection
 * state and id, replication statistics, every RPC handler call, and every
 * log line (level, category and formatted text).
 *
 * The C side is a whole C world: the build renames the C originals of the
 * manager, socket.c, packet.c, rpc_system.c and network_replication.c
 * together (c_ref_*), so the C manager calls the C RPC system, which calls
 * the C manager back. The Rust side is all Rust. No state is shared between
 * the two (the fragment id counter, the RPC registry, replication aside).
 * errno is process-wide, so each step gives both sides the errno it started
 * with (see BOTH).
 *
 * Ports: each side has its own sockets, so their ports differ. The driver
 * hands out fixed ports from slots (slot k is port BASE + 2k on the C side
 * and BASE + 2k + 1 on the Rust side), including for the client socket the
 * manager binds to port 0: the driver defines bind() and gives such a bind
 * the next slot's port. Slots are taken in lockstep, so a port names the
 * same endpoint on both sides, no port is reused within a run, and log lines
 * are compared with each port replaced by its slot ("#k").
 *
 * Time is the driver's: it defines clock_gettime, so both sides stamp the
 * same timestamps into their packets.
 *
 * Each seed runs in a forked child, so the managers' process-wide state
 * (backups, failover index) starts fresh per seed.
 */

#include "include/core/logger.h"
#include "include/network/network_manager.h"
#include "include/network/network_replication.h"
#include "include/network/network_types.h"
#include "include/network/rpc_system.h"

#include "loopback_barrier.h"

#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* glibc defines RTLD_NEXT only with _GNU_SOURCE, which would also change
 * bind's declared parameter type to a transparent union. */
#ifndef RTLD_NEXT
#define RTLD_NEXT ((void *)-1l)
#endif

/* ---- the original C world, renamed by the build ---- */
int c_ref_network_server_start(const char *, uint16_t, uint32_t, const char *);
int c_ref_network_server_stop(void);
int c_ref_network_server_broadcast(PacketType, const void *, size_t);
int c_ref_network_server_send_to_client(uint32_t, PacketType, const void *,
                                        size_t);
uint32_t c_ref_network_server_get_client_count(void);
int c_ref_network_server_get_clients(uint32_t *, size_t);
int c_ref_network_client_connect(const char *, uint16_t, const char *,
                                 const char *);
int c_ref_network_client_disconnect(void);
int c_ref_network_client_send(PacketType, const void *, size_t);
bool c_ref_network_client_is_connected(void);
uint32_t c_ref_network_client_get_id(void);
void c_ref_network_client_add_backup(const char *, uint16_t);
int c_ref_network_update(float);
const char *c_ref_network_get_error_string(int);
bool c_ref_network_is_valid_address(const char *);
bool c_ref_network_is_valid_port(uint16_t);
uint32_t c_ref_network_get_local_ip(void);
void c_ref_rpc_register(const char *, RPCHandler);
void c_ref_rpc_send(const char *, void *, uint32_t);
void c_ref_rpc_send_reliable(const char *, void *, uint32_t);
void c_ref_rpc_broadcast(const char *, void *, uint32_t);
void c_ref_rpc_send_to_client(uint32_t, const char *, void *, uint32_t);
bool c_ref_network_replication_init(bool, uint32_t, bool);
uint32_t c_ref_network_replication_add_entity(uint32_t, bool);
void c_ref_network_replication_set_entity_position(uint32_t, float, float,
                                                   float);
void c_ref_network_replication_update(float);
void c_ref_network_replication_get_statistics(uint32_t *, uint32_t *,
                                              uint32_t *, bool *);

typedef struct {
  int (*server_start)(const char *, uint16_t, uint32_t, const char *);
  int (*server_stop)(void);
  int (*broadcast)(PacketType, const void *, size_t);
  int (*send_to_client)(uint32_t, PacketType, const void *, size_t);
  uint32_t (*client_count)(void);
  int (*get_clients)(uint32_t *, size_t);
  int (*connect)(const char *, uint16_t, const char *, const char *);
  int (*disconnect)(void);
  int (*client_send)(PacketType, const void *, size_t);
  bool (*is_connected)(void);
  uint32_t (*get_id)(void);
  void (*add_backup)(const char *, uint16_t);
  int (*update)(float);
  const char *(*error_string)(int);
  bool (*valid_address)(const char *);
  bool (*valid_port)(uint16_t);
  uint32_t (*local_ip)(void);
  void (*rpc_register)(const char *, RPCHandler);
  void (*rpc_send)(const char *, void *, uint32_t);
  void (*rpc_send_reliable)(const char *, void *, uint32_t);
  void (*rpc_broadcast)(const char *, void *, uint32_t);
  void (*rpc_send_to_client)(uint32_t, const char *, void *, uint32_t);
  bool (*repl_init)(bool, uint32_t, bool);
  uint32_t (*repl_add)(uint32_t, bool);
  void (*repl_pos)(uint32_t, float, float, float);
  void (*repl_update)(float);
  void (*repl_stats)(uint32_t *, uint32_t *, uint32_t *, bool *);
} Api;

static const Api g_api[2] = {
    {c_ref_network_server_start, c_ref_network_server_stop,
     c_ref_network_server_broadcast, c_ref_network_server_send_to_client,
     c_ref_network_server_get_client_count, c_ref_network_server_get_clients,
     c_ref_network_client_connect, c_ref_network_client_disconnect,
     c_ref_network_client_send, c_ref_network_client_is_connected,
     c_ref_network_client_get_id, c_ref_network_client_add_backup,
     c_ref_network_update, c_ref_network_get_error_string,
     c_ref_network_is_valid_address, c_ref_network_is_valid_port,
     c_ref_network_get_local_ip, c_ref_rpc_register, c_ref_rpc_send,
     c_ref_rpc_send_reliable, c_ref_rpc_broadcast, c_ref_rpc_send_to_client,
     c_ref_network_replication_init, c_ref_network_replication_add_entity,
     c_ref_network_replication_set_entity_position,
     c_ref_network_replication_update,
     c_ref_network_replication_get_statistics},
    {network_server_start, network_server_stop, network_server_broadcast,
     network_server_send_to_client, network_server_get_client_count,
     network_server_get_clients, network_client_connect,
     network_client_disconnect, network_client_send,
     network_client_is_connected, network_client_get_id,
     network_client_add_backup, network_update, network_get_error_string,
     network_is_valid_address, network_is_valid_port, network_get_local_ip,
     rpc_register, rpc_send, rpc_send_reliable, rpc_broadcast,
     rpc_send_to_client, network_replication_init,
     network_replication_add_entity, network_replication_set_entity_position,
     network_replication_update, network_replication_get_statistics},
};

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

static void same_str(const char *c, const char *r, const char *what) {
  g_checks++;
  if (strcmp(c ? c : "(null)", r ? r : "(null)") != 0) {
    g_fail++;
    if (g_fail <= 30)
      fprintf(stderr,
              "MISMATCH seed %u step %u (%s) %s: C \"%s\", Rust \"%s\"\n",
              g_seed, g_step, g_op, what, c ? c : "(null)",
              r ? r : "(null)");
  }
}

static uint64_t fnv(uint64_t h, const void *data, size_t n) {
  const uint8_t *p = (const uint8_t *)data;
  if (!h)
    h = 1469598103934665603ull;
  for (size_t i = 0; i < n; i++)
    h = (h ^ p[i]) * 1099511628211ull;
  return h;
}

/* ---- sides ---- */
static int g_side;
static bool g_in_world;
/* Runs the statement once per side, C first. Random choices are made
 * before it, never inside, so both sides get the same arguments.
 *
 * errno is one process-wide value, so whatever the C side's calls leave in
 * it would be what the Rust side starts from (network_get_error_string is
 * strerror(errno)). Each side starts from the errno the step began with.
 * This matters on macOS, where the libc calls the C side makes after its
 * error_string (valid_address's address parsing) can leave ENXIO, so the
 * Rust side read "Device not configured" where C read "Resource temporarily
 * unavailable"; glibc leaves errno alone there. */
#define BOTH(...)                                                              \
  do {                                                                         \
    const int both_errno = errno;                                              \
    g_in_world = true;                                                         \
    for (g_side = 0; g_side < 2; g_side++) {                                   \
      const Api *api = &g_api[g_side];                                         \
      (void)api;                                                               \
      errno = both_errno;                                                      \
      __VA_ARGS__;                                                             \
    }                                                                          \
    g_in_world = false;                                                        \
  } while (0)

/* ---- the clock: both sides read the driver's ---- */
static struct timespec g_now = {1000, 0};

int clock_gettime(clockid_t clock_id, struct timespec *tp) {
  (void)clock_id;
  *tp = g_now;
  return 0;
}

static void advance(uint32_t ms) {
  long long nsec = (long long)g_now.tv_nsec + (long long)(ms % 1000) * 1000000;
  g_now.tv_sec += ms / 1000 + nsec / 1000000000;
  g_now.tv_nsec = (long)(nsec % 1000000000);
}

/* ---- ports: slot k is BASE + 2k (C) and BASE + 2k + 1 (Rust) ---- */
#define PORT_BASE 20000
#define PORT_SLOTS 5000
static uint32_t g_slot[2];

static uint16_t next_port(int side) {
  return (uint16_t)(PORT_BASE + 2 * (g_slot[side]++ % PORT_SLOTS) + side);
}

/* A bind to port 0 made by either side's code (the manager's client socket)
 * gets the next slot's port instead of the OS's choice. */
typedef int (*bind_fn)(int, const struct sockaddr *, socklen_t);

int bind(int fd, const struct sockaddr *addr, socklen_t len) {
  static bind_fn real;
  if (!real)
    real = (bind_fn)dlsym(RTLD_NEXT, "bind");
  if (g_in_world && addr && addr->sa_family == AF_INET &&
      len >= (socklen_t)sizeof(struct sockaddr_in) &&
      ((const struct sockaddr_in *)addr)->sin_port == 0) {
    struct sockaddr_in a;
    memcpy(&a, addr, sizeof a);
    a.sin_port = htons(next_port(g_side));
    return real(fd, (const struct sockaddr *)&a, sizeof a);
  }
  if (g_in_world && addr && addr->sa_family == AF_INET6 &&
      len >= (socklen_t)sizeof(struct sockaddr_in6) &&
      ((const struct sockaddr_in6 *)addr)->sin6_port == 0) {
    struct sockaddr_in6 a;
    memcpy(&a, addr, sizeof a);
    a.sin6_port = htons(next_port(g_side));
    return real(fd, (const struct sockaddr *)&a, sizeof a);
  }
  return real(fd, addr, len);
}

/* ---- what each side did: logs and RPC handler calls ---- */
typedef struct {
  uint64_t log_hash, handler_hash;
  unsigned logs, handlers;
  char last_log[256];
} Record;
static Record g_rec[2];

/* Replaces every number that is one of this side's slot ports with #slot. */
static void normalize_ports(const char *in, char *out, size_t cap, int side) {
  size_t o = 0;
  for (const char *p = in; *p && o + 12 < cap;) {
    if (*p >= '0' && *p <= '9') {
      const char *q = p;
      unsigned long v = 0;
      while (*q >= '0' && *q <= '9' && q - p < 9)
        v = v * 10 + (unsigned long)(*q++ - '0');
      if (v >= PORT_BASE && v < PORT_BASE + 2 * PORT_SLOTS &&
          (v - PORT_BASE) % 2 == (unsigned long)side)
        o += (size_t)snprintf(out + o, cap - o, "#%lu",
                              (v - PORT_BASE) / 2);
      else
        for (const char *r = p; r < q; r++)
          out[o++] = *r;
      p = q;
    } else {
      out[o++] = *p++;
    }
  }
  out[o] = '\0';
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)file;
  (void)line;
  (void)function;
  char text[512], norm[600];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  normalize_ports(text, norm, sizeof norm, g_side);
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, norm, strlen(norm) + 1);
  rec->logs++;
  snprintf(rec->last_log, sizeof rec->last_log, "%s", norm);
}

static void handler_call(int tag, uint32_t sender_id, uint32_t request_id,
                         void *data, uint32_t size) {
  Record *rec = &g_rec[g_side];
  uint32_t fields[4] = {(uint32_t)tag, sender_id, request_id, size};
  rec->handler_hash = fnv(rec->handler_hash, fields, sizeof fields);
  if (data && size)
    rec->handler_hash = fnv(rec->handler_hash, data, size);
  rec->handlers++;
}

static void on_ping(uint32_t s, uint32_t r, void *d, uint32_t n) {
  handler_call(1, s, r, d, n);
}
static void on_pong(uint32_t s, uint32_t r, void *d, uint32_t n) {
  handler_call(2, s, r, d, n);
}

/* ---- the driver's raw sockets ---- */
#define RAW_CLIENTS 8
#define RAW_SERVERS 3
typedef struct {
  int fd[2];
  uint16_t port[2];
} Raw;
static Raw g_cli[RAW_CLIENTS], g_srv[RAW_SERVERS];
static uint16_t g_server_port[2];         /* port of the last server start */
static struct sockaddr_in g_client_at[2]; /* last source seen by a raw server */
static bool g_client_known[2];

static void raw_open(Raw *r, const char *ip) {
  for (int side = 0; side < 2; side++) {
    int fd = socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) {
      perror("socket");
      exit(2);
    }
    struct sockaddr_in a;
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_port = htons(next_port(side));
    inet_pton(AF_INET, ip, &a.sin_addr);
    if (bind(fd, (struct sockaddr *)&a, sizeof a) != 0) {
      /* Only 127.0.0.1 exists on some systems (macOS): same on both sides. */
      inet_pton(AF_INET, "127.0.0.1", &a.sin_addr);
      if (bind(fd, (struct sockaddr *)&a, sizeof a) != 0) {
        perror("bind");
        exit(2);
      }
    }
    fcntl(fd, F_SETFL, fcntl(fd, F_GETFL, 0) | O_NONBLOCK);
    r->fd[side] = fd;
    r->port[side] = ntohs(a.sin_port);
  }
}

static void raw_send(int fd, const struct sockaddr_in *to, const void *data,
                     size_t n) {
  if (sendto(fd, data, n, 0, (const struct sockaddr *)to, sizeof *to) < 0 &&
      errno != ECONNREFUSED)
    perror("raw sendto");
}

static struct sockaddr_in loopback_port(uint16_t port) {
  struct sockaddr_in a;
  memset(&a, 0, sizeof a);
  a.sin_family = AF_INET;
  a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  a.sin_port = htons(port);
  return a;
}

/* Reads every datagram waiting on every raw socket, on both sides, and
 * compares them in order. A raw server learns the client's address. */
static void drain_and_compare(void) {
  loopback_barrier();
  Raw *all[RAW_CLIENTS + RAW_SERVERS];
  for (int i = 0; i < RAW_CLIENTS; i++)
    all[i] = &g_cli[i];
  for (int i = 0; i < RAW_SERVERS; i++)
    all[RAW_CLIENTS + i] = &g_srv[i];
  for (int i = 0; i < RAW_CLIENTS + RAW_SERVERS; i++) {
    for (;;) {
      uint8_t buf[2][2048];
      ssize_t n[2];
      for (int side = 0; side < 2; side++) {
        struct sockaddr_in from;
        socklen_t len = sizeof from;
        n[side] = recvfrom(all[i]->fd[side], buf[side], sizeof buf[side], 0,
                           (struct sockaddr *)&from, &len);
        if (n[side] >= 0 && i >= RAW_CLIENTS) {
          g_client_at[side] = from;
          g_client_known[side] = true;
        }
      }
      if (n[0] < 0 && n[1] < 0)
        break;
      same_u64((unsigned long long)n[0], (unsigned long long)n[1],
               i < RAW_CLIENTS ? "datagram size (raw client)"
                               : "datagram size (raw server)");
      if (n[0] > 0 && n[0] == n[1]) {
        g_checks++;
        if (memcmp(buf[0], buf[1], (size_t)n[0]) != 0) {
          size_t k = 0;
          while (buf[0][k] == buf[1][k])
            k++;
          report("datagram bytes (first difference at offset)", k, k);
        }
      }
      if (n[0] < 0 || n[1] < 0)
        break;
    }
  }
}

/* ---- crafted datagrams ---- */
typedef struct {
  uint8_t b[8192]; /* big enough for a snapshot that is sent as fragments */
  size_t n;
} Dg;

static void dg_init(Dg *d, uint8_t type, uint8_t flags) {
  memset(d, 0, sizeof *d);
  PacketHeader h;
  memset(&h, 0, sizeof h);
  h.packet_id = rnd() & 0xff;
  h.type = type;
  h.flags = flags;
  h.sequence = (uint16_t)below(100);
  h.timestamp = (uint32_t)below(100000);
  memcpy(d->b, &h, sizeof h);
  d->n = sizeof h;
}
static void put_u8(Dg *d, uint8_t v) { d->b[d->n++] = v; }
static void put_u16(Dg *d, uint16_t v) {
  put_u8(d, (uint8_t)(v >> 8));
  put_u8(d, (uint8_t)v);
}
static void put_u32(Dg *d, uint32_t v) {
  put_u16(d, (uint16_t)(v >> 16));
  put_u16(d, (uint16_t)v);
}
static void put_bytes(Dg *d, const void *p, size_t n) {
  memcpy(d->b + d->n, p, n);
  d->n += n;
}
static void put_str(Dg *d, const char *s) {
  put_u8(d, (uint8_t)strlen(s));
  put_bytes(d, s, strlen(s));
}
static void dg_finish(Dg *d) {
  uint16_t size = (uint16_t)(d->n - sizeof(PacketHeader));
  memcpy(d->b + offsetof(PacketHeader, data_size), &size, 2);
}

/* Random payload bytes with runs, so compression has work to do. */
static void fill(uint8_t *p, size_t n) {
  size_t i = 0;
  while (i < n) {
    uint8_t v = (uint8_t)rnd();
    size_t run = below(3) == 0 ? 1 + below(40) : 1;
    for (size_t k = 0; k < run && i < n; k++)
      p[i++] = v;
  }
}

/* Rewrites a datagram's payload with packet.c's RLE and sets the flag. */
static void dg_compress(Dg *d) {
  uint8_t out[sizeof d->b + sizeof d->b / 64];
  size_t o = 0, i = sizeof(PacketHeader), end = d->n;
  while (i < end) {
    size_t run = 1;
    while (i + run < end && run < 129 && d->b[i + run] == d->b[i])
      run++;
    if (run >= 2) {
      out[o++] = (uint8_t)(run - 2 + 128);
      out[o++] = d->b[i];
      i += run;
    } else {
      size_t lit = 0;
      while (i + lit < end && lit < 128 &&
             !(i + lit + 1 < end && d->b[i + lit] == d->b[i + lit + 1]))
        lit++;
      if (lit == 0)
        lit = 1;
      out[o++] = (uint8_t)(lit - 1);
      memcpy(out + o, d->b + i, lit);
      o += lit;
      i += lit;
    }
  }
  memcpy(d->b + sizeof(PacketHeader), out, o);
  d->n = sizeof(PacketHeader) + o;
  d->b[offsetof(PacketHeader, flags)] |= 2; /* NET_PACKET_FLAG_COMPRESSED */
  dg_finish(d);
}

static const char *const k_rpc_names[] = {"ping", "pong", "nope", "__ACK__",
                                          "__RESPONSE__"};

static void body_rpc(Dg *d) {
  uint8_t flags = (uint8_t)below(4);
  put_u8(d, flags);
  put_str(d, k_rpc_names[below(5)]);
  put_u32(d, below(4) == 0 ? 0 : 1 + below(20));
  if (below(8) == 0)
    return; /* no data size: a malformed RPC */
  uint16_t size = (uint16_t)below(below(4) == 0 ? 1100 : 40);
  put_u16(d, size);
  uint8_t data[1100];
  fill(data, size);
  size_t room = sizeof d->b - d->n;
  put_bytes(d, data, size < room ? size : room);
}

static void body_snapshot(Dg *d, unsigned max_entities) {
  put_u8(d, (uint8_t)below(4));
  put_u16(d, (uint16_t)below(500));
  put_u32(d, below(100000));
  unsigned count = below(max_entities + 1);
  for (unsigned e = 0; e < count; e++) {
    put_u32(d, 1 + below(12));
    put_u32(d, below(4));
    put_u32(d, below(50));
    float pos[3] = {(float)below(100), (float)below(100) * 0.5f, -1.25f};
    put_bytes(d, pos, sizeof pos);
    put_u32(d, rnd());
    uint16_t ds = (uint16_t)below(below(10) == 0 ? 70 : 9);
    put_u16(d, ds);
    if (ds <= 64) {
      uint8_t fd[64];
      fill(fd, ds);
      put_bytes(d, fd, ds);
    }
  }
  if (below(10) == 0)
    put_u8(d, 0xee); /* trailing junk: decoding fails */
}

/* A datagram a client would send to the server. */
static void craft_to_server(Dg *d) {
  static const char *const names[] = {"alice", "bob", "carol", "",
                                      "a-very-long-user-name-that-goes-past-"
                                      "the-sixty-four-byte-limit-of-the-slot"};
  switch (below(12)) {
  case 0:
  case 1:
  case 2:
    dg_init(d, PACKET_TYPE_CONNECT, 0);
    put_str(d, names[below(5)]);
    if (below(2))
      put_str(d, "pw");
    break;
  case 3:
    dg_init(d, PACKET_TYPE_CONNECT, 0); /* no user name */
    break;
  case 4:
    dg_init(d, PACKET_TYPE_DISCONNECT, 0);
    put_u32(d, below(5));
    break;
  case 5:
    dg_init(d, PACKET_TYPE_HEARTBEAT, 0);
    break;
  case 6:
  case 7:
    dg_init(d, below(4) ? PACKET_TYPE_RPC : PACKET_TYPE_RPC_ACK, 0);
    body_rpc(d);
    break;
  case 8:
    dg_init(d, PACKET_TYPE_SNAPSHOT_ACK, 0);
    if (below(5))
      put_u16(d, (uint16_t)below(10));
    break;
  case 9:
    dg_init(d, (uint8_t)below(30), 0);
    put_u32(d, rnd());
    break;
  default:
    dg_init(d, PACKET_TYPE_CHAT, 0);
    {
      uint8_t data[300];
      size_t n = below(sizeof data);
      fill(data, n);
      put_bytes(d, data, n);
    }
    break;
  }
  dg_finish(d);
}

/* A datagram a server would send to the client. */
static void craft_to_client(Dg *d) {
  static const char *const msgs[] = {"Connected", "Server full", ""};
  switch (below(10)) {
  case 0:
  case 1:
  case 2:
    dg_init(d, PACKET_TYPE_AUTH_RESPONSE, 0);
    put_u32(d, below(4) ? 1 + below(9) : 0);
    put_u8(d, below(4) ? 1 : 0);
    if (below(8))
      put_str(d, msgs[below(3)]);
    break;
  case 3:
  case 4:
    dg_init(d, below(4) ? PACKET_TYPE_RPC : PACKET_TYPE_RPC_ACK, 0);
    body_rpc(d);
    break;
  case 5:
  case 6:
    dg_init(d, PACKET_TYPE_SNAPSHOT, 0);
    body_snapshot(d, 4);
    break;
  case 7:
    dg_init(d, PACKET_TYPE_ENTITY_DESTROY, 0);
    if (below(6))
      put_u32(d, 1 + below(12));
    break;
  case 8:
    dg_init(d, PACKET_TYPE_DISCONNECT, 0);
    put_u32(d, below(4));
    break;
  default:
    dg_init(d, (uint8_t)below(30), 0);
    put_u32(d, rnd());
    break;
  }
  dg_finish(d);
}

/* Sends `body` (a payload without its header) as fragments of `type`, with
 * fragments dropped, duplicated or reordered now and then. */
static void send_fragments(int fd[2], struct sockaddr_in to[2], uint8_t type,
                           const uint8_t *body, uint32_t size, bool junk) {
  enum { CHUNK = 1374 };
  uint16_t id = (uint16_t)below(4);
  uint16_t count = (uint16_t)((size + CHUNK - 1) / CHUNK);
  uint16_t order[40];
  unsigned n = 0;
  for (uint16_t i = 0; i < count && n < 40; i++)
    order[n++] = i;
  if (n > 1 && below(4) == 0) { /* reorder */
    uint16_t t = order[0];
    order[0] = order[n - 1];
    order[n - 1] = t;
  }
  if (n > 0 && below(6) == 0)
    order[n - 1] = order[0]; /* duplicate one, lose another */
  for (unsigned k = 0; k < n; k++) {
    uint16_t i = order[k];
    Dg d;
    dg_init(&d, type, 4); /* NET_PACKET_FLAG_FRAGMENT */
    put_u16(&d, id);
    put_u16(&d, junk && below(2) ? (uint16_t)(count + below(3)) : i);
    put_u16(&d, junk && below(3) == 0 ? (uint16_t)(below(2) ? 0 : 40) : count);
    put_u32(&d, junk && below(3) == 0 ? 60000 : size);
    uint32_t off = (uint32_t)i * CHUNK;
    uint32_t len = size - off < CHUNK ? size - off : CHUNK;
    put_bytes(&d, body + off, len);
    dg_finish(&d);
    if (below(5) == 0)
      dg_compress(&d);
    for (int side = 0; side < 2; side++)
      raw_send(fd[side], &to[side], d.b, d.n);
  }
}

/* ---- observable state, compared after every step ---- */
static void compare_state(void) {
  uint32_t count[2], ids[2][MAX_CLIENTS + 1], id[2];
  int listed[2];
  bool conn[2], comp[2];
  uint32_t ents[2], states[2], seq[2];
  BOTH({
    count[g_side] = api->client_count();
    memset(ids[g_side], 0, sizeof ids[g_side]);
    listed[g_side] = api->get_clients(ids[g_side], MAX_CLIENTS + 1);
    conn[g_side] = api->is_connected();
    id[g_side] = api->get_id();
    api->repl_stats(&ents[g_side], &states[g_side], &seq[g_side],
                    &comp[g_side]);
  });
  same_u64(count[0], count[1], "client count");
  same_u64((unsigned long long)listed[0], (unsigned long long)listed[1],
           "listed clients");
  g_checks++;
  if (memcmp(ids[0], ids[1], sizeof ids[0]) != 0)
    report("client ids", ids[0][0], ids[1][0]);
  same_u64(conn[0], conn[1], "client connected");
  same_u64(id[0], id[1], "client id");
  same_u64(ents[0], ents[1], "replication server entities");
  same_u64(states[0], states[1], "replication client states");
  same_u64(seq[0], seq[1], "replication last sequence");
  same_u64(comp[0], comp[1], "replication compression");
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  if (g_rec[0].log_hash != g_rec[1].log_hash)
    same_str(g_rec[0].last_log, g_rec[1].last_log, "log text (last line)");
  same_u64(g_rec[0].log_hash, g_rec[1].log_hash, "log hash");
  same_u64(g_rec[0].handlers, g_rec[1].handlers, "RPC handler calls");
  same_u64(g_rec[0].handler_hash, g_rec[1].handler_hash, "RPC handler hash");
}

static void register_handlers(void) {
  BOTH({
    api->rpc_register("ping", on_ping);
    api->rpc_register("pong", on_pong);
  });
}

/* ---- one random step ---- */
static void step(void) {
  int rc[2];
  advance(below(4) == 0 ? below(3000) : below(40));

  switch (below(30)) {
  case 0: { /* server start */
    g_op = "server_start";
    uint32_t max = below(100);
    int which = below(10);
    const char *name = below(2) ? "srv" : NULL;
    BOTH({
      /* 1 in 10: a port a raw socket holds, so the bind fails. */
      uint16_t port = which == 0 ? g_cli[0].port[g_side] : next_port(g_side);
      rc[g_side] = api->server_start(name, port, max, NULL);
      if (rc[g_side] == 0)
        g_server_port[g_side] = port;
    });
    same_u64((unsigned)rc[0], (unsigned)rc[1], "server_start");
    if (rc[0] == 0)
      register_handlers();
    break;
  }
  case 1:
    g_op = "server_stop";
    BOTH(rc[g_side] = api->server_stop());
    same_u64((unsigned)rc[0], (unsigned)rc[1], "server_stop");
    break;
  case 2:
  case 3: { /* client connect */
    g_op = "client_connect";
    int addr = below(12), srv = below(RAW_SERVERS), user = below(6),
        pass = below(4);
    static const char *const users[] = {"bob", "eve", "", NULL, "zed",
                                        "a-very-long-user-name-that-goes-past-"
                                        "the-sixty-four-byte-limit-of-it"};
    static const char *const passes[] = {NULL, "", "pw", "secret"};
    BOTH({
      const char *a = addr < 8   ? "127.0.0.1"
                      : addr == 8 ? "::1"
                      : addr == 9 ? "not an address"
                      : addr == 10 ? "255.255.255.255"
                                   : NULL;
      rc[g_side] = api->connect(a, g_srv[srv].port[g_side], users[user],
                                passes[pass]);
    });
    same_u64((unsigned)rc[0], (unsigned)rc[1], "client_connect");
    if (rc[0] == 0)
      register_handlers();
    break;
  }
  case 4:
    g_op = "client_disconnect";
    BOTH(rc[g_side] = api->disconnect());
    same_u64((unsigned)rc[0], (unsigned)rc[1], "client_disconnect");
    break;
  case 5: { /* backup server */
    g_op = "add_backup";
    int which = below(6), srv = below(RAW_SERVERS);
    BOTH(api->add_backup(which < 4    ? "127.0.0.1"
                         : which == 4 ? "bad backup"
                                      : NULL,
                         g_srv[srv].port[g_side]));
    break;
  }
  case 6:
  case 7:
  case 8: { /* sends from the manager */
    g_op = "send";
    uint8_t data[6000];
    size_t size = below(3) == 0 ? below(sizeof data) : below(200);
    fill(data, size);
    PacketType type = (PacketType)below(25);
    int kind = below(3);
    uint32_t to = below(8);
    const void *p = below(12) ? data : NULL;
    BOTH(rc[g_side] = kind == 0   ? api->client_send(type, p, size)
                      : kind == 1 ? api->send_to_client(to, type, p, size)
                                  : api->broadcast(type, p, size));
    same_u64((unsigned)rc[0], (unsigned)rc[1], "send");
    break;
  }
  case 9:
  case 10:
  case 11: { /* update */
    g_op = "update";
    static const float steps[] = {0.0f,  0.016f, 0.1f, 0.5f, 1.25f,
                                  2.5f,  4.99f,  5.0f, 6.0f, 10.0f,
                                  10.5f, 3.3f};
    float dt = steps[below(12)];
    BOTH(rc[g_side] = api->update(dt));
    same_u64((unsigned)rc[0], (unsigned)rc[1], "update");
    break;
  }
  case 12:
  case 13:
  case 14:
  case 15: { /* a raw client sends to the server */
    g_op = "raw client -> server";
    Dg d;
    craft_to_server(&d);
    if (below(6) == 0)
      dg_compress(&d);
    if (below(30) == 0)
      d.n = below(16); /* too short for a header */
    int c = below(RAW_CLIENTS);
    for (int side = 0; side < 2; side++) {
      struct sockaddr_in to = loopback_port(g_server_port[side]);
      raw_send(g_cli[c].fd[side], &to, d.b, d.n);
    }
    break;
  }
  case 16:
  case 17:
  case 18: { /* a raw server sends to the client */
    g_op = "raw server -> client";
    if (!g_client_known[0] || !g_client_known[1])
      break;
    Dg d;
    craft_to_client(&d);
    if (below(6) == 0)
      dg_compress(&d);
    int s = below(RAW_SERVERS);
    for (int side = 0; side < 2; side++)
      raw_send(g_srv[s].fd[side], &g_client_at[side], d.b, d.n);
    break;
  }
  case 19:
  case 20: { /* fragments to either side */
    g_op = "fragments";
    static uint8_t body[16000];
    bool to_server = below(2);
    uint8_t type;
    uint32_t size;
    if (to_server) {
      /* An RPC that fits one packet once reassembled, or a big body. */
      Dg inner;
      dg_init(&inner, PACKET_TYPE_RPC, 0);
      body_rpc(&inner);
      type = below(3) ? PACKET_TYPE_RPC : (uint8_t)below(25);
      size = (uint32_t)(inner.n - sizeof(PacketHeader));
      memcpy(body, inner.b + sizeof(PacketHeader), size);
      if (below(3) == 0) {
        size = 1385 + below(6000);
        fill(body, size);
      }
    } else {
      if (!g_client_known[0] || !g_client_known[1])
        break;
      Dg inner;
      dg_init(&inner, PACKET_TYPE_SNAPSHOT, 0);
      body_snapshot(&inner, 40);
      type = below(4) ? PACKET_TYPE_SNAPSHOT
                      : (below(2) ? PACKET_TYPE_ENTITY_DESTROY
                                  : (uint8_t)below(25));
      size = (uint32_t)(inner.n - sizeof(PacketHeader));
      memcpy(body, inner.b + sizeof(PacketHeader), size);
      if (size == 0)
        size = 1;
    }
    bool junk = below(8) == 0;
    int fd[2];
    struct sockaddr_in to[2];
    for (int side = 0; side < 2; side++) {
      if (to_server) {
        int c = (int)(g_seed + g_step) % RAW_CLIENTS;
        fd[side] = g_cli[c].fd[side];
        to[side] = loopback_port(g_server_port[side]);
      } else {
        fd[side] = g_srv[0].fd[side];
        to[side] = g_client_at[side];
      }
    }
    send_fragments(fd, to, type, body, size, junk);
    break;
  }
  case 21:
  case 22: { /* RPC calls that go out through the manager */
    g_op = "rpc send";
    uint8_t data[1200];
    uint32_t size = below(4) == 0 ? below(sizeof data) : below(30);
    fill(data, size);
    int kind = below(4);
    uint32_t to = below(6);
    const char *name = k_rpc_names[below(3)];
    BOTH(switch (kind) {
      case 0:
        api->rpc_send(name, data, size);
        break;
      case 1:
        api->rpc_send_reliable(name, data, size);
        break;
      case 2:
        api->rpc_broadcast(name, data, size);
        break;
      default:
        api->rpc_send_to_client(to, name, data, size);
        break;
    });
    break;
  }
  case 23:
  case 24: { /* replication, which sends through the manager */
    g_op = "replication";
    int kind = below(8);
    bool server = below(2), comp = below(2);
    uint32_t rate = 1 + below(30), ent = 1 + below(12);
    bool always = below(2);
    float x = (float)below(2000), dt = (float)below(5) * 0.05f;
    BOTH(switch (kind) {
      case 0:
        api->repl_init(server, rate, comp);
        break;
      case 1:
      case 2:
        api->repl_add(ent, always);
        break;
      case 3:
        api->repl_pos(ent, x, 0.0f, x * 0.5f);
        break;
      default:
        api->repl_update(dt);
        break;
    });
    break;
  }
  case 25: { /* utilities */
    g_op = "utilities";
    static const char *const addrs[] = {"127.0.0.1", "::1", "fe80::1%lo",
                                        "1.2.3", "256.1.1.1", "",
                                        "255.255.255.255", "0x7f.1", NULL};
    int a = below(9), code = (int)rnd();
    uint16_t port = below(4) ? (uint16_t)rnd() : 0;
    bool va[2], vp[2];
    uint32_t ip[2];
    const char *err[2];
    char e[2][256];
    BOTH({
      err[g_side] = api->error_string(code);
      snprintf(e[g_side], sizeof e[g_side], "%s", err[g_side]);
      va[g_side] = api->valid_address(addrs[a]);
      vp[g_side] = api->valid_port(port);
      ip[g_side] = api->local_ip();
    });
    same_str(e[0], e[1], "error string");
    same_u64(va[0], va[1], "valid address");
    same_u64(vp[0], vp[1], "valid port");
    same_u64(ip[0], ip[1], "local ip");
    break;
  }
  case 26: { /* client list with every max_count */
    g_op = "get_clients";
    size_t max = below(6);
    uint32_t ids[2][8];
    bool null_out = below(6) == 0;
    BOTH({
      memset(ids[g_side], 0xab, sizeof ids[g_side]);
      rc[g_side] = api->get_clients(null_out ? NULL : ids[g_side], max);
    });
    same_u64((unsigned)rc[0], (unsigned)rc[1], "get_clients");
    g_checks++;
    if (memcmp(ids[0], ids[1], sizeof ids[0]) != 0)
      report("get_clients ids", ids[0][0], ids[1][0]);
    break;
  }
  case 27: { /* every client on 127.0.0.1 sends CONNECT: hits the per-host cap */
    g_op = "connect burst";
    Dg d;
    dg_init(&d, PACKET_TYPE_CONNECT, 0);
    put_str(&d, "burst");
    dg_finish(&d);
    for (int c = 0; c < 5; c++)
      for (int side = 0; side < 2; side++) {
        struct sockaddr_in to = loopback_port(g_server_port[side]);
        raw_send(g_cli[c].fd[side], &to, d.b, d.n);
      }
    break;
  }
  default:
    g_op = "register handlers";
    register_handlers();
    break;
  }

  drain_and_compare();
  compare_state();
}

static void run_seed(void) {
  g_rng = g_seed * 2654435761u + 7;
  loopback_barrier_open();
  for (int i = 0; i < RAW_CLIENTS; i++) {
    /* Five clients share 127.0.0.1 (one more than a host may hold). */
    char ip[16];
    snprintf(ip, sizeof ip, "127.0.0.%d", i < 5 ? 1 : i - 3);
    raw_open(&g_cli[i], ip);
  }
  for (int i = 0; i < RAW_SERVERS; i++)
    raw_open(&g_srv[i], "127.0.0.1");
  g_server_port[0] = next_port(0);
  g_server_port[1] = next_port(1);
  for (g_step = 0; g_step < 700; g_step++)
    step();
  g_op = "final stop";
  BOTH({
    api->server_stop();
    api->disconnect();
  });
  drain_and_compare();
  compare_state();
}

int main(void) {
  const uint32_t seeds = 40;
  unsigned long checks = 0, fails = 0;
  int crashed = 0;
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    int fds[2];
    if (pipe(fds) != 0) {
      perror("pipe");
      return 2;
    }
    fflush(NULL);
    pid_t pid = fork();
    if (pid < 0) {
      perror("fork");
      return 2;
    }
    if (pid == 0) {
      close(fds[0]);
      run_seed();
      unsigned long out[2] = {g_checks, g_fail};
      if (write(fds[1], out, sizeof out) != (ssize_t)sizeof out)
        _exit(3);
      _exit(0);
    }
    close(fds[1]);
    unsigned long in[2] = {0, 0};
    ssize_t got = read(fds[0], in, sizeof in);
    close(fds[0]);
    int status = 0;
    waitpid(pid, &status, 0);
    if (got != (ssize_t)sizeof in || !WIFEXITED(status) ||
        WEXITSTATUS(status) != 0) {
      fprintf(stderr, "seed %u: child failed (status 0x%x)\n", g_seed,
              status);
      crashed++;
      continue;
    }
    checks += in[0];
    fails += in[1];
  }
  printf("net manager parity: %u seeds x 700 steps, %lu comparisons, "
         "%lu mismatches, %d crashed seeds\n",
         seeds, checks, fails, crashed);
  return (fails || crashed) && !PARITY_REPORT_ONLY ? 1 : 0;
}
