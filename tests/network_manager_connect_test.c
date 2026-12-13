// Unit test for the server CONNECT path in src/engine/network/network_manager.c:
// a repeated CONNECT from one address+port reuses its slot, one source IP can
// take at most MAX_CLIENTS_PER_ADDRESS slots, and clients silent for longer
// than CONNECTION_TIMEOUT are dropped while active clients stay.
// network_manager.c and packet.c are compiled directly. The socket layer, RPC,
// replication and logger are stubbed here: socket_receive replays packets the
// test queues, so the real network_update() receive loop is exercised.

#include "include/core/logger.h"
#include "include/network/network_manager.h"
#include "include/network/network_replication.h"
#include "include/network/network_types.h"
#include "include/network/packet.h"
#include "include/network/rpc_system.h"
#include "include/network/socket.h"

#include <stdio.h>
#include <string.h>

// Mirrors network_manager.c.
#define EXPECTED_MAX_CLIENTS_PER_ADDRESS 4

static int g_failures;
#define CHECK(cond, ...)                                                       \
  do {                                                                         \
    if (!(cond)) {                                                             \
      g_failures++;                                                            \
      printf("FAIL %s:%d: ", __func__, __LINE__);                              \
      printf(__VA_ARGS__);                                                     \
      printf("\n");                                                            \
    }                                                                          \
  } while (0)

// ---- stubs ---------------------------------------------------------------

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *function, const char *format,
                        ...) {
  (void)level;
  (void)category;
  (void)file;
  (void)line;
  (void)function;
  (void)format;
}

void rpc_init(void) {}
void rpc_shutdown(void) {}
void rpc_update(float delta_time) { (void)delta_time; }
void rpc_process_packet(uint32_t sender_id, const void *packet_data,
                        uint16_t packet_size) {
  (void)sender_id;
  (void)packet_data;
  (void)packet_size;
}
bool network_replication_process_snapshot(const uint8_t *packet_data,
                                          uint32_t packet_size) {
  (void)packet_data;
  (void)packet_size;
  return true;
}
bool network_replication_process_destroy(const uint8_t *packet_data,
                                         uint32_t packet_size) {
  (void)packet_data;
  (void)packet_size;
  return true;
}
void network_replication_process_ack(uint32_t client_id, uint16_t sequence) {
  (void)client_id;
  (void)sequence;
}

static int g_dummy_socket;

NetSocket *socket_create_typed(uint16_t port, NetAddressType type) {
  (void)port;
  (void)type;
  return (NetSocket *)&g_dummy_socket;
}
void socket_close(NetSocket *sock) { (void)sock; }
const char *socket_get_error(void) { return "stub"; }

// Last AUTH_RESPONSE the server sent, decoded.
static int g_auth_count;
static uint32_t g_auth_client_id;
static uint8_t g_auth_success;

bool socket_send(NetSocket *sock, const NetAddress *addr, const void *data,
                 uint32_t size) {
  Packet p;
  (void)sock;
  (void)addr;
  if (size <= MAX_PACKET_SIZE && packet_init_read(&p, data, (uint16_t)size) &&
      packet_get_header(&p).type == PACKET_TYPE_AUTH_RESPONSE) {
    uint32_t id = 0;
    uint8_t ok = 0;
    packet_read_u32(&p, &id);
    packet_read_u8(&p, &ok);
    g_auth_count++;
    g_auth_client_id = id;
    g_auth_success = ok;
  }
  return true;
}

#define QUEUE_CAP 32
static struct {
  NetAddress from;
  uint8_t data[MAX_PACKET_SIZE];
  uint16_t size;
} g_queue[QUEUE_CAP];
static int g_queue_head, g_queue_tail;

int socket_receive(NetSocket *sock, NetAddress *from, void *buffer,
                   uint32_t buffer_size) {
  (void)sock;
  if (g_queue_head == g_queue_tail)
    return 0;
  if (g_queue[g_queue_head].size > buffer_size)
    return -1;
  *from = g_queue[g_queue_head].from;
  memcpy(buffer, g_queue[g_queue_head].data, g_queue[g_queue_head].size);
  return g_queue[g_queue_head++].size;
}

// ---- helpers -------------------------------------------------------------

static NetAddress addr(uint32_t host, uint16_t port) {
  NetAddress a;
  memset(&a, 0, sizeof(a));
  a.type = NET_ADDR_IPV4;
  a.host = host;
  a.port = port;
  return a;
}

static void enqueue(NetAddress from, uint8_t type, const char *username) {
  Packet p;
  packet_init_write(&p, type, 0);
  if (username)
    packet_write_string(&p, username);
  g_queue[g_queue_tail].from = from;
  g_queue[g_queue_tail].size = packet_finalize(&p);
  memcpy(g_queue[g_queue_tail].data, p.buffer, g_queue[g_queue_tail].size);
  g_queue_tail++;
}

// Delivers one packet through network_update without advancing time.
static void deliver(NetAddress from, uint8_t type, const char *username) {
  enqueue(from, type, username);
  network_update(0.0f);
}

