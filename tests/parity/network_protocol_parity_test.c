/*
 * network_protocol_parity_test.c
 *
 * Runs the original C protocol layer
 * (src/engine/network/protocol/network_protocol.c, built with
 * -ffp-contract=off) and the Rust port (libengine_rs,
 * rust/engine_net_protocol) side by side:
 *
 *   - calculate_checksum, validate_packet, the 15-byte header codec,
 *     parse_address (blanks, signs, overflow, junk, over-long strings),
 *     address_equals and address_hash on random input;
 *   - one protocol per side driven through the same random operation
 *     sequence: create (default or random config), initialize, update at
 *     random times (heartbeats and timeouts), add / remove / find
 *     connections, send / broadcast, process random packets (sealed or
 *     not, connects from strangers, fragments, handler dispatch),
 *     register / unregister handlers, stats, shutdown.
 *
 * After every call it compares the return value, every field of the
 * protocol and of every connection slot (floats bit for bit), the handler
 * calls each side made, and every log line (level, category, text).
 */

#include "network/protocol/network_protocol.h"
#include "include/core/logger.h"

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
NetworkProtocol *c_ref_protocol_create(const ProtocolConfig *config,
                                       bool is_server);
void c_ref_protocol_destroy(NetworkProtocol *protocol);
bool c_ref_protocol_initialize(NetworkProtocol *protocol);
void c_ref_protocol_shutdown(NetworkProtocol *protocol);
void c_ref_protocol_update(NetworkProtocol *protocol, float current_time);
uint32_t c_ref_protocol_add_connection(NetworkProtocol *protocol,
                                       const NetworkAddress *address);
bool c_ref_protocol_remove_connection(NetworkProtocol *protocol,
                                      uint32_t connection_id);
NetworkConnection *c_ref_protocol_get_connection(NetworkProtocol *protocol,
                                                 uint32_t connection_id);
NetworkConnection *
c_ref_protocol_find_connection_by_address(NetworkProtocol *protocol,
                                          const NetworkAddress *address);
bool c_ref_protocol_send_packet(NetworkProtocol *protocol,
                                uint32_t connection_id, MessageType type,
                                const void *data, uint16_t data_size,
                                uint8_t flags);
bool c_ref_protocol_broadcast_packet(NetworkProtocol *protocol,
                                     MessageType type, const void *data,
                                     uint16_t data_size, uint8_t flags);
bool c_ref_protocol_receive_packet(NetworkProtocol *protocol,
                                   NetworkPacket *out_packet);
void c_ref_protocol_process_packet(NetworkProtocol *protocol,
                                   const NetworkPacket *packet);
void c_ref_protocol_register_handler(NetworkProtocol *protocol,
                                     MessageType type, MessageHandler handler,
                                     void *user_data);
void c_ref_protocol_unregister_handler(NetworkProtocol *protocol,
                                       MessageType type);
uint16_t c_ref_calculate_checksum(const void *data, size_t size);
bool c_ref_validate_packet(const NetworkPacket *packet);
void c_ref_serialize_packet_header(const PacketHeader *header,
                                   uint8_t *buffer);
bool c_ref_deserialize_packet_header(const uint8_t *buffer,
                                     PacketHeader *header);
NetworkAddress c_ref_parse_address(const char *address_string);
bool c_ref_address_equals(const NetworkAddress *a, const NetworkAddress *b);
uint32_t c_ref_address_hash(const NetworkAddress *address);
void c_ref_protocol_get_stats(const NetworkProtocol *protocol,
                              ProtocolStats *out_stats);
void c_ref_protocol_reset_stats(NetworkProtocol *protocol);
bool c_ref_protocol_send_reliable(NetworkProtocol *protocol,
                                  uint32_t connection_id, MessageType type,
                                  const void *data, uint16_t data_size);
bool c_ref_protocol_send_unreliable(NetworkProtocol *protocol,
                                    uint32_t connection_id, MessageType type,
                                    const void *data, uint16_t data_size);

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

static float rnd_float(float lo, float hi) {
  return lo + (hi - lo) * (float)(rnd() & 0xFFFFFF) / 16777216.0f;
}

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

