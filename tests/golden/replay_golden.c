/*
 * Golden transcript generator for engine_gameplay_replay.
 *
 * Includes the C reference (src/engine/gameplay/replay_system.c) and runs a
 * fixed scenario of valid calls: record frames and events, stop, save, play
 * back, load the file it just wrote, seek, and stop. No corrupt file is ever fed
 * to the C loader; the only failed load is a path that does not exist. Floats
 * print as raw IEEE-754 bit patterns. rust/engine_gameplay_replay/src/
 * golden_tests.rs replays the same calls and must match tests/golden/
 * replay.golden byte for byte.
 *
 * Run it in an empty scratch directory: replay files are written to the working
 * directory.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/replay_golden.c -o replay_golden.exe -lm
 */
#include "../../src/engine/gameplay/replay_system.c"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

void unified_logger_log(LogLevel level, LogCategory category, const char *file,
                        int line, const char *func, const char *fmt, ...) {
  (void)level; (void)category; (void)file; (void)line; (void)func; (void)fmt;
}

static void pf(const char *k, float v) {
  uint32_t b;
  memcpy(&b, &v, sizeof b);
  printf("%s %08x\n", k, (unsigned)b);
}
static void pu(const char *k, unsigned v) { printf("%s %u\n", k, v); }
static void pb(const char *k, int v) { printf("%s %d\n", k, v ? 1 : 0); }

/* Size and FNV-1a hash of a file's bytes; the file is one this run wrote. */
static void pfile(const char *k, const char *path) {
  FILE *f = fopen(path, "rb");
  if (!f) { printf("%s missing\n", k); return; }
  uint32_t h = 2166136261u;
  unsigned n = 0;
  int c;
  while ((c = fgetc(f)) != EOF) {
    h ^= (uint32_t)(uint8_t)c;
    h *= 16777619u;
    n++;
  }
  fclose(f);
  printf("%s %u %08x\n", k, n, (unsigned)h);
}

static void pinfo(const char *k) {
  char info[256];
  memset(info, 0, sizeof info);
  replay_get_info(info, sizeof info);
  printf("%s %s\n", k, info);
}

static void pcounts(const char *k) {
  printf("%s frames %u events %u\n", k, replay_get_frame_count(),
         replay_get_event_count());
  pf("  duration", replay_get_duration());
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif

  pb("init", replay_init());
  pb("is_recording_fresh", replay_is_recording());
  pb("is_playing_fresh", replay_is_playing());
  pinfo("info_fresh");

  pb("start_recording", replay_start_recording("arena_one", 3));
  pb("start_recording_again", replay_start_recording("other", 4));
  pb("is_recording", replay_is_recording());
  pb("start_playback_while_recording", replay_start_playback());

  replay_add_frame(0.0f);
  replay_add_input_event(1, 2, 5);
  replay_add_position_event(1, 1.5f, 0.0f, -2.25f);
  replay_add_frame(0.5f);
  replay_add_rotation_event(1, 0.1f, 0.2f, 0.3f);
  replay_add_frame(1.0f);
  replay_add_input_event(2, 7, 0);
  pcounts("recorded");
  pinfo("info_recorded");

  replay_stop_recording();
  pb("is_recording_after_stop", replay_is_recording());
  pb("save", replay_save("replay.rpl"));
  pfile("file", "replay.rpl");

  pb("start_playback_1", replay_start_playback());
  replay_update(0.25f);
  pb("playing_after_0.25", replay_is_playing());
  replay_update(0.5f);
  pb("playing_after_0.75", replay_is_playing());
  replay_update(1.0f);
  pb("playing_after_1.75", replay_is_playing());

  pb("load", replay_load("replay.rpl"));
  pcounts("loaded");
  pinfo("info_loaded");

  pb("start_playback_2", replay_start_playback());
  replay_seek_to_frame(1);
  pb("playing_after_seek", replay_is_playing());
  replay_update(0.0f);
  pb("playing_after_seek_0", replay_is_playing());
  replay_update(0.5f);
  pb("playing_after_seek_0.5", replay_is_playing());

  pb("load_missing", replay_load("missing.rpl"));
  replay_stop_playback();
  pb("playing_after_stop", replay_is_playing());

  replay_shutdown();
  pu("end", 0);
  return 0;
}