static void restart_server(void) {
  network_server_stop();
  g_queue_head = g_queue_tail = 0;
  g_auth_count = 0;
  if (network_server_start("test", 7777, 64, NULL) != 0) {
    printf("FAIL: network_server_start\n");
    g_failures++;
  }
}

static int has_client(uint32_t id) {
  uint32_t ids[64];
  int n = network_server_get_clients(ids, 64);
  int i;
  for (i = 0; i < n; i++)
    if (ids[i] == id)
      return 1;
  return 0;
}

// ---- tests ---------------------------------------------------------------

static void test_connect_flood_from_one_address_is_capped(void) {
  int i;
  restart_server();
  for (i = 0; i < 10; i++)
    deliver(addr(0x0A000001u, (uint16_t)(40000 + i)), PACKET_TYPE_CONNECT,
            "flood");
  CHECK(network_server_get_client_count() <= EXPECTED_MAX_CLIENTS_PER_ADDRESS,
        "10 CONNECTs from one IP took %u slots, cap is %d",
        network_server_get_client_count(), EXPECTED_MAX_CLIENTS_PER_ADDRESS);
  CHECK(network_server_get_client_count() >= 1,
        "no slot granted to the first CONNECT");
  CHECK(g_auth_count == 10 && g_auth_success == 0,
        "over-cap CONNECT got no reject (auth responses %d, last success %u)",
        g_auth_count, g_auth_success);

  // Another host still gets in.
  deliver(addr(0x0A000002u, 40000), PACKET_TYPE_CONNECT, "other");
  CHECK(g_auth_success == 1 && has_client(g_auth_client_id),
        "a different IP was refused after the flood");
}

static void test_repeated_connect_reuses_slot(void) {
  uint32_t first_id;
  int i;
  restart_server();
  deliver(addr(0x0A000001u, 5000), PACKET_TYPE_CONNECT, "alice");
  first_id = g_auth_client_id;
  CHECK(g_auth_count == 1 && g_auth_success == 1, "first CONNECT not accepted");
  for (i = 0; i < 9; i++)
    deliver(addr(0x0A000001u, 5000), PACKET_TYPE_CONNECT, "alice");
  CHECK(network_server_get_client_count() == 1,
        "repeated CONNECT from one address+port took %u slots",
        network_server_get_client_count());
  CHECK(g_auth_count == 10, "repeated CONNECT was not re-accepted (%d replies)",
        g_auth_count);
  CHECK(g_auth_success == 1 && g_auth_client_id == first_id,
        "re-accept carried id %u, expected the existing id %u",
        g_auth_client_id, first_id);
}

static void test_silent_client_is_dropped_and_slot_reusable(void) {
  uint32_t id;
  int i;
  restart_server();
  deliver(addr(0x0A000001u, 5000), PACKET_TYPE_CONNECT, "ghost");
  id = g_auth_client_id;
  CHECK(has_client(id), "client not connected");

  // Just under the timeout: still there.
  for (i = 0; i < 9; i++)
    network_update(1.0f);
  CHECK(has_client(id), "client dropped before CONNECTION_TIMEOUT");

  for (i = 0; i < 3; i++)
    network_update(1.0f);
  CHECK(!has_client(id) && network_server_get_client_count() == 0,
        "client silent for 12 s was not dropped (count %u)",
        network_server_get_client_count());

  // The freed slot is usable again, by the same host.
  deliver(addr(0x0A000001u, 5000), PACKET_TYPE_CONNECT, "ghost");
  CHECK(g_auth_success == 1 && has_client(g_auth_client_id) &&
            g_auth_client_id != id && network_server_get_client_count() == 1,
        "reconnect after timeout failed");
}

static void test_active_client_is_not_dropped(void) {
  uint32_t active_id, silent_id;
  int i;
  restart_server();
  deliver(addr(0x0A000001u, 5000), PACKET_TYPE_CONNECT, "active");
  active_id = g_auth_client_id;
  deliver(addr(0x0A000003u, 5000), PACKET_TYPE_CONNECT, "silent");
  silent_id = g_auth_client_id;

  // 30 s pass. The active client sends a heartbeat or snapshot ack each second.
  for (i = 0; i < 30; i++) {
    enqueue(addr(0x0A000001u, 5000),
            (i % 2) ? PACKET_TYPE_HEARTBEAT : PACKET_TYPE_SNAPSHOT_ACK, NULL);
    network_update(1.0f);
  }
  CHECK(has_client(active_id), "active client was dropped");
  CHECK(!has_client(silent_id), "silent client was not dropped");
  CHECK(network_server_get_client_count() == 1, "client count %u, expected 1",
        network_server_get_client_count());
}

int main(void) {
  test_connect_flood_from_one_address_is_capped();
  test_repeated_connect_reuses_slot();
  test_silent_client_is_dropped_and_slot_reusable();
  test_active_client_is_not_dropped();
  network_server_stop();
  if (g_failures) {
    printf("%d check(s) failed.\n", g_failures);
    return 1;
  }
  printf("All network_manager CONNECT tests passed.\n");
  return 0;
}
