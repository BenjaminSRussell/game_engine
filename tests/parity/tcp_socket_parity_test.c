/*
 * tcp_socket_parity_test.c
 *
 * Runs the original C TCP socket wrapper
 * (src/engine/network/transport/tcp_socket.c) and the Rust port
 * (libengine_rs, rust/engine_net_tcp/src/tcp.rs) side by side.
 *
 * Part 1, address helpers: tcp_address_from_string / _to_string / _equals /
 * _set_port on random "host:port" strings (hosts the resolver answers without
 * DNS, ports that exercise atoi: blanks, signs, junk, overflow) and random
 * output buffer sizes. Every return value and every byte of the output is
 * compared.
 *
 * Part 2, sockets: each side drives its own server, client and accepted
 * socket over loopback through the same random operation sequence (bind,
 * listen, accept, connect, send, receive, disconnect, blocking mode,
 * timeouts, stats, destroy and recreate). After every call the driver
 * compares the return value, the flags, the stats, the addresses, the text
 * of tcp_socket_get_last_error(), tcp_socket_would_block() and every log
 * line. The kernel hands each side different ephemeral ports, so ports are
 * compared after mapping each side's server port to "S" and client port to
 * "C" (in addresses and in log text). Byte counts of single receives depend
 * on timing, so data is drained until the expected count arrives and the
 * totals and bytes are compared instead.
 *
 * The logger is stubbed once and shared by both sides. SIGPIPE is ignored,
 * so a send to a closed peer fails with EPIPE instead of killing the test.
 */

#include "include/network/transport/tcp_socket.h"
#include "loopback_barrier.h"

#include <errno.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
TCPSocket *c_ref_tcp_socket_create(void);
void c_ref_tcp_socket_destroy(TCPSocket *socket);
bool c_ref_tcp_socket_bind(TCPSocket *socket, const char *address, u16 port);
bool c_ref_tcp_socket_listen(TCPSocket *socket, u32 backlog);
TCPSocket *c_ref_tcp_socket_accept(TCPSocket *socket);
bool c_ref_tcp_socket_connect(TCPSocket *socket, const char *address,
                              u16 port);
void c_ref_tcp_socket_disconnect(TCPSocket *socket);
bool c_ref_tcp_socket_set_blocking(TCPSocket *socket, bool blocking);
bool c_ref_tcp_socket_set_timeout(TCPSocket *socket, u32 timeout_ms);
int c_ref_tcp_socket_send(TCPSocket *socket, const void *data, u32 size);
int c_ref_tcp_socket_receive(TCPSocket *socket, void *data, u32 size);
bool c_ref_tcp_address_from_string(TCPAddress *address,
                                   const char *address_str);
bool c_ref_tcp_address_to_string(const TCPAddress *address, char *buffer,
                                 u32 buffer_size);
bool c_ref_tcp_address_equals(const TCPAddress *a, const TCPAddress *b);
void c_ref_tcp_address_set_port(TCPAddress *address, u16 port);
void c_ref_tcp_socket_get_stats(const TCPSocket *socket, TCPStats *stats);
void c_ref_tcp_socket_reset_stats(TCPSocket *socket);
const char *c_ref_tcp_socket_get_last_error(void);
bool c_ref_tcp_socket_would_block(void);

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
/* Per side: the ports to show as "S" (server) and "C" (client). */
static unsigned g_srv_port[2], g_cli_port[2];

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

/* Every server and client port each side has had, recorded in lockstep, so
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

/* After a call: what tcp_socket_get_last_error / would_block say now. */
static const char *g_err_text[2];
static bool g_would_block[2];

