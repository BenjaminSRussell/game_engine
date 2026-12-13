/*
 * Golden transcript generator for engine_gameplay_save.
 *
 * Includes the C reference (src/engine/gameplay/save_system.c) and runs a
 * fixed scenario of valid calls against a fresh working directory: slots are
 * written, read back, verified, exported, imported and deleted. No corrupt file
 * is ever fed to the C loader. The clock is injected so timestamps are fixed,
 * and TZ is pinned to UTC so the localtime-formatted strings are the same on
 * every machine. rust/engine_gameplay_save/src/golden_tests.rs replays the same
 * calls and must match tests/golden/save.golden byte for byte.
 *
 * Run it in an empty scratch directory: the save slots are files in the working
 * directory (save_slot_<n>.sav).
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/save_golden.c -o save_golden.exe -lm
 */
#include "../../src/engine/gameplay/save_system.c"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

static time_t now_value = 0;
static time_t fixed_clock(void) { return now_value; }

static void pb(const char *k, int v) { printf("%s %d\n", k, v ? 1 : 0); }
static void pu(const char *k, unsigned v) { printf("%s %u\n", k, v); }
static void ps(const char *k, const char *v) {
  printf("%s %s\n", k, v ? v : "null");
}
static void pname(const char *k, u32 slot) { ps(k, save_get_slot_name(slot)); }
static void pinfo(const char *k, u32 slot) {
  char info[128];
  memset(info, 0, sizeof info);
  save_get_info(slot, info, sizeof info);
  printf("%s %s\n", k, info);
}
static void phex(const char *k, const u8 *buf, u32 n) {
  printf("%s %u ", k, n);
  for (u32 i = 0; i < n; i++) printf("%02x", buf[i]);
  printf("\n");
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
  _putenv("TZ=UTC0");
  _tzset();
#else
  setenv("TZ", "UTC0", 1);
  tzset();
#endif

  u8 data_a[32];
  u8 data_b[100];
  for (u32 i = 0; i < sizeof data_a; i++) data_a[i] = (u8)(i * 7 + 3);
  for (u32 i = 0; i < sizeof data_b; i++) data_b[i] = (u8)((i / 10) & 0xff);

  u8 out[256];
  u32 out_size = 0;

  now_value = 1700000000;
  save_set_clock(fixed_clock);
  pb("init", save_init());
  pu("slot_count_fresh", save_get_slot_count());
  pb("exists_0_fresh", save_slot_exists(0));
  pname("name_0_fresh", 0);

  pb("save_0", save_game(0, data_a, sizeof data_a));
  now_value = 1700003600;
  pb("save_1", save_game(1, data_b, sizeof data_b));
  pu("slot_count", save_get_slot_count());
  pb("exists_0", save_slot_exists(0));
  pb("exists_1", save_slot_exists(1));
  pb("exists_2", save_slot_exists(2));
  pname("name_0", 0);
  pname("name_1", 1);
  pname("name_2", 2);
  pu("timestamp_0", save_get_slot_timestamp(0));
  pu("timestamp_1", save_get_slot_timestamp(1));
  pu("timestamp_2", save_get_slot_timestamp(2));
  pinfo("info_0", 0);
  pinfo("info_2", 2);
  pb("verify_0", save_verify(0));
  pb("verify_2", save_verify(2));

  pb("load_0", load_game(0, out, sizeof out, &out_size));
  phex("load_0_data", out, out_size);
  pb("load_1", load_game(1, out, sizeof out, &out_size));
  phex("load_1_data", out, out_size);

  pb("export_0", save_export(0, "exported.sav"));
  pb("import_to_2", save_import("exported.sav", 2));
  pb("exists_2_after_import", save_slot_exists(2));
  pname("name_2_after_import", 2);
  pinfo("info_2_after_import", 2);
  pb("load_2", load_game(2, out, sizeof out, &out_size));
  phex("load_2_data", out, out_size);

  pb("delete_1", delete_save(1));
  pb("exists_1_after_delete", save_slot_exists(1));
  pname("name_1_after_delete", 1);
  pb("verify_1_after_delete", save_verify(1));
  pu("slot_count_after_delete", save_get_slot_count());

  save_cleanup();
  save_shutdown();
  pu("end", 0);
  return 0;
}
