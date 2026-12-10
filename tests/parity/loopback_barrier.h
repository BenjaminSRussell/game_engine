/*
 * loopback_barrier.h
 *
 * For the socket parity drivers (tcp_socket_parity_test.c,
 * udp_transport_parity_test.c), which run the C and the Rust side on their
 * own loopback sockets and compare what each call returns.
 *
 * Some socket errors arrive asynchronously: a connect to a closed port is
 * refused when the RST comes back, and a datagram to a closed port comes back
 * as an ICMP port-unreachable that the sender's next call reports as
 * ECONNREFUSED. On macOS loopback packets are processed after the call that
 * sent them returns, so whether the next call already sees the error depends
 * on timing. The two sides then differed: one saw "Connection refused" and
 * the other "Would block" or "Unknown error" (EALREADY).
 *
 * loopback_barrier() waits until every packet already sent on loopback has
 * been processed, without touching the sockets under test (reading SO_ERROR
 * would consume the error the next call is meant to report). It sends one
 * datagram at a time through a socket pair of its own and waits for each to
 * arrive. Loopback input is one FIFO queue, so when the k-th datagram
 * arrives, every packet queued before it has been processed, and so has any
 * reply those packets caused (a SYN-ACK, a RST, an ICMP error), up to
 * LOOPBACK_BARRIER_ROUNDS - 1 replies deep. The TCP handshake is three
 * packets deep, so four rounds cover it.
 *
 * The drivers call it at the start of BOTH(), before the C call and the Rust
 * call it compares, so both calls start from a settled state: whatever either
 * side sent earlier has had its effect. The two sides use separate sockets,
 * so the C call cannot change what the Rust call sees. On Linux loopback
 * delivery mostly finishes before the sending call returns, and the barrier
 * costs a few microseconds per call.
 */
#ifndef LOOPBACK_BARRIER_H
#define LOOPBACK_BARRIER_H

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

#define LOOPBACK_BARRIER_ROUNDS 4

static int g_barrier_tx = -1, g_barrier_rx = -1;
static struct sockaddr_in g_barrier_to;

static void loopback_barrier_fail(const char *what) {
  fprintf(stderr, "loopback barrier: %s failed\n", what);
  exit(2);
}

/* Opens the barrier's own socket pair. Safe to call more than once. */
static void loopback_barrier_open(void) {
  if (g_barrier_rx >= 0)
    return;
  g_barrier_rx = socket(AF_INET, SOCK_DGRAM, 0);
  g_barrier_tx = socket(AF_INET, SOCK_DGRAM, 0);
  if (g_barrier_rx < 0 || g_barrier_tx < 0)
    loopback_barrier_fail("socket");
  memset(&g_barrier_to, 0, sizeof g_barrier_to);
  g_barrier_to.sin_family = AF_INET;
  g_barrier_to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  g_barrier_to.sin_port = 0;
  if (bind(g_barrier_rx, (struct sockaddr *)&g_barrier_to,
           sizeof g_barrier_to) != 0)
    loopback_barrier_fail("bind");
  socklen_t len = sizeof g_barrier_to;
  if (getsockname(g_barrier_rx, (struct sockaddr *)&g_barrier_to, &len) != 0)
    loopback_barrier_fail("getsockname");
}

/* Waits until loopback has processed everything sent before this call.
 * Leaves errno as it found it. Does nothing before loopback_barrier_open(). */
static void loopback_barrier(void) {
  if (g_barrier_rx < 0)
    return;
  int saved = errno;
  for (int round = 0; round < LOOPBACK_BARRIER_ROUNDS; round++) {
    unsigned char b = (unsigned char)round, got;
    if (sendto(g_barrier_tx, &b, 1, 0, (struct sockaddr *)&g_barrier_to,
               sizeof g_barrier_to) != 1)
      loopback_barrier_fail("sendto");
    struct pollfd p = {g_barrier_rx, POLLIN, 0};
    if (poll(&p, 1, 5000) != 1)
      loopback_barrier_fail("poll (no datagram within 5 s)");
    if (recv(g_barrier_rx, &got, 1, 0) != 1 || got != b)
      loopback_barrier_fail("recv");
  }
  errno = saved;
}

#endif