#define BOTH(CALL_C, CALL_R)                                                   \
  do {                                                                         \
    loopback_barrier();                                                        \
    memset(g_log, 0, sizeof g_log);                                            \
    g_side = SIDE_C;                                                           \
    errno = 0;                                                                 \
    CALL_C;                                                                    \
    g_err_text[0] = c_ref_tcp_socket_get_last_error();                         \
    g_would_block[0] = c_ref_tcp_socket_would_block();                         \
    g_side = SIDE_RUST;                                                        \
    errno = 0;                                                                 \
    CALL_R;                                                                    \
    g_err_text[1] = tcp_socket_get_last_error();                               \
    g_would_block[1] = tcp_socket_would_block();                               \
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

static void same_address(const TCPAddress *c, const TCPAddress *r,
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
    /* A host of 255..260 characters: refused or truncated by length. */
    size_t n = 250 + below(12);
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

  TCPAddress ac, ar;
  memset(&ac, 0x5A, sizeof ac);
  memset(&ar, 0x5A, sizeof ar);
  bool null_out = below(40) == 0, null_in = below(40) == 0;
  bool bc, br;
  g_op = "from_string";
  BOTH(bc = c_ref_tcp_address_from_string(null_out ? NULL : &ac,
                                          null_in ? NULL : spec),
       br = tcp_address_from_string(null_out ? NULL : &ar,
                                    null_in ? NULL : spec));
  same_u64(bc, br, "from_string result");
  same_address(&ac, &ar, "parsed address");

  g_op = "to_string";
  char oc[40], orr[40];
  memset(oc, 0x5A, sizeof oc);
  memset(orr, 0x5A, sizeof orr);
  u32 size = below(4) == 0 ? below(4) : below(sizeof oc + 1);
  bool null_buf = below(40) == 0;
  BOTH(bc = c_ref_tcp_address_to_string(&ac, null_buf ? NULL : oc, size),
       br = tcp_address_to_string(&ar, null_buf ? NULL : orr, size));
  same_u64(bc, br, "to_string result");
  same_bytes(oc, orr, sizeof oc, "formatted text");

  g_op = "set_port/equals";
  TCPAddress bc2 = ac, br2 = ar;
  u16 port = (u16)(below(2) ? rnd() : 80);
  BOTH(c_ref_tcp_address_set_port(&bc2, port),
       tcp_address_set_port(&br2, port));
  same_address(&bc2, &br2, "set_port");
  bool ec, er;
  BOTH(ec = c_ref_tcp_address_equals(&ac, &bc2),
       er = tcp_address_equals(&ar, &br2));
  same_u64(ec, er, "equals");
  BOTH(ec = c_ref_tcp_address_equals(NULL, &bc2),
       er = tcp_address_equals(NULL, &br2));
  same_u64(ec, er, "equals NULL");
}

/* ---- part 2: sockets ---- */
enum { SRV = 0, CLI = 1, ACC = 2, NSOCK = 3 };
static TCPSocket *g_s[2][NSOCK];
/* Whether each side's socket currently blocks (with a timeout set). */
static bool g_blocking[NSOCK];

static unsigned local_port(TCPSocket *s) {
  struct sockaddr_in a;
  socklen_t len = sizeof a;
  memset(&a, 0, sizeof a);
  if (!s || s->socket == INVALID_SOCKET ||
      getsockname(s->socket, (struct sockaddr *)&a, &len) != 0)
    return 0;
  return ntohs(a.sin_port);
}

static void compare_socket(int k) {
  TCPSocket *c = g_s[0][k], *r = g_s[1][k];
  same_u64(c == NULL, r == NULL, "socket exists");
  if (!c || !r)
    return;
  same_u64(c->socket == INVALID_SOCKET, r->socket == INVALID_SOCKET,
           "socket open");
  same_address(&c->local_address, &r->local_address, "local address");
  same_address(&c->remote_address, &r->remote_address, "remote address");
  same_u64(c->is_bound, r->is_bound, "is_bound");
  same_u64(c->is_listening, r->is_listening, "is_listening");
  same_u64(c->is_connected, r->is_connected, "is_connected");
  TCPStats sc, sr;
  memset(&sc, 0x5A, sizeof sc);
  memset(&sr, 0x5A, sizeof sr);
  BOTH(c_ref_tcp_socket_get_stats(c, &sc), tcp_socket_get_stats(r, &sr));
  same_bytes(&sc, &sr, sizeof sc, "stats");
}

static void destroy(int k) {
  g_skip_errno = true;
  BOTH(c_ref_tcp_socket_destroy(g_s[0][k]), tcp_socket_destroy(g_s[1][k]));
  g_skip_errno = false;
  g_s[0][k] = g_s[1][k] = NULL;
  if (k == SRV)
    g_srv_port[0] = g_srv_port[1] = 0;
  if (k == CLI)
    g_cli_port[0] = g_cli_port[1] = 0;
}

static void create(int k) {
  if (g_s[0][k] || g_s[1][k])
    destroy(k);
  BOTH(g_s[0][k] = c_ref_tcp_socket_create(),
       g_s[1][k] = tcp_socket_create());
  g_blocking[k] = true;
  bool bc, br;
  BOTH(bc = c_ref_tcp_socket_set_timeout(g_s[0][k], 1000),
       br = tcp_socket_set_timeout(g_s[1][k], 1000));
  same_u64(bc, br, "set_timeout");
}

/* Moves `n` bytes from `from` to `to` on each side and compares what
 * arrived. Each side drains until it has `n` bytes, sees the close, or
 * fails, so single-call byte counts (timing) do not matter. */
static void transfer(int from, int to, u32 n) {
  static uint8_t data[4096], got_c[4096 + 64], got_r[4096 + 64];
  for (u32 i = 0; i < n; i++)
    data[i] = (uint8_t)rnd();
  int sc, sr;
  g_op = "send";
  BOTH(sc = c_ref_tcp_socket_send(g_s[0][from], data, n),
       sr = tcp_socket_send(g_s[1][from], data, n));
  same_u64((unsigned)sc, (unsigned)sr, "send result");
  if (sc <= 0 || sr <= 0)
    return;
  g_op = "receive";
  u32 total[2] = {0, 0};
  int last[2] = {1, 1};
  for (int side = 0; side < 2; side++) {
    uint8_t *got = side ? got_r : got_c;
    TCPSocket *s = g_s[side][to];
    g_side = side;
    for (int tries = 0; tries < 200 && total[side] < (u32)sc; tries++) {
      int r = side ? tcp_socket_receive(s, got + total[side],
                                        sizeof got_c - total[side])
                   : c_ref_tcp_socket_receive(s, got + total[side],
                                              sizeof got_c - total[side]);
      last[side] = r;
      if (r < 0 || (r == 0 && !s->is_connected))
        break;
      if (r == 0)
        usleep(1000); /* would block: let loopback deliver */
      total[side] += (u32)r;
    }
  }
  g_side = SIDE_C;
  same_u64(total[0], total[1], "bytes received");
  same_u64(last[0] > 0, last[1] > 0, "receive ended with data");
  same_bytes(got_c, got_r, total[0] < total[1] ? total[0] : total[1],
             "received bytes");
  same_bytes(got_c, data, total[0] < (u32)sc ? total[0] : (u32)sc,
             "C received what was sent");
}

static void socket_step(void) {
  bool bc = false, br = false;
  switch (below(16)) {
  case 0:
    g_op = "create";
    create((int)below(2));
    break;
  case 1: {
    g_op = "destroy";
    int k = (int)below(NSOCK);
    if (g_s[0][k])
      destroy(k);
    break;
  }
  case 2:
  case 3: {
    g_op = "bind";
    if (!g_s[0][SRV])
      break;
    char spec[2][64];
    u16 port[2];
    uint32_t how = below(6);
    for (int side = 0; side < 2; side++) {
      port[side] = 0;
      if (how == 0) {
        snprintf(spec[side], sizeof spec[side], "127.0.0.1:9");
      } else if (how == 1 && g_srv_port[side]) {
        /* The port another socket of this side already holds. */
        snprintf(spec[side], sizeof spec[side], "127.0.0.1:%u",
                 g_srv_port[side]);
        port[side] = (u16)g_srv_port[side];
      } else if (how == 2) {
        snprintf(spec[side], sizeof spec[side], "127.0.0.1");
      } else if (how == 3) {
        snprintf(spec[side], sizeof spec[side], "%s", "");
      } else {
        snprintf(spec[side], sizeof spec[side], "127.0.0.1:0");
      }
    }
    /* A second bind on the client or a fresh socket tests the in-use path;
     * the server binds once. */
    int k = (how == 1 && g_s[0][CLI]) ? CLI : SRV;
    BOTH(bc = c_ref_tcp_socket_bind(g_s[0][k], spec[0], port[0]),
         br = tcp_socket_bind(g_s[1][k], spec[1], port[1]));
    if (k == SRV && bc && br) {
      g_srv_port[0] = local_port(g_s[0][SRV]);
      g_srv_port[1] = local_port(g_s[1][SRV]);
      remember_ports(g_srv_port[0], g_srv_port[1]);
    }
    break;
  }
  case 4: {
    g_op = "listen";
    if (!g_s[0][SRV])
      break;
    u32 backlog = below(3) == 0 ? 0 : 1 + below(8);
    BOTH(bc = c_ref_tcp_socket_listen(g_s[0][SRV], backlog),
         br = tcp_socket_listen(g_s[1][SRV], backlog));
    break;
  }
  case 5:
  case 6: {
    g_op = "connect";
    if (!g_s[0][CLI] || g_s[0][CLI]->is_connected)
      break;
    /* A connect that fails leaves a TCP socket unusable on macOS; only
     * connect to a listening server or to port 1 (refused). */
    bool listening = g_s[0][SRV] && g_s[0][SRV]->is_listening &&
                     g_s[1][SRV] && g_s[1][SRV]->is_listening &&
                     g_s[0][CLI]->socket != INVALID_SOCKET;
    u16 port[2];
    for (int side = 0; side < 2; side++)
      port[side] = listening && below(4) ? (u16)g_srv_port[side] : 1;
    port[1] = port[0] == 1 ? 1 : (u16)g_srv_port[1];
    const char *spec = below(10) == 0 ? "127.0.0.1" : "127.0.0.1:1";
    BOTH(bc = c_ref_tcp_socket_connect(g_s[0][CLI], spec, port[0]),
         br = tcp_socket_connect(g_s[1][CLI], spec, port[1]));
    if (bc && br) {
      g_cli_port[0] = local_port(g_s[0][CLI]);
      g_cli_port[1] = local_port(g_s[1][CLI]);
      remember_ports(g_cli_port[0], g_cli_port[1]);
    }
    break;
  }
  case 7:
  case 8: {
    g_op = "accept";
    if (!g_s[0][SRV] || g_s[0][ACC])
      break;
    /* Only without blocking, or when a connection is queued: a blocking
     * accept on macOS ignores the timeout. */
    bool queued = g_s[0][CLI] && g_s[0][CLI]->is_connected;
    if (g_blocking[SRV] && !queued)
      break;
    TCPSocket *ac, *ar;
    BOTH(ac = c_ref_tcp_socket_accept(g_s[0][SRV]),
         ar = tcp_socket_accept(g_s[1][SRV]));
    g_s[0][ACC] = ac;
    g_s[1][ACC] = ar;
    if (ac && ar) {
      g_blocking[ACC] = true;
      BOTH(bc = c_ref_tcp_socket_set_timeout(ac, 1000),
           br = tcp_socket_set_timeout(ar, 1000));
    } else if (ac || ar) {
      same_u64(ac != NULL, ar != NULL, "accepted");
      if (ac)
        c_ref_tcp_socket_destroy(ac);
      if (ar)
        tcp_socket_destroy(ar);
      g_s[0][ACC] = g_s[1][ACC] = NULL;
    }
    break;
  }
  case 9:
  case 10:
  case 11: {
    /* Data both ways, only while both ends are open, so the result does
     * not depend on when a reset arrives. */
    TCPSocket *cc = g_s[0][CLI], *ca = g_s[0][ACC];
    if (!cc || !ca || !cc->is_connected || !ca->is_connected ||
        cc->socket == INVALID_SOCKET || ca->socket == INVALID_SOCKET)
      break;
    u32 n = below(4) == 0 ? 1 + below(8) : 1 + below(4096);
    if (below(2))
      transfer(CLI, ACC, n);
    else
      transfer(ACC, CLI, n);
    break;
  }
  case 12: {
    g_op = "disconnect";
    int k = (int)below(NSOCK);
    if (!g_s[0][k])
      break;
    g_skip_errno = true;
    BOTH(c_ref_tcp_socket_disconnect(g_s[0][k]),
         tcp_socket_disconnect(g_s[1][k]));
    g_skip_errno = false;
    /* The peer sees the close on its next (blocking) receive. */
    int peer = k == CLI ? ACC : k == ACC ? CLI : -1;
    if (peer >= 0 && g_s[0][peer] && g_s[0][peer]->is_connected &&
        g_s[0][peer]->socket != INVALID_SOCKET && g_blocking[peer]) {
      uint8_t buf[16];
      int rc, rr;
      g_op = "receive after close";
      BOTH(rc = c_ref_tcp_socket_receive(g_s[0][peer], buf, sizeof buf),
           rr = tcp_socket_receive(g_s[1][peer], buf, sizeof buf));
      same_u64((unsigned)rc, (unsigned)rr, "receive after close");
    }
    break;
  }
  case 13: {
    g_op = "set_blocking";
    int k = (int)below(NSOCK);
    if (!g_s[0][k])
      break;
    bool blocking = below(2);
    BOTH(bc = c_ref_tcp_socket_set_blocking(g_s[0][k], blocking),
         br = tcp_socket_set_blocking(g_s[1][k], blocking));
    if (bc && br)
      g_blocking[k] = blocking;
    break;
  }
  case 14: {
    g_op = "nonblocking receive";
    int k = below(2) ? CLI : ACC;
    TCPSocket *c = g_s[0][k];
    /* Only on an open, connected, drained socket that does not block: the
     * answer is "would block" (0) or the close (0) on both sides. A socket
     * whose connect was refused may still hold that error on macOS, and
     * whether it does depends on timing. */
    if (!c || g_blocking[k] || c->socket == INVALID_SOCKET ||
        !c->is_connected || !g_s[1][k]->is_connected)
      break;
    uint8_t buf[8];
    int rc, rr;
    BOTH(rc = c_ref_tcp_socket_receive(c, buf, sizeof buf),
         rr = tcp_socket_receive(g_s[1][k], buf, sizeof buf));
    same_u64((unsigned)rc, (unsigned)rr, "receive result");
    break;
  }
  default: {
    g_op = "misc";
    int k = (int)below(NSOCK);
    if (!g_s[0][k])
      break;
    switch (below(4)) {
    case 0:
      BOTH(c_ref_tcp_socket_reset_stats(g_s[0][k]),
           tcp_socket_reset_stats(g_s[1][k]));
      break;
    case 1: {
      u32 t = below(3000);
      BOTH(bc = c_ref_tcp_socket_set_timeout(g_s[0][k], t ? t : 1),
           br = tcp_socket_set_timeout(g_s[1][k], t ? t : 1));
      break;
    }
    case 2: {
      /* Errors on a closed or unconnected socket. */
      uint8_t b = 1;
      int sc, sr;
      if (g_s[0][k]->socket != INVALID_SOCKET && g_s[0][k]->is_connected)
        break;
      BOTH(sc = c_ref_tcp_socket_send(g_s[0][k], &b, 1),
           sr = tcp_socket_send(g_s[1][k], &b, 1));
      same_u64((unsigned)sc, (unsigned)sr, "send on unconnected socket");
      break;
    }
    default:
      BOTH(bc = c_ref_tcp_socket_set_blocking(NULL, true),
           br = tcp_socket_set_blocking(NULL, true));
      break;
    }
    break;
  }
  }
  same_u64(bc, br, "return value");
  for (int k = 0; k < NSOCK; k++)
    compare_socket(k);
}

int main(void) {
  signal(SIGPIPE, SIG_IGN);
  const uint32_t address_cases = 20000, seeds = 40, steps = 400;

  g_op = "address";
  for (g_seed = 1, g_step = 0; g_step < address_cases; g_step++) {
    g_rng = g_step * 2654435761u + 3;
    address_step();
  }

  /* The socket part settles loopback before every compared call. */
  loopback_barrier_open();
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 5;
    g_port_count = 0;
    create(SRV);
    create(CLI);
    for (g_step = 0; g_step < steps; g_step++)
      socket_step();
    g_op = "final";
    for (int k = 0; k < NSOCK; k++)
      if (g_s[0][k] || g_s[1][k])
        destroy(k);
  }

  printf("tcp socket parity: %u address cases, %u seeds x %u socket steps, "
         "%lu comparisons, %lu mismatches\n",
         address_cases, seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
