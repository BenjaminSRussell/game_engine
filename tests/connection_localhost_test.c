/*
 * connection_localhost_test.c
 * A connection manager client talks over loopback to a scripted peer: a raw UDP
 * socket that sends datagrams the test chooses. It covers receiving a datagram
 * whose header declares a smaller payload than it carries, short datagrams, and
 * disconnect. The scripted peer stands in for a server, because
 * connection_manager_create_server binds a socket but does not accept
 * connections yet.
 */

#include "network/connection_manager.h"

#include <arpa/inet.h>
#include <netinet/in.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

void unified_logger_log(int level, int category, const char *file, int line,
                        const char *function, const char *format, ...) {
    (void)level;
    (void)category;
    (void)file;
    (void)line;
    (void)function;
    (void)format;
}

#define HEADER 16

static void fail(const char *msg) {
    fprintf(stderr, "FAIL: %s\n", msg);
    exit(1);
}

static int open_peer(uint16_t *port_out) {
    int s = socket(AF_INET, SOCK_DGRAM, 0);
    struct sockaddr_in a;
    socklen_t len = sizeof a;
    struct timeval tv = {2, 0};
    if (s < 0)
        fail("peer socket");
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (bind(s, (struct sockaddr *)&a, sizeof a) != 0)
        fail("peer bind");
    if (getsockname(s, (struct sockaddr *)&a, &len) != 0)
        fail("peer getsockname");
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
    *port_out = ntohs(a.sin_port);
    return s;
}

/* Builds a datagram: [type(2)][delivery(1)][sequence(4)][declared size(4)][payload]. */
static size_t build(uint8_t *out, uint32_t declared, const uint8_t *payload, size_t n) {
    uint16_t type = 1;
    uint8_t delivery = 0;
    uint32_t seq = 1;
    memcpy(&out[0], &type, 2);
    memcpy(&out[2], &delivery, 1);
    memcpy(&out[3], &seq, 4);
    memcpy(&out[7], &declared, 4);
    memset(&out[9], 0, 7);
    if (n)
        memcpy(out + HEADER, payload, n);
    return HEADER + n;
}

/* Runs the client's update and receive loop until a packet arrives or the
 * attempts run out. Returns the count of packets received. */
static uint32_t pump(ConnectionManager *m, ConnectionID id, TransportPacket **packets) {
    uint32_t count = 0;
    for (int i = 0; i < 20 && count == 0; i++) {
        connection_manager_update(m, 0.01f);
        if (connection_manager_receive_packets(m, id, packets, &count) != 0)
            count = 0;
        if (count == 0)
            usleep(20000);
    }
    return count;
}

int main(void) {
    uint16_t peer_port = 0;
    int peer = open_peer(&peer_port);
    ConnectionManager *m = connection_manager_create(4);
    if (!m)
        fail("create");

    ConnectionID id = connection_manager_connect(m, "127.0.0.1", peer_port, 5000);
    if (id == 0)
        fail("connect");

    /* Learn the client's address from its first datagram. */
    uint8_t scratch[256];
    struct sockaddr_in client;
    socklen_t clen = sizeof client;
    for (int i = 0; i < 20; i++) {
        connection_manager_update(m, 0.01f);
        if (recvfrom(peer, scratch, sizeof scratch, 0, (struct sockaddr *)&client, &clen) > 0)
            break;
    }
    if (client.sin_port == 0)
        fail("client never sent to the peer");

    /* A short datagram (under the header size) is ignored. */
    {
        uint8_t shortd[4] = {1, 2, 3, 4};
        sendto(peer, shortd, sizeof shortd, 0, (struct sockaddr *)&client, clen);
        TransportPacket *packets = NULL;
        uint32_t count = pump(m, id, &packets);
        if (count != 0)
            fail("short datagram delivered");
        connection_manager_free_packets(packets, count);
    }

    /* Declared size 0 but 100 payload bytes: the packet must not carry more than
     * it declared. Before the fix, the client copied 100 bytes into a 0-byte
     * allocation. */
    {
        uint8_t payload[100];
        uint8_t d[HEADER + 100];
        size_t n;
        memset(payload, 0xCD, sizeof payload);
        n = build(d, 0, payload, sizeof payload);
        sendto(peer, d, n, 0, (struct sockaddr *)&client, clen);
        TransportPacket *packets = NULL;
        uint32_t count = pump(m, id, &packets);
        for (uint32_t i = 0; i < count; i++) {
            if (packets[i].size > 0)
                fail("datagram delivered more payload than its header declared");
        }
        connection_manager_free_packets(packets, count);
    }

    /* Disconnect is accepted and leaves the connection disconnected. */
    if (connection_manager_disconnect(m, id) != 0)
        fail("disconnect");
    if (connection_manager_get_state(m, id) != CONNECTION_DISCONNECTED)
        fail("disconnected state");

    close(peer);
    connection_manager_destroy(m);
    printf("connection localhost tests: ok\n");
    return 0;
}
