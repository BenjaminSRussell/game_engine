/*
 * Golden transcript generator for engine_gameplay_cinematics.
 *
 * Includes the C reference (src/engine/gameplay/cinematics.c) and runs a fixed
 * scenario, printing every observable result. Floats are printed as their raw
 * IEEE-754 bit patterns so the comparison is exact. The Rust test
 * rust/engine_gameplay_cinematics/tests/golden_cinematics.rs replays the same
 * calls and must produce byte-identical output.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/cinematics_golden.c -o cinematics_golden.exe -lm
 */
#include "../../src/engine/gameplay/cinematics.c"

#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

/* Logger stub: the reference logs through this; the transcript does not use it. */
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
static void pv(const char *k, Vec3 v) {
  uint32_t x, y, z;
  memcpy(&x, &v.x, 4);
  memcpy(&y, &v.y, 4);
  memcpy(&z, &v.z, 4);
  printf("%s %08x %08x %08x\n", k, (unsigned)x, (unsigned)y, (unsigned)z);
}
static void pinfo(void) {
  char buf[256];
  memset(buf, 0, sizeof buf);
  cinematic_get_info(buf, sizeof buf);
  printf("info %s\n", buf);
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  Vec3 pa = {0.0f, 1.0f, 2.0f};
  Vec3 pb_ = {3.5f, -1.0f, 0.25f};
  Vec3 ra = {0.0f, 90.0f, 0.0f};
  Vec3 rb = {10.0f, 0.0f, -5.0f};
  Vec3 tz = {0.0f, 0.0f, 0.0f};

  pb("init", cinematic_init());
  unsigned id = cinematic_create_sequence("intro");
  pu("create_intro", id);

  CinematicShot s;
  memset(&s, 0, sizeof s);
  s.position = pa; s.rotation = ra; s.fov = 60.0f; s.duration = 2.0f;
  s.type = CINEMATIC_SHOT_STATIC; s.target_position = tz; s.control_point = tz;
  s.speed = 0.0f; s.look_at_target = false;
  pb("add_shot0", cinematic_add_shot(id, &s));

  s.position = pb_; s.rotation = rb; s.fov = 45.5f; s.duration = 1.5f;
  s.type = CINEMATIC_SHOT_PAN; s.target_position = pa; s.speed = 3.0f;
  s.look_at_target = true;
  pb("add_shot1", cinematic_add_shot(id, &s));

  s.position = pa; s.rotation = ra; s.fov = 70.0f; s.duration = 2.5f;
  s.type = CINEMATIC_SHOT_ORBIT; s.control_point = pb_; s.speed = 1.25f;
  s.look_at_target = true;
  pb("add_shot2", cinematic_add_shot(id, &s));

  s.position = pb_; s.rotation = rb; s.fov = 35.0f; s.duration = 1.0f;
  s.type = CINEMATIC_SHOT_FOLLOW; s.speed = 0.5f; s.look_at_target = false;
  pb("add_shot3", cinematic_add_shot(id, &s));

  pb("add_actor", cinematic_add_actor(id, 7, &pa, &pb_, "walk", 2.0f));
  pb("add_trigger", cinematic_add_trigger(id, CINEMATIC_TRIGGER_TIME, 0.25f, &tz));
  pb("add_action", cinematic_add_action(id, CINEMATIC_ACTION_CAMERA_MOVE, 0.5f, 7));

  pb("play", cinematic_play_sequence(id));
  pb("is_playing_after_play", cinematic_is_playing());
  pinfo();

  /* Direct actor/trigger/action calls must run while a sequence is playing:
   * the reference dereferences g_current_sequence without a NULL check. */
  CinematicActor act;
  memset(&act, 0, sizeof act);
  act.entity_id = 7; act.start_position = pa; act.end_position = pb_;
  act.start_rotation = ra; act.end_rotation = rb; act.start_time = 0.5f;
  act.duration = 2.0f; act.is_active = true;
  snprintf(act.animation, sizeof act.animation, "%s", "walk");
  cinematic_update_actor(&act, 0.5f);
  pv("actor_pos_after_update", act.start_position);
  pb("actor_active", act.is_active);

  CinematicTrigger trg;
  memset(&trg, 0, sizeof trg);
  trg.type = CINEMATIC_TRIGGER_TIME; trg.trigger_time = 0.25f;
  trg.trigger_position = tz; trg.triggered = false;
  cinematic_check_trigger(&trg);
  pb("trigger_triggered", trg.triggered);

  CinematicAction act2;
  memset(&act2, 0, sizeof act2);
  act2.type = CINEMATIC_ACTION_CAMERA_MOVE; act2.execution_time = 0.5f;
  act2.target_id = 7; act2.vector_data = pa; act2.float_data = 0.75f;
  act2.executed = false;
  cinematic_execute_action(&act2);
  pb("action_executed", act2.executed);

  pinfo();

  for (int i = 0; i < 30; i++) {
    cinematic_update(0.1f);
    char label[32];
    snprintf(label, sizeof label, "step%02d_progress", i);
    pf(label, cinematic_get_progress());
    pinfo();
    CinematicSequence *cur = cinematic_get_current_sequence();
    if (cur) {
      pu("  current_shot", cur->current_shot);
      pf("  current_time", cur->current_time);
      pf("  total_duration", cur->total_duration);
      pb("  is_playing", cur->is_playing);
    } else {
      printf("  no_current_sequence\n");
    }
  }

  Vec3 cp, cr;
  float cf = -1.0f;
  cinematic_get_current_camera(&cp, &cr, &cf);
  pv("camera_pos", cp);
  pv("camera_rot", cr);
  pf("camera_fov", cf);

  pu("find_intro", cinematic_find_sequence("intro"));
  pu("find_missing", cinematic_find_sequence("missing"));

  cinematic_set_skippable(id, true);
  pb("skip", cinematic_skip_sequence());
  pb("is_playing_after_skip", cinematic_is_playing());
  pinfo();

  pb("play_again", cinematic_play_sequence(id));
  cinematic_stop_sequence();
  pb("is_playing_after_stop", cinematic_is_playing());
  pinfo();
  pf("progress_after_stop", cinematic_get_progress());

  cinematic_shutdown();
  pu("end", 0);
  return 0;
}
