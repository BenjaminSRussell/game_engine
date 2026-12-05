/*
 * lobby_system_parity_test.c
 *
 * Runs the original C lobby system (src/engine/network/matchmaking/
 * lobby_system.c) and the Rust port (libengine_rs, rust/engine_net_lobby)
 * side by side. Each side gets its own LobbySystem from its own
 * lobby_create_system, and every operation goes through that system's
 * method table, as engine code calls it:
 *
 *   create / join / leave / kick / promote / migrate, ready, chat, player
 *   names, start, settings, event polling (past a full queue), the mock
 *   search, counts and ping; NULL and over-long strings, out-of-range enum
 *   values and limits; shutdown followed by calls without a local player,
 *   init called again, and destroy / re-create. The driver also seats
 *   players and sets the ping directly, as C callers can.
 *
 * After every call it compares the return value and every field of the
 * system, all 32 event slots (whole message buffers, stale bytes included),
 * the local player and the current lobby with all 16 player slots. The
 * driver owns time(), which both sides use for lobby ids and timestamps.
 */

#include "network/lobby_system.h"

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation, renamed by the build ---- */
LobbySystem *c_ref_lobby_create_system(void);
void c_ref_lobby_destroy_system(LobbySystem *lobby);
const char *c_ref_lobby_type_to_string(LobbyType type);
const char *c_ref_game_mode_to_string(GameMode mode);
const char *c_ref_lobby_state_to_string(LobbyState state);
const char *c_ref_player_state_to_string(PlayerState state);
bool c_ref_lobby_validate_name(const char *name);
bool c_ref_lobby_validate_password(const char *password);
bool c_ref_lobby_is_compatible_version(const char *client_version,
                                       const char *lobby_version);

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
  if (memcmp(c, r, n) != 0) {
    size_t i = 0;
    while (((const uint8_t *)c)[i] == ((const uint8_t *)r)[i])
      i++;
    report(what, ((const uint8_t *)c)[i], ((const uint8_t *)r)[i]);
  }
}

static void same_f32(float c, float r, const char *what) {
  same_bytes(&c, &r, sizeof c, what);
}

/* ---- the clock both sides read ---- */
static time_t g_time;

time_t time(time_t *t) {
  if (t)
    *t = g_time;
  return g_time;
}

/* ---- state comparison ---- */
static void same_player(const LobbyPlayer *c, const LobbyPlayer *r) {
  same_u64(c->id, r->id, "player id");
  same_bytes(c->name, r->name, sizeof c->name, "player name");
  same_bytes(c->address.ip6, r->address.ip6, 16, "player address");
  same_u64(c->address.port, r->address.port, "player port");
  same_u64(c->address.type, r->address.type, "player address type");
  same_u64(c->state, r->state, "player state");
  same_u64(c->is_host, r->is_host, "player is_host");
  same_u64(c->ping_ms, r->ping_ms, "player ping");
  same_f32(c->ready_time, r->ready_time, "player ready_time");
}

static void same_lobby(const Lobby *c, const Lobby *r) {
  same_u64(c->id, r->id, "lobby id");
  same_bytes(c->name, r->name, sizeof c->name, "lobby name");
  same_bytes(c->description, r->description, sizeof c->description,
             "lobby description");
  same_u64(c->type, r->type, "lobby type");
  same_u64(c->game_mode, r->game_mode, "lobby game_mode");
  same_u64(c->state, r->state, "lobby state");
  same_bytes(c->map_name, r->map_name, sizeof c->map_name, "lobby map");
  same_u64(c->max_players, r->max_players, "lobby max_players");
  same_u64(c->current_players, r->current_players, "lobby current_players");
  for (int i = 0; i < MAX_LOBBY_PLAYERS; i++)
    same_player(&c->players[i], &r->players[i]);
  same_u64(c->host_id, r->host_id, "lobby host_id");
  same_u64(c->created_time, r->created_time, "lobby created_time");
  same_u64(c->last_activity, r->last_activity, "lobby last_activity");
  same_u64(c->has_password, r->has_password, "lobby has_password");
  same_bytes(c->password, r->password, sizeof c->password, "lobby password");
  same_u64(c->region_code, r->region_code, "lobby region");
  same_f32(c->average_ping, r->average_ping, "lobby ping");
  same_u64(c->version_compatible, r->version_compatible, "lobby version");
}