static void same_f32(float c, float r, const char *what) {
  uint32_t bc, br;
  memcpy(&bc, &c, 4);
  memcpy(&br, &r, 4);
  g_checks++;
  if (bc != br && !(c != c && r != r))
    report(what, bc, br);
}

/* ---- the shared logger and handlers ---- */
enum { SIDE_C = 0, SIDE_RUST = 1 };
static int g_side = SIDE_C;

typedef struct {
  uint64_t log_hash, call_hash;
  uint32_t logs, calls;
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
  char text[512];
  va_list ap;
  va_start(ap, format);
  vsnprintf(text, sizeof text, format, ap);
  va_end(ap);
  Record *rec = &g_rec[g_side];
  int fields[2] = {(int)level, (int)category};
  rec->log_hash = fnv(rec->log_hash, fields, sizeof fields);
  rec->log_hash = fnv(rec->log_hash, text, strlen(text) + 1);
  if (rec->logs++ == 0)
    snprintf(rec->first_log, sizeof rec->first_log, "%s", text);
}

static NetworkPacket g_packet; /* the packet passed to process_packet */
static int g_user[4];

static bool record_handler(int which, const NetworkPacket *packet,
                           void *user_data) {
  Record *rec = &g_rec[g_side];
  rec->calls++;
  int ud = -1;
  for (int i = 0; i < 4; i++)
    if (user_data == &g_user[i])
      ud = i;
  int fields[4] = {which, packet == &g_packet, ud,
                   packet ? packet->header.message_type : -1};
  rec->call_hash = fnv(rec->call_hash, fields, sizeof fields);
  return which & 1;
}

