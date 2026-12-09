/*
 * connection_localhost_test.c
 *
 * Drives the connection manager's receive path over loopback. A scripted raw
 * UDP peer sends datagrams to a client connection, and the test checks what the
 * client delivers.
 *
 * White-box on purpose: connection_manager_connect leaves the client socket
 * unbound and sends nothing, so a peer cannot learn its port. The test includes
 * the .c file, binds the client socket to 127.0.0.1:0 itself, and reads the
 * port back, so the scripted peer knows where to send.
 *
 * Covers: a valid datagram (moves CONNECTING to CONNECTED), a short datagram,
 * a datagram whose header declares a smaller payload than it carries (the
 * overflow regression), and disconnect.
 */

#include "../src/engine/network/connection_manager.c"

#include <arpa/inet.h>
#include <stdio.h>

void unified_logger_log(int level, int category, const char *file, int line,
                        const char *function, const char *format, ...) {
    (void)level;
    (void)category;
    (void)file;
    (void)line;
    (void)function;
    (void)format;
}

static void fail(const char *msg) {
    fprintf(stderr, "FAIL: %s\n", msg);
    exit(1);
}

/* [type(2)][delivery(1)][sequence(4)][declared size(4)][pad(7)][payload] */
static size_t build(uint8_t *out, uint32_t declared, const uint8_t *payload, size_t n) {
    uint16_t type = 1;
    uint8_t delivery = 0;
    uint32_t seq = 1;
    memset(out, 0, PACKET_HEADER_SIZE);
    memcpy(&out[0], &type, 2);
    memcpy(&out[2], &delivery, 1);
    memcpy(&out[3], &seq, 4);
    memcpy(&out[7], &declared, 4);
    if (n)
        memcpy(out + PACKET_HEADER_SIZE, payload, n);
    return PACKET_HEADER_SIZE + n;
}

/* Runs update and receive until a packet arrives or the attempts run out. */
static uint32_t pump(ConnectionManager *m, ConnectionID id, TransportPacket **packets) {
    uint32_t count = 0;
    for (int i = 0; i < 25 && count == 0; i++) {
        connection_manager_update(m, 0.01f);
        if (connection_manager_receive_packets(m, id, packets, &count) != 0)
            count = 0;
        if (count == 0)
            usleep(20000);
    }
    return count;
}

static int bind_peer(uint16_t *port_out) {
    int s = socket(AF_INET, SOCK_DGRAM, 0);
    struct sockaddr_in a;
    socklen_t len = sizeof a;
    if (s < 0)
        fail("peer socket");
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (bind(s, (struct sockaddr *)&a, sizeof a) != 0)
        fail("peer bind");
    getsockname(s, (struct sockaddr *)&a, &len);
    *port_out = ntohs(a.sin_port);
    return s;
}

int main(void) {
    uint16_t peer_port = 0;
    int peer = bind_peer(&peer_port);
    ConnectionManager *m = connection_manager_create(4);
    if (!m)
        fail("create");

    ConnectionID id = connection_manager_connect(m, "127.0.0.1", peer_port, 5000);
    if (id == 0)
        fail("connect");

    /* Bind the client socket to a known loopback port so the peer can reach it. */
    Connection *conn = find_connection(m, id);
    if (!conn)
        fail("find connection");
    struct sockaddr_in local;
    memset(&local, 0, sizeof local);
    local.sin_family = AF_INET;
    local.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (bind(conn->socket, (struct sockaddr *)&local, sizeof local) != 0)
        fail("client bind");
    socklen_t llen = sizeof local;
    getsockname(conn->socket, (struct sockaddr *)&local, &llen);
    struct sockaddr_in client_dst = local;

    uint8_t d[PACKET_HEADER_SIZE + 128];
    uint8_t payload[128];
    memset(payload, 0xCD, sizeof payload);

    /* Valid datagram: declared 4 bytes, carries 4. Moves CONNECTING to CONNECTED. */
    {
        size_t n = build(d, 4, payload, 4);
        sendto(peer, d, n, 0, (struct sockaddr *)&client_dst, sizeof client_dst);
        TransportPacket *packets = NULL;
        uint32_t count = pump(m, id, &packets);
        if (count != 1 || packets[0].size != 4)
            fail("valid datagram not delivered with its declared size");
        connection_manager_free_packets(packets, count);
        if (connection_manager_get_state(m, id) != CONNECTION_CONNECTED)
            fail("valid datagram did not connect");
    }

    /* Short datagram, shorter than the header: ignored. */
    {
        uint8_t shortd[4] = {1, 2, 3, 4};
        sendto(peer, shortd, sizeof shortd, 0, (struct sockaddr *)&client_dst, sizeof client_dst);
        TransportPacket *packets = NULL;
        uint32_t count = pump(m, id, &packets);
        if (count != 0)
            fail("short datagram delivered");
        connection_manager_free_packets(packets, count);
    }

    /* Declared 0, carries 100: the client must not deliver a 100-byte packet
     * into a 0-byte allocation. Before the fix it did (heap overflow). */
    {
        size_t n = build(d, 0, payload, 100);
        sendto(peer, d, n, 0, (struct sockaddr *)&client_dst, sizeof client_dst);
        TransportPacket *packets = NULL;
        uint32_t count = pump(m, id, &packets);
        for (uint32_t i = 0; i < count; i++) {
            if (packets[i].size != 0)
                fail("datagram delivered more payload than its header declared");
        }
        connection_manager_free_packets(packets, count);
    }

    if (connection_manager_disconnect(m, id) != 0)
        fail("disconnect");
    if (connection_manager_get_state(m, id) != CONNECTION_DISCONNECTED)
        fail("disconnected state");

    close(peer);
    connection_manager_destroy(m);
    printf("connection localhost tests: ok\n");
    return 0;
}