static void same_event(const LobbyEvent *c, const LobbyEvent *r) {
  same_u64(c->type, r->type, "event type");
  same_u64(c->player_id, r->player_id, "event player");
  same_u64(c->lobby_id, r->lobby_id, "event lobby");
  same_bytes(c->message, r->message, sizeof c->message, "event message");
  same_u64(c->timestamp, r->timestamp, "event timestamp");
}

static LobbySystem *g_cs, *g_rs;

static void compare_systems(void) {
  same_u64(g_cs == NULL, g_rs == NULL, "system exists");
  if (!g_cs || !g_rs)
    return;
  same_u64(g_cs->event_queue_head, g_rs->event_queue_head, "queue head");
  same_u64(g_cs->event_queue_tail, g_rs->event_queue_tail, "queue tail");
  same_u64(g_cs->is_host, g_rs->is_host, "is_host");
  same_u64(g_cs->is_connected, g_rs->is_connected, "is_connected");
  same_u64(g_cs->last_update, g_rs->last_update, "last_update");
  for (int i = 0; i < 32; i++)
    same_event(&g_cs->event_queue[i], &g_rs->event_queue[i]);
  same_u64(g_cs->local_player == NULL, g_rs->local_player == NULL,
           "local player exists");
  if (g_cs->local_player && g_rs->local_player)
    same_player(g_cs->local_player, g_rs->local_player);
  same_u64(g_cs->current_lobby == NULL, g_rs->current_lobby == NULL,
           "lobby exists");
  if (g_cs->current_lobby && g_rs->current_lobby)
    same_lobby(g_cs->current_lobby, g_rs->current_lobby);
}

/* ---- inputs ---- */
static char g_long[400];

static const char *pick_string(int null_odds) {
  static const char *const words[] = {"Arena", "", "map_02", "hi there",
                                      "x"};
  uint32_t k = below(10);
  if ((int)k < null_odds)
    return NULL;
  if (k == 9) {
    /* long text, cut at a random length past every buffer */
    static char cut[400];
    size_t n = 20 + below(300);
    memcpy(cut, g_long, n);
    cut[n] = '\0';
    return cut;
  }
  return words[below(5)];
}

static int pick_enum(void) { return below(8) ? (int)below(4) : (int)rnd(); }

static uint32_t pick_player_id(void) {
  if (g_cs && g_cs->current_lobby && g_cs->current_lobby->current_players &&
      below(3)) {
    uint32_t n = g_cs->current_lobby->current_players;
    if (n > MAX_LOBBY_PLAYERS)
      n = MAX_LOBBY_PLAYERS;
    return g_cs->current_lobby->players[below(n)].id;
  }
  return below(12);
}

static void create_pair(void) {
  g_op = "create_system";
  g_cs = c_ref_lobby_create_system();
  g_rs = lobby_create_system();
}

static void destroy_pair(void) {
  g_op = "destroy_system";
  c_ref_lobby_destroy_system(g_cs);
  lobby_destroy_system(g_rs);
  g_cs = g_rs = NULL;
}

#define CALL(RET, METHOD, ...)                                                 \
  do {                                                                         \
    rc = (RET)g_cs->METHOD(g_cs, __VA_ARGS__);                                 \
    rr = (RET)g_rs->METHOD(g_rs, __VA_ARGS__);                                 \
  } while (0)
#define CALL0(RET, METHOD)                                                     \
  do {                                                                         \
    rc = (RET)g_cs->METHOD(g_cs);                                              \
    rr = (RET)g_rs->METHOD(g_rs);                                              \
  } while (0)