static bool handler_a(const NetworkPacket *p, void *u) {
  return record_handler(1, p, u);
}
static bool handler_b(const NetworkPacket *p, void *u) {
  return record_handler(2, p, u);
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

static void compare_records(void) {
  same_u64(g_rec[0].calls, g_rec[1].calls, "handler calls");
  same_u64(g_rec[0].call_hash, g_rec[1].call_hash, "handler arguments");
  same_u64(g_rec[0].logs, g_rec[1].logs, "log lines");
  g_checks++;
  if (g_rec[0].log_hash != g_rec[1].log_hash) {
    report("log text", g_rec[0].log_hash, g_rec[1].log_hash);
    if (g_fail <= 30)
      fprintf(stderr, "  first C log: \"%s\"\n  first Rust log: \"%s\"\n",
              g_rec[0].first_log, g_rec[1].first_log);
  }
}

/* ---- part 1: pure functions ---- */
static void same_header(const PacketHeader *c, const PacketHeader *r,
                        const char *what) {
  same_u64(c->protocol_version, r->protocol_version, what);
  same_u64(c->message_type, r->message_type, what);
  same_u64(c->sequence_number, r->sequence_number, what);
  same_u64(c->ack_number, r->ack_number, what);
  same_u64(c->timestamp, r->timestamp, what);
  same_u64(c->flags, r->flags, what);
  same_u64(c->data_size, r->data_size, what);
  same_u64(c->checksum, r->checksum, what);
  /* deserialize zeroes the header first, padding included */
  same_u64(memcmp(c, r, sizeof *c) == 0, 1, "header bytes");
}

static void seal(NetworkPacket *p) {
  p->header.checksum = 0;
  uint16_t head =
      c_ref_calculate_checksum(&p->header, offsetof(PacketHeader, checksum));
  uint16_t size = p->header.data_size;
  if (size > sizeof p->data)
    size = sizeof p->data;
  p->header.checksum = (uint16_t)(c_ref_calculate_checksum(p->data, size) ^ head);
}

static void random_packet(NetworkPacket *p) {
  memset(p, 0, sizeof *p);
  if (below(10) == 0) /* garbage in the padding bytes too */
    for (size_t i = 0; i < sizeof p->header; i++)
      ((uint8_t *)&p->header)[i] = (uint8_t)rnd();
  p->header.protocol_version = below(8) ? NETWORK_PROTOCOL_VERSION
                                        : (uint8_t)rnd();
  static const uint8_t types[] = {0, 1, 2, 3, 11, 13, 63, 64, 100, 255};
  p->header.message_type = below(3) ? types[below(10)] : (uint8_t)rnd();
  p->header.sequence_number = (uint16_t)rnd();
  p->header.ack_number = below(3) ? 0 : (uint16_t)rnd();
  p->header.timestamp = rnd();
  p->header.flags = below(4) ? 0 : (uint8_t)rnd();
  p->header.data_size = below(10) == 0 ? (uint16_t)(1375 + below(10))
                                       : (uint16_t)below(64);
  for (size_t i = 0; i < 64 + 10 && i < sizeof p->data; i++)
    p->data[i] = (uint8_t)rnd();
  if (below(5))
    seal(p);
  p->receive_time = rnd_float(0.0f, 200.0f);
}

static const char *const k_addr_bits[] = {
    "10.0.0.1", "192.168.1.20", "1.2.3", " 1. 2. 3. 4", "-1.2.3.4",
    "+7.8.9.10", "4294967296.0.0.1", "99999999999.1.1.1", "a.b.c.d", "",
    "255.255.255.255", "1.2.3.4.5", "0x10.0.0.1", "300.400.500.600"};
static const char *const k_port_bits[] = {
    "", ":", ":80", ":27015", ": 42", ":-1", ":70000", ":65536x", ":abc",
    ":1:2", ":99999999999999999999"};

static void pure_step(void) {
  g_op = "checksum";
  {
    uint8_t buf[300];
    size_t n = below(4) == 0 ? below(4) : below(sizeof buf + 1);
    for (size_t i = 0; i < n; i++)
      buf[i] = below(3) ? 0xFF : (uint8_t)rnd();
    size_t off = below(2); /* odd addresses: unaligned words */
    if (n + off > sizeof buf)
      n = sizeof buf - off;
    bool null = below(30) == 0;
    uint16_t c = 0, r = 0;
    BOTH(c = c_ref_calculate_checksum(null ? NULL : buf + off, n),
         r = calculate_checksum(null ? NULL : buf + off, n));
    same_u64(c, r, "checksum");
  }
  g_op = "validate";
  {
    random_packet(&g_packet);
    bool null = below(40) == 0;
    bool c = false, r = false;
    BOTH(c = c_ref_validate_packet(null ? NULL : &g_packet),
         r = validate_packet(null ? NULL : &g_packet));
    same_u64(c, r, "validate");
  }
  g_op = "header codec";
  {
    uint8_t wc[20], wr[20];
    memset(wc, 0xA5, sizeof wc);
    memset(wr, 0xA5, sizeof wr);
    BOTH(c_ref_serialize_packet_header(&g_packet.header, wc),
         serialize_packet_header(&g_packet.header, wr));
    same_u64(memcmp(wc, wr, sizeof wc) == 0, 1, "wire bytes");
    for (int i = 0; i < PACKET_HEADER_WIRE_SIZE; i++)
      if (below(10) == 0)
        wc[i] = wr[i] = (uint8_t)rnd();
    PacketHeader hc, hr;
    memset(&hc, 0x5A, sizeof hc);
    memset(&hr, 0x5A, sizeof hr);
    bool null = below(40) == 0;
    bool c = false, r = false;
    BOTH(c = c_ref_deserialize_packet_header(null ? NULL : wc, &hc),
         r = deserialize_packet_header(null ? NULL : wr, &hr));
    same_u64(c, r, "deserialize");
    same_header(&hc, &hr, "decoded header");
  }
  g_op = "parse_address";
  {
    char s[200];
    if (below(10) == 0) {
      size_t n = 55 + below(20); /* around the 63-character copy */
      memset(s, below(2) ? ' ' : '1', n);
      snprintf(s + n, sizeof s - n, "%s%s", k_addr_bits[below(14)],
               k_port_bits[below(11)]);
    } else {
      snprintf(s, sizeof s, "%s%s", k_addr_bits[below(14)],
               k_port_bits[below(11)]);
    }
    bool null = below(40) == 0;
    NetworkAddress c, r;
    BOTH(c = c_ref_parse_address(null ? NULL : s),
         r = parse_address(null ? NULL : s));
    same_u64(c.address, r.address, "parsed address");
    same_u64(c.port, r.port, "parsed port");
    NetworkAddress other = below(2) ? c : (NetworkAddress){rnd() & 3, 80};
    bool ec = false, er = false;
    bool null_a = below(30) == 0;
    BOTH(ec = c_ref_address_equals(null_a ? NULL : &c, &other),
         er = address_equals(null_a ? NULL : &r, &other));
    same_u64(ec, er, "address_equals null");
    BOTH(ec = c_ref_address_equals(&c, &other),
         er = address_equals(&r, &other));
    same_u64(ec, er, "address_equals");
    uint32_t hc = 0, hr = 0;
    BOTH(hc = c_ref_address_hash(&c), hr = address_hash(&r));
    same_u64(hc, hr, "address_hash");
  }
}

/* ---- part 2: protocol sessions ---- */
static NetworkProtocol *g_pc, *g_pr;

static void compare_protocol(void) {
  same_u64(g_pc == NULL, g_pr == NULL, "protocol exists");
  if (!g_pc || !g_pr)
    return;
  const ProtocolConfig *a = &g_pc->config, *b = &g_pr->config;
  same_u64(a->port, b->port, "config port");
  same_u64(a->max_connections, b->max_connections, "config max");
  same_f32(a->heartbeat_interval, b->heartbeat_interval, "config heartbeat");
  same_f32(a->connection_timeout, b->connection_timeout, "config timeout");
  same_f32(a->rtt_smoothing_factor, b->rtt_smoothing_factor, "config rtt");
  same_u64(a->enable_compression, b->enable_compression, "config comp");
  same_u64(a->enable_encryption, b->enable_encryption, "config enc");
  same_u64(memcmp(a->encryption_key, b->encryption_key, 32) == 0, 1, "key");
  same_u64(g_pc->connection_count, g_pr->connection_count, "connection_count");
  same_u64(g_pc->max_connections, g_pr->max_connections, "max_connections");
  for (int i = 0; i < MAX_MESSAGE_TYPES; i++) {
    same_u64((uintptr_t)g_pc->message_handlers[i],
             (uintptr_t)g_pr->message_handlers[i], "handler");
    same_u64((uintptr_t)g_pc->handler_user_data[i],
             (uintptr_t)g_pr->handler_user_data[i], "user data");
  }
  const ProtocolStats *s = &g_pc->stats, *t = &g_pr->stats;
  same_u64(s->packets_sent, t->packets_sent, "stats sent");
  same_u64(s->packets_received, t->packets_received, "stats received");
  same_u64(s->packets_lost, t->packets_lost, "stats lost");
  same_u64(s->bytes_sent, t->bytes_sent, "stats bytes sent");
  same_u64(s->bytes_received, t->bytes_received, "stats bytes received");
  same_f32(s->average_rtt, t->average_rtt, "stats rtt");
  same_f32(s->packet_loss_rate, t->packet_loss_rate, "stats loss");
  same_u64(s->connections_active, t->connections_active, "stats active");
  same_u64(g_pc->next_sequence, g_pr->next_sequence, "next_sequence");
  same_u64(g_pc->is_server, g_pr->is_server, "is_server");
  same_u64(g_pc->is_initialized, g_pr->is_initialized, "is_initialized");
  for (uint32_t i = 0; i < g_pc->max_connections; i++) {
    const NetworkConnection *c = &g_pc->connections[i],
                            *r = &g_pr->connections[i];
    same_u64(c->address.address, r->address.address, "conn address");
    same_u64(c->address.port, r->address.port, "conn port");
    same_u64(c->state, r->state, "conn state");
    same_u64(c->client_id, r->client_id, "conn client_id");
    same_u64(c->last_sequence, r->last_sequence, "conn last_sequence");
    same_u64(c->remote_sequence, r->remote_sequence, "conn remote_sequence");
    same_u64(c->last_acked_sequence, r->last_acked_sequence, "conn acked");
    same_f32(c->last_heartbeat_time, r->last_heartbeat_time, "conn heartbeat");
    same_f32(c->rtt, r->rtt, "conn rtt");
    same_f32(c->packet_loss, r->packet_loss, "conn loss");
    same_u64(c->packets_sent, r->packets_sent, "conn sent");
    same_u64(c->packets_received, r->packets_received, "conn received");
    same_u64(c->packets_lost, r->packets_lost, "conn lost");
  }
}

static NetworkAddress pick_address(void) {
  NetworkAddress a = {0x0A000000u + below(6), (uint16_t)(27015 + below(3))};
  return a;
}

static void destroy_pair(void) {
  g_op = "destroy";
  BOTH(c_ref_protocol_destroy(g_pc), protocol_destroy(g_pr));
  g_pc = g_pr = NULL;
}

static void create_pair(void) {
  g_op = "create";
  if (g_pc)
    destroy_pair();
  bool server = below(4) != 0;
  ProtocolConfig config;
  memset(&config, 0, sizeof config);
  config.port = (uint16_t)rnd();
  config.max_connections = below(9);
  config.heartbeat_interval = rnd_float(0.0f, 5.0f);
  config.connection_timeout = rnd_float(1.0f, 30.0f);
  config.rtt_smoothing_factor = rnd_float(0.0f, 1.0f);
  config.enable_compression = below(2);
  config.enable_encryption = below(2);
  for (int i = 0; i < 32; i++)
    config.encryption_key[i] = (uint8_t)rnd();
  bool use_default = below(3) == 0;
  BOTH(g_pc = c_ref_protocol_create(use_default ? NULL : &config, server),
       g_pr = protocol_create(use_default ? NULL : &config, server));
  if (below(4)) {
    bool c = false, r = false;
    BOTH(c = c_ref_protocol_initialize(g_pc), r = protocol_initialize(g_pr));
    same_u64(c, r, "initialize");
  }
}

static float g_now;

static void session_step(void) {
  if (!g_pc) {
    create_pair();
    return;
  }
  uint64_t rc = 0, rr = 0;
  uint32_t id = below(10) == 0 ? rnd() : below(g_pc->max_connections + 2);
  switch (below(20)) {
  case 0:
    if (below(20) == 0)
      create_pair();
    break;
  case 1:
  case 2: {
    g_op = "add_connection";
    NetworkAddress a = pick_address();
    bool null = below(30) == 0;
    BOTH(rc = c_ref_protocol_add_connection(g_pc, null ? NULL : &a),
         rr = protocol_add_connection(g_pr, null ? NULL : &a));
    break;
  }
  case 3: {
    g_op = "remove_connection";
    BOTH(rc = c_ref_protocol_remove_connection(g_pc, id),
         rr = protocol_remove_connection(g_pr, id));
    break;
  }
  case 4: {
    g_op = "get/find";
    NetworkConnection *c, *r;
    BOTH(c = c_ref_protocol_get_connection(g_pc, id),
         r = protocol_get_connection(g_pr, id));
    same_u64(c ? (uint64_t)(c - g_pc->connections) : 99999,
             r ? (uint64_t)(r - g_pr->connections) : 99999, "get_connection");
    NetworkAddress a = pick_address();
    BOTH(c = c_ref_protocol_find_connection_by_address(g_pc, &a),
         r = protocol_find_connection_by_address(g_pr, &a));
    same_u64(c ? (uint64_t)(c - g_pc->connections) : 99999,
             r ? (uint64_t)(r - g_pr->connections) : 99999, "find");
    break;
  }
  case 5:
  case 6: {
    g_op = "send";
    uint8_t data[1400];
    for (size_t i = 0; i < sizeof data; i++)
      data[i] = (uint8_t)i;
    uint16_t size = below(8) == 0 ? (uint16_t)(1375 + below(10))
                                  : (uint16_t)below(100);
    MessageType type = (MessageType)below(20);
    uint8_t flags = (uint8_t)rnd();
    switch (below(3)) {
    case 0:
      BOTH(rc = c_ref_protocol_send_packet(g_pc, id, type, data, size, flags),
           rr = protocol_send_packet(g_pr, id, type, data, size, flags));
      break;
    case 1:
      BOTH(rc = c_ref_protocol_send_reliable(g_pc, id, type, data, size),
           rr = protocol_send_reliable(g_pr, id, type, data, size));
      break;
    default:
      BOTH(rc = c_ref_protocol_send_unreliable(g_pc, id, type, data, size),
           rr = protocol_send_unreliable(g_pr, id, type, data, size));
      break;
    }
    break;
  }
  case 7: {
    g_op = "broadcast";
    uint8_t data[1400];
    for (size_t i = 0; i < sizeof data; i++)
      data[i] = (uint8_t)i;
    uint16_t size = below(6) == 0 ? (uint16_t)(1375 + below(10))
                                  : (uint16_t)below(100);
    BOTH(rc = c_ref_protocol_broadcast_packet(g_pc, MSG_SERVER_STATE, data,
                                              size, 0),
         rr = protocol_broadcast_packet(g_pr, MSG_SERVER_STATE, data, size,
                                        0));
    break;
  }
  case 8:
  case 9:
  case 10:
  case 11: {
    g_op = "process_packet";
    random_packet(&g_packet);
    if (below(3) && g_pc->max_connections) {
      /* from a connected peer most of the time */
      uint32_t k = below(g_pc->max_connections);
      g_packet.from_address = g_pc->connections[k].address;
    } else {
      g_packet.from_address = pick_address();
    }
    if (below(4) == 0) {
      g_packet.header.message_type = MSG_CONNECT;
      seal(&g_packet);
    }
    bool null_p = below(60) == 0;
    BOTH(c_ref_protocol_process_packet(null_p ? NULL : g_pc, &g_packet),
         protocol_process_packet(null_p ? NULL : g_pr, &g_packet));
    break;
  }
  case 12:
  case 13: {
    g_op = "update";
    g_now += below(4) == 0 ? rnd_float(5.0f, 40.0f) : rnd_float(0.0f, 2.0f);
    float t = below(20) == 0 ? -g_now : g_now;
    BOTH(c_ref_protocol_update(g_pc, t), protocol_update(g_pr, t));
    break;
  }
  case 14: {
    g_op = "register";
    MessageType type = (MessageType)(below(4) ? below(16) : below(200));
    MessageHandler h = below(5) == 0 ? NULL : below(2) ? handler_a : handler_b;
    void *ud = below(5) == 0 ? NULL : &g_user[below(4)];
    if (below(4))
      BOTH(c_ref_protocol_register_handler(g_pc, type, h, ud),
           protocol_register_handler(g_pr, type, h, ud));
    else
      BOTH(c_ref_protocol_unregister_handler(g_pc, type),
           protocol_unregister_handler(g_pr, type));
    break;
  }
  case 15: {
    g_op = "stats";
    ProtocolStats sc, sr;
    memset(&sc, 0x5A, sizeof sc);
    memset(&sr, 0x5A, sizeof sr);
    BOTH(c_ref_protocol_get_stats(g_pc, &sc), protocol_get_stats(g_pr, &sr));
    same_u64(memcmp(&sc, &sr, sizeof sc) == 0, 1, "stats out");
    if (below(4) == 0)
      BOTH(c_ref_protocol_reset_stats(g_pc), protocol_reset_stats(g_pr));
    break;
  }
  case 16: {
    g_op = "receive";
    NetworkPacket p;
    BOTH(rc = c_ref_protocol_receive_packet(g_pc, &p),
         rr = protocol_receive_packet(g_pr, &p));
    break;
  }
  case 17: {
    g_op = "shutdown/initialize";
    if (below(2))
      BOTH(c_ref_protocol_shutdown(g_pc), protocol_shutdown(g_pr));
    else
      BOTH(rc = c_ref_protocol_initialize(g_pc),
           rr = protocol_initialize(g_pr));
    break;
  }
  default: {
    g_op = "null protocol";
    BOTH(c_ref_protocol_update(NULL, 1.0f), protocol_update(NULL, 1.0f));
    BOTH(rc = c_ref_protocol_broadcast_packet(NULL, 0, NULL, 0, 0),
         rr = protocol_broadcast_packet(NULL, 0, NULL, 0, 0));
    break;
  }
  }
  same_u64(rc, rr, "return value");
  compare_protocol();
}

int main(void) {
  const uint32_t pure_cases = 40000, seeds = 200, steps = 1500;
  g_op = "pure";
  for (g_seed = 0, g_step = 0; g_step < pure_cases; g_step++) {
    g_rng = g_step * 2654435761u + 9;
    pure_step();
  }
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 13;
    g_now = 0.0f;
    create_pair();
    for (g_step = 0; g_step < steps; g_step++)
      session_step();
    if (g_pc)
      destroy_pair();
  }
  printf("network protocol parity: %u pure cases, %u seeds x %u steps, "
         "%lu comparisons, %lu mismatches\n",
         pure_cases, seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