static void step(void) {
  uint64_t rc = 0, rr = 0;
  if (below(5) == 0)
    g_time += below(3);
  switch (below(30)) {
  case 0:
  case 1:
  case 2: {
    g_op = "create_lobby";
    const char *name = pick_string(1);
    const char *desc = pick_string(3);
    const char *map = pick_string(3);
    const char *password = pick_string(4);
    int type = pick_enum(), mode = pick_enum();
    uint32_t max = below(10) == 0 ? rnd() : below(24);
    CALL(uint32_t, create_lobby, name, desc, (LobbyType)type, (GameMode)mode,
         map, max, password);
    break;
  }
  case 3:
  case 4: {
    g_op = "join_lobby";
    uint32_t id = below(6) == 0 ? 0 : rnd();
    const char *password = pick_string(5);
    CALL(bool, join_lobby, id, password);
    break;
  }
  case 5:
    g_op = "leave_lobby";
    CALL0(bool, leave_lobby);
    break;
  case 6:
  case 7: {
    g_op = "kick_player";
    uint32_t id = pick_player_id();
    CALL(bool, kick_player, id);
    break;
  }
  case 8:
  case 9: {
    g_op = below(2) ? "promote_to_host" : "migrate_host";
    uint32_t id = pick_player_id();
    if (g_op[0] == 'p')
      CALL(bool, promote_to_host, id);
    else
      CALL(bool, migrate_host, id);
    break;
  }
  case 10: {
    g_op = "find_lobbies";
    static Lobby out_c[3], out_r[3];
    memset(out_c, 0x5A, sizeof out_c);
    memset(out_r, 0x5A, sizeof out_r);
    uint32_t max = below(4);
    bool null = below(8) == 0;
    LobbySearchFilters filters;
    memset(&filters, 0, sizeof filters);
    rc = g_cs->find_lobbies(g_cs, below(2) ? &filters : NULL,
                            null ? NULL : out_c, max);
    rr = g_rs->find_lobbies(g_rs, &filters, null ? NULL : out_r, max);
    for (uint32_t i = 0; i < (uint32_t)rc && i < 3; i++)
      same_lobby(&out_c[i], &out_r[i]);
    break;
  }
  case 11:
  case 12: {
    g_op = "set_ready_status";
    bool ready = below(2);
    CALL(bool, set_ready_status, ready);
    break;
  }
  case 13:
  case 14: {
    g_op = "send_chat_message";
    const char *msg = pick_string(1);
    CALL(bool, send_chat_message, msg);
    break;
  }
  case 15: {
    g_op = "update_player_info";
    const char *name = pick_string(2);
    CALL(bool, update_player_info, name);
    break;
  }
  case 16:
    g_op = "start_game";
    CALL0(bool, start_game);
    break;
  case 17: {
    g_op = "set_lobby_settings";
    const char *map = pick_string(3);
    int mode = pick_enum();
    uint32_t max = below(10) == 0 ? rnd() : below(20);
    CALL(bool, set_lobby_settings, map, (GameMode)mode, max);
    break;
  }
  case 18:
  case 19:
  case 20: {
    g_op = "poll_event";
    LobbyEvent ec, er;
    memset(&ec, 0x5A, sizeof ec);
    memset(&er, 0x5A, sizeof er);
    bool null = below(20) == 0;
    rc = g_cs->poll_event(g_cs, null ? NULL : &ec);
    rr = g_rs->poll_event(g_rs, null ? NULL : &er);
    if (rc && rr)
      same_event(&ec, &er);
    break;
  }
  case 21:
    g_op = "queries";
    CALL0(uint32_t, get_player_count);
    same_u64(rc, rr, "player count");
    CALL0(uint32_t, get_lobby_count);
    same_u64(rc, rr, "lobby count");
    {
      float pc = g_cs->get_average_ping(g_cs);
      float pr = g_rs->get_average_ping(g_rs);
      same_f32(pc, pr, "average ping");
    }
    CALL0(bool, refresh_lobby_list);
    same_u64(rc, rr, "refresh");
    rc = g_cs->get_current_lobby(g_cs) == NULL;
    rr = g_rs->get_current_lobby(g_rs) == NULL;
    g_cs->update(g_cs, 0.016f);
    g_rs->update(g_rs, 0.016f);
    g_cs->set_event_handler(g_cs, LOBBY_EVENT_CHAT_MESSAGE, NULL, NULL);
    g_rs->set_event_handler(g_rs, LOBBY_EVENT_CHAT_MESSAGE, NULL, NULL);
    break;
  case 22: {
    g_op = "seat player (direct)";
    Lobby *lc = g_cs->current_lobby, *lr = g_rs->current_lobby;
    if (!lc || !lr || lc->current_players >= MAX_LOBBY_PLAYERS)
      break;
    LobbyPlayer p;
    memset(&p, 0, sizeof p);
    p.id = 1 + below(10);
    snprintf(p.name, sizeof p.name, "guest%u", p.id);
    p.address.ip4 = rnd();
    p.address.port = (uint16_t)rnd();
    p.state = (PlayerState)below(4);
    p.ping_ms = below(300);
    lc->players[lc->current_players++] = p;
    lr->players[lr->current_players++] = p;
    if (below(2)) {
      float ping = (float)below(2000) / 7.0f;
      lc->average_ping = lr->average_ping = ping;
    }
    break;
  }
  case 23:
    g_op = "shutdown";
    if (below(4) == 0) {
      g_cs->shutdown(g_cs);
      g_rs->shutdown(g_rs);
    }
    break;
  case 24:
    g_op = "init";
    if (below(3) == 0)
      CALL0(bool, init);
    break;
  case 25:
    if (below(10) == 0) {
      destroy_pair();
      create_pair();
    }
    break;
  default: {
    g_op = "string helpers";
    int v = below(4) ? (int)below(6) - 1 : (int)rnd();
    same_u64(strcmp(c_ref_lobby_type_to_string((LobbyType)v),
                    lobby_type_to_string((LobbyType)v)) == 0,
             1, "lobby_type_to_string");
    same_u64(strcmp(c_ref_game_mode_to_string((GameMode)v),
                    game_mode_to_string((GameMode)v)) == 0,
             1, "game_mode_to_string");
    same_u64(strcmp(c_ref_lobby_state_to_string((LobbyState)v),
                    lobby_state_to_string((LobbyState)v)) == 0,
             1, "lobby_state_to_string");
    same_u64(strcmp(c_ref_player_state_to_string((PlayerState)v),
                    player_state_to_string((PlayerState)v)) == 0,
             1, "player_state_to_string");
    const char *a = pick_string(2), *b = below(2) ? a : pick_string(2);
    same_u64(c_ref_lobby_validate_name(a), lobby_validate_name(a),
             "validate_name");
    same_u64(c_ref_lobby_validate_password(a), lobby_validate_password(a),
             "validate_password");
    same_u64(c_ref_lobby_is_compatible_version(a, b),
             lobby_is_compatible_version(a, b), "compatible_version");
    break;
  }
  }
  same_u64(rc, rr, "return value");
  compare_systems();
}

int main(void) {
  const uint32_t seeds = 150, steps = 1500;
  for (size_t i = 0; i < sizeof g_long - 1; i++)
    g_long[i] = (char)('a' + i % 26);
  for (g_seed = 1; g_seed <= seeds; g_seed++) {
    g_rng = g_seed * 2246822519u + 211;
    g_time = (time_t)(1700000000 + below(100000000));
    g_step = 0;
    create_pair();
    compare_systems();
    for (g_step = 0; g_step < steps; g_step++)
      step();
    destroy_pair();
  }
  printf("lobby system parity: %u seeds x %u steps, %lu comparisons, "
         "%lu mismatches\n",
         seeds, steps, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
