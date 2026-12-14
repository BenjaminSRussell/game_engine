/*
 * audio_core_parity_test.c
 *
 * Runs the original audio core (src/engine/audio/audio_core.c, built with its
 * exported names renamed to c_ref_*) and the Rust port
 * (rust/engine_audio_core) on the same seeded operation sequences and
 * compares them operation by operation.
 *
 * Each side keeps its own process-wide state, and audio_core_init resets it,
 * so every seed starts with shutdown + init on both sides. Each operation
 * runs on the C side, then on the Rust side, with identical arguments, and
 * these are compared:
 *   - every unified_logger_log call (level, category, C function name with
 *     any c_ref_ prefix removed, format, and the formatted message);
 *   - every return value;
 *   - after every operation, a probe: is_initialized, get_playing_count and
 *     the bits of the master, SFX and music volumes (any NaN equals any NaN);
 *   - for audio_core_mix, the whole output buffer plus a guard region past
 *     frames * 2, pre-filled with the same random bits on both sides, sample
 *     by sample by bits (any NaN equals any NaN).
 *
 * Inputs: NULL and long (300-byte) names, data lengths in bytes that are and
 * are not multiples of 4 (including 0, with NULL data), float data with
 * NaN, infinities, -0.0, subnormals and large values, test tones (frequencies
 * including 0, negative, NaN and infinity; durations up to 0.1 s), sound ids
 * past the table, filling both 256-entry tables, volumes and pans including
 * NaN, infinities and out-of-range values, pitches in (0, 1] (steps 1 to
 * 10^6), mixes of 0 to 4096 frames (and NULL with 0 frames), pause / resume /
 * stop-all, update, and every operation while uninitialized.
 *
 * Not generated, because the C code is undefined there (see the crate docs):
 *   - pitches above 1 or <= 0 or NaN (C divides by zero or converts an
 *     out-of-range float);
 *   - negative, NaN or huge tone durations;
 *   - NULL data with a non-zero length, NULL mix buffers with frames;
 *   - mixes that would read a sample past the bytes load_sound copied. The
 *     mixer indexes floats up to the byte length, so the driver keeps a
 *     shadow of every voice (from the C side's return values) with an upper
 *     bound on its position, and stops a voice (an extra compared
 *     operation) before a mix that could read past its copy.
 */

#include "core/logging/unified_logger.h"

#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#define SEEDS 400
#define OPS 400
#define MAX_EVENTS 1024
#define EV_LEN 160
#define MAX_FRAMES 4096
#define GUARD 64
#define POOL_FLOATS 8192
#define MAX_SOUNDS 256

/* ---- the two implementations ---- */
#define DECLARE_API(P)                                                          \
  void P##audio_core_init(void);                                                \
  void P##audio_core_shutdown(void);                                            \
  uint32_t P##audio_core_load_sound(const char *, const float *, uint32_t,      \
                                    uint32_t, uint32_t);                        \
  uint32_t P##audio_core_generate_test_tone(const char *, float, float);        \
  uint32_t P##audio_core_play_sfx(uint32_t, float, float, bool);                \
  void P##audio_core_stop_sound(uint32_t);                                      \
  void P##audio_core_set_sound_volume(uint32_t, float);                         \
  void P##audio_core_set_sound_pitch(uint32_t, float);                          \
  void P##audio_core_set_sound_pan(uint32_t, float);                            \
  void P##audio_core_mix(float *, uint32_t);                                    \
  void P##audio_core_update(float);                                             \
  void P##audio_core_set_master_volume(float);                                  \
  float P##audio_core_get_master_volume(void);                                  \
  void P##audio_core_set_sfx_volume(float);                                     \
  float P##audio_core_get_sfx_volume(void);                                     \
  void P##audio_core_set_music_volume(float);                                   \
  float P##audio_core_get_music_volume(void);                                   \
  int P##audio_core_is_initialized(void);                                       \
  uint32_t P##audio_core_get_playing_count(void);                               \
  void P##audio_core_stop_all_sounds(void);                                     \
  void P##audio_core_pause_all(void);                                           \
  void P##audio_core_resume_all(void);

DECLARE_API(c_ref_)
DECLARE_API()

typedef struct {
  void (*init)(void);
  void (*shutdown)(void);
  uint32_t (*load)(const char *, const float *, uint32_t, uint32_t, uint32_t);
  uint32_t (*tone)(const char *, float, float);
  uint32_t (*play)(uint32_t, float, float, bool);
  void (*stop)(uint32_t);
  void (*set_vol)(uint32_t, float);
  void (*set_pitch)(uint32_t, float);
  void (*set_pan)(uint32_t, float);
  void (*mix)(float *, uint32_t);
  void (*update)(float);
  void (*set_master)(float);
  float (*get_master)(void);
  void (*set_sfx)(float);
  float (*get_sfx)(void);
  void (*set_music)(float);
  float (*get_music)(void);
  int (*is_init)(void);
  uint32_t (*count)(void);
  void (*stop_all)(void);
  void (*pause_all)(void);
  void (*resume_all)(void);
} Api;

#define API_OF(P)                                                               \
  {P##audio_core_init, P##audio_core_shutdown, P##audio_core_load_sound,        \
   P##audio_core_generate_test_tone, P##audio_core_play_sfx,                    \
   P##audio_core_stop_sound, P##audio_core_set_sound_volume,                    \
   P##audio_core_set_sound_pitch, P##audio_core_set_sound_pan,                  \
   P##audio_core_mix, P##audio_core_update, P##audio_core_set_master_volume,    \
   P##audio_core_get_master_volume, P##audio_core_set_sfx_volume,               \
   P##audio_core_get_sfx_volume, P##audio_core_set_music_volume,                \
   P##audio_core_get_music_volume, P##audio_core_is_initialized,                \
   P##audio_core_get_playing_count, P##audio_core_stop_all_sounds,              \
   P##audio_core_pause_all, P##audio_core_resume_all}

static const Api APIS[2] = {API_OF(c_ref_), API_OF()};
static int g_side; /* 0 = C, 1 = Rust */

/* ---- deterministic RNG ---- */
static uint64_t rng_next(uint64_t *s) {
  uint64_t x = *s += 0x9E3779B97F4A7C15ull;
  x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9ull;
  x = (x ^ (x >> 27)) * 0x94D049BB133111EBull;
  return x ^ (x >> 31);
}
static uint32_t rng_below(uint64_t *s, uint32_t n) { return (uint32_t)(rng_next(s) % n); }
static float rng_unit(uint64_t *s) { return (float)(rng_next(s) >> 40) / (float)(1u << 24); }

static float bits_f(uint32_t b) {
  float f;
  memcpy(&f, &b, 4);
  return f;
}
static uint32_t f_bits(float f) {
  uint32_t b;
  memcpy(&b, &f, 4);
  return b;
}
static int same_float(float a, float b) {
  return (isnan(a) && isnan(b)) || f_bits(a) == f_bits(b);
}

/* Any float, weighted towards the interesting ones. */
static float rng_any(uint64_t *s) {
  static const uint32_t special[] = {
      0x00000000u, 0x80000000u, 0x3f800000u, 0xbf800000u, 0x3f000000u,
      0x40000000u, 0x7fc00000u, 0xffc00001u, 0x7f800000u, 0xff800000u,
      0x00000001u, 0x807fffffu, 0x00800000u, 0x7f7fffffu, 0xff7fffffu,
      0x3f7fffffu, 0x3f800001u, 0xbf7fffffu, 0x32000000u, 0x4b800000u};
  switch (rng_below(s, 4)) {
  case 0:
    return bits_f(special[rng_below(s, sizeof special / sizeof special[0])]);
  case 1:
    return bits_f((uint32_t)rng_next(s));
  default:
    return rng_unit(s) * 4.0f - 2.0f;
  }
}

/* A pitch in (0, 1]: step (uint32_t)(1 / pitch) from 1 up to about 10^6. */
static float rng_pitch(uint64_t *s) {
  static const float set[] = {1.0f,  0.9999f, 0.75f, 0.5f,  0.4f,  0.3333334f,
                              0.3f,  0.25f,   0.2f,  0.125f, 0.1f, 0.01f,
                              1e-3f, 1e-6f,   0.50000006f, 0.24999999f};
  if (rng_below(s, 3) == 0)
    return 1e-6f + rng_unit(s) * (1.0f - 1e-6f);
  return set[rng_below(s, sizeof set / sizeof set[0])];
}

/* ---- event streams ---- */
typedef struct {
  char ev[MAX_EVENTS][EV_LEN];
  int n;
  int overflow;
} Stream;

static Stream g_streams[2];
static float g_out[2][MAX_FRAMES * 2 + GUARD];

static unsigned long long g_n_log, g_n_ret, g_n_probe, g_n_samples, g_n_nonzero, g_n_clamped,
    g_n_nan, g_n_ops, g_n_mix, g_n_forced_stop, g_n_load_fail, g_n_play_fail, g_n_sound_full,
    g_n_voice_full, g_n_uninit_ops, g_n_tone;

static void emit(const char *fmt, ...) {
  Stream *s = &g_streams[g_side];
  if (s->n >= MAX_EVENTS) {
    s->overflow = 1;
    return;
  }
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(s->ev[s->n], EV_LEN, fmt, ap);
  va_end(ap);
  s->n++;
}

void unified_logger_log(LogLevel level, LogCategory category, const char *file, int line,
                        const char *function, const char *format, ...) {
  (void)file;
  (void)line;
  char msg[96];
  va_list ap;
  va_start(ap, format);
  vsnprintf(msg, sizeof msg, format ? format : "(null)", ap);
  va_end(ap);
  const char *fn = function ? function : "(null)";
  if (strncmp(fn, "c_ref_", 6) == 0)
    fn += 6;
  emit("log %d %d %s [%s] %s", (int)level, (int)category, fn, format ? format : "(null)",
       msg);
  if (g_side == 0)
    g_n_log++;
}

/* ---- operations ---- */
enum {
  OP_RESET,
  OP_INIT,
  OP_SHUTDOWN,
  OP_LOAD,
  OP_TONE,
  OP_PLAY,
  OP_STOP,
  OP_SET_VOL,
  OP_SET_PITCH,
  OP_SET_PAN,
  OP_MIX,
  OP_UPDATE,
  OP_SET_MASTER,
  OP_SET_SFX,
  OP_SET_MUSIC,
  OP_STOP_ALL,
  OP_PAUSE_ALL,
  OP_RESUME_ALL,
  OP_BURST_LOAD,
  OP_BURST_PLAY,
  OP_COUNT
};

typedef struct {
  int kind;
  uint32_t id;
  float f1, f2;
  bool flag;
  const char *name;
  const float *data;
  uint32_t length;
  uint32_t frames;
  int null_out;
  uint32_t fill_seed;
} Op;

static char g_long_name[301];
static const char *const NAMES[] = {"footstep", "", "a", "music/theme_01.ogg", g_long_name,
                                    NULL};
static float g_pool[POOL_FLOATS];

/* Shadow of the C side's voices, used only to keep mixes inside the copied
 * bytes. */
typedef struct {
  uint32_t id, sound, step;
  uint64_t pos_bound;
  int paused;
} Voice;
static uint32_t g_sound_size[MAX_SOUNDS];
static uint32_t g_sound_count;
static Voice g_voices[MAX_SOUNDS + 8];
static uint32_t g_voice_count;
static uint32_t g_last_id; /* largest id handed out by play */

static uint32_t step_of(float pitch) { return (uint32_t)(1.0f / pitch); }

static void shadow_clear(void) {
  g_sound_count = 0;
  g_voice_count = 0;
}
static Voice *shadow_find(uint32_t id) {
  for (uint32_t i = 0; i < g_voice_count; i++)
    if (g_voices[i].id == id)
      return &g_voices[i];
  return NULL;
}
static void shadow_remove(uint32_t id) {
  for (uint32_t i = 0; i < g_voice_count; i++)
    if (g_voices[i].id == id) {
      memmove(&g_voices[i], &g_voices[i + 1], (g_voice_count - i - 1) * sizeof(Voice));
      g_voice_count--;
      return;
    }
}

/* Whether mixing `frames` frames keeps voice v inside its copied bytes. */
static int voice_safe(const Voice *v, uint32_t frames) {
  uint64_t ds = g_sound_size[v->sound];
  if (ds == 0 || frames == 0)
    return 1;
  uint64_t step = v->step;
  uint64_t maxpos = v->pos_bound + (uint64_t)(frames - 1) * step;
  if (maxpos > ds - 1)
    maxpos = ds - 1;
  uint64_t max_src = maxpos / step;
  return (max_src + 1) * 4 <= ds;
}

static void probe(const Api *a) {
  float m = a->get_master(), s = a->get_sfx(), mu = a->get_music();
#define FB(x) (isnan(x) ? 0x7fc00000u : f_bits(x))
  emit("probe init=%d count=%u master=%08x sfx=%08x music=%08x", a->is_init(), a->count(),
       FB(m), FB(s), FB(mu));
#undef FB
}

static void exec(const Op *op) {
  const Api *a = &APIS[g_side];
  uint32_t r;
  switch (op->kind) {
  case OP_RESET:
    a->shutdown();
    a->init();
    break;
  case OP_INIT:
    a->init();
    break;
  case OP_SHUTDOWN:
    a->shutdown();
    break;
  case OP_LOAD:
    r = a->load(op->name, op->data, op->length, 1 + op->id % 2, 44100);
    emit("ret load len=%u -> %u", op->length, r);
    break;
  case OP_TONE:
    r = a->tone(op->name, op->f1, op->f2);
    emit("ret tone -> %u", r);
    break;
  case OP_PLAY:
    r = a->play(op->id, op->f1, op->f2, op->flag);
    emit("ret play %u -> %u", op->id, r);
    break;
  case OP_STOP:
    a->stop(op->id);
    break;
  case OP_SET_VOL:
    a->set_vol(op->id, op->f1);
    break;
  case OP_SET_PITCH:
    a->set_pitch(op->id, op->f1);
    break;
  case OP_SET_PAN:
    a->set_pan(op->id, op->f1);
    break;
  case OP_MIX: {
    float *out = g_out[g_side];
    uint64_t fs = op->fill_seed;
    for (uint32_t i = 0; i < MAX_FRAMES * 2 + GUARD; i++)
      out[i] = bits_f((uint32_t)rng_next(&fs));
    a->mix(op->null_out ? NULL : out, op->frames);
    break;
  }
  case OP_UPDATE:
    a->update(op->f1);
    break;
  case OP_SET_MASTER:
    a->set_master(op->f1);
    break;
  case OP_SET_SFX:
    a->set_sfx(op->f1);
    break;
  case OP_SET_MUSIC:
    a->set_music(op->f1);
    break;
  case OP_STOP_ALL:
    a->stop_all();
    break;
  case OP_PAUSE_ALL:
    a->pause_all();
    break;
  case OP_RESUME_ALL:
    a->resume_all();
    break;
  case OP_BURST_LOAD:
    for (uint32_t i = 0; i < 300; i++) {
      r = a->load(NAMES[i % 4], g_pool + i, 4 * (1 + i % 16), 1, 44100);
      emit("ret burst load %u -> %u", i, r);
    }
    break;
  case OP_BURST_PLAY:
    for (uint32_t i = 0; i < 300; i++) {
      r = a->play(op->id, 1.0f, op->f2, i & 1);
      emit("ret burst play %u -> %u", i, r);
    }
    break;
  }
  probe(a);
}

/* Runs one operation on both sides; returns 1 if they differ. */
static int run(const Op *op, uint64_t seed, int index, int *printed) {
  for (int side = 0; side < 2; side++) {
    g_side = side;
    g_streams[side].n = 0;
    g_streams[side].overflow = 0;
    exec(op);
  }
  g_side = 0;
  g_n_ops++;
  int bad = 0;
  Stream *c = &g_streams[0], *rs = &g_streams[1];
  if (c->n != rs->n || c->overflow || rs->overflow)
    bad = 1;
  for (int i = 0; i < c->n && i < rs->n; i++)
    if (strcmp(c->ev[i], rs->ev[i]) != 0)
      bad = 1;
  for (int i = 0; i < c->n; i++) {
    if (strncmp(c->ev[i], "ret", 3) == 0)
      g_n_ret++;
    else if (strncmp(c->ev[i], "probe", 5) == 0)
      g_n_probe++;
  }
  int bad_samples = 0;
  if (op->kind == OP_MIX && !op->null_out) {
    g_n_mix++;
    for (uint32_t i = 0; i < MAX_FRAMES * 2 + GUARD; i++) {
      float x = g_out[0][i], y = g_out[1][i];
      if (!same_float(x, y))
        bad_samples++;
      if (i < op->frames * 2) {
        g_n_samples++;
        if (x != 0.0f)
          g_n_nonzero++;
        if (x == 1.0f || x == -1.0f)
          g_n_clamped++;
        if (isnan(x))
          g_n_nan++;
      }
    }
    if (bad_samples)
      bad = 1;
  }
  if (bad && *printed < 4) {
    (*printed)++;
    printf("MISMATCH seed=%llu op=%d kind=%d events C=%d Rust=%d overflow=%d/%d samples=%d\n",
           (unsigned long long)seed, index, op->kind, c->n, rs->n, c->overflow, rs->overflow,
           bad_samples);
    int shown = 0;
    for (int i = 0; i < c->n || i < rs->n; i++) {
      const char *x = i < c->n ? c->ev[i] : "(none)";
      const char *y = i < rs->n ? rs->ev[i] : "(none)";
      if (strcmp(x, y) != 0 && shown++ < 4)
        printf("  [%d] C:    %s\n  [%d] Rust: %s\n", i, x, i, y);
    }
    shown = 0;
    if (op->kind == OP_MIX && !op->null_out)
      for (uint32_t i = 0; i < MAX_FRAMES * 2 + GUARD && shown < 4; i++)
        if (!same_float(g_out[0][i], g_out[1][i])) {
          printf("  out[%u] C=%08x Rust=%08x\n", i, f_bits(g_out[0][i]), f_bits(g_out[1][i]));
          shown++;
        }
  }
  return bad;
}

/* After an operation ran on both sides, update the shadow from the C side. */
static int g_shadow_desync;
static void shadow_after(const Op *op) {
  int init = c_ref_audio_core_is_initialized();
  if (!init) {
    shadow_clear();
  } else {
    unsigned r = 0;
    switch (op->kind) {
    case OP_RESET:
      shadow_clear();
      break;
    case OP_LOAD:
      if (sscanf(g_streams[0].ev[0], "ret load len=%*u -> %u", &r) == 1 && r != UINT32_MAX)
        g_sound_size[g_sound_count++] = op->length;
      else
        g_n_load_fail++;
      break;
    case OP_TONE:
      g_n_tone++;
      if (sscanf(g_streams[0].ev[0], "ret tone -> %u", &r) == 1 && r != UINT32_MAX)
        g_sound_size[g_sound_count++] = (uint32_t)(op->f2 * 44100);
      else
        g_n_load_fail++;
      break;
    case OP_BURST_LOAD:
      for (uint32_t i = 0; i < 300; i++)
        if (sscanf(g_streams[0].ev[i], "ret burst load %*u -> %u", &r) == 1 &&
            r != UINT32_MAX)
          g_sound_size[g_sound_count++] = 4 * (1 + i % 16);
        else
          g_n_sound_full++;
      break;
    case OP_PLAY:
    case OP_BURST_PLAY: {
      int n = op->kind == OP_PLAY ? 1 : 300;
      for (int i = 0; i < n; i++) {
        /* Skip any log lines: find the i-th "ret" event. */
        int seen = -1;
        r = 0;
        for (int e = 0; e < g_streams[0].n; e++)
          if (strncmp(g_streams[0].ev[e], "ret", 3) == 0 && ++seen == i) {
            const char *arrow = strstr(g_streams[0].ev[e], "-> ");
            r = arrow ? (unsigned)strtoul(arrow + 3, NULL, 10) : 0;
            break;
          }
        if (r != 0) {
          Voice v = {r, op->id, step_of(op->f2), 0, 0};
          g_voices[g_voice_count++] = v;
          g_last_id = r;
        } else if (g_voice_count >= MAX_SOUNDS) {
          g_n_voice_full++;
        } else {
          g_n_play_fail++;
        }
      }
      break;
    }
    case OP_STOP:
      shadow_remove(op->id);
      break;
    case OP_SET_PITCH: {
      Voice *v = shadow_find(op->id);
      if (v)
        v->step = step_of(op->f1);
      break;
    }
    case OP_MIX:
      for (uint32_t i = 0; i < g_voice_count; i++)
        if (!g_voices[i].paused)
          g_voices[i].pos_bound += (uint64_t)op->frames * g_voices[i].step;
      for (uint32_t i = g_voice_count; i-- > 0;)
        if (g_voices[i].paused)
          shadow_remove(g_voices[i].id);
      break;
    case OP_STOP_ALL:
      g_voice_count = 0;
      break;
    case OP_PAUSE_ALL:
      for (uint32_t i = 0; i < g_voice_count; i++)
        g_voices[i].paused = 1;
      break;
    default:
      break;
    }
  }
  if (c_ref_audio_core_get_playing_count() != g_voice_count)
    g_shadow_desync = 1;
}

static uint32_t pick_voice_id(uint64_t *s) {
  if (g_voice_count && rng_below(s, 5) != 0)
    return g_voices[rng_below(s, g_voice_count)].id;
  switch (rng_below(s, 4)) {
  case 0:
    return 0;
  case 1:
    return g_last_id + 1;
  case 2:
    return g_last_id ? rng_below(s, g_last_id + 1) : 0;
  default:
    return (uint32_t)rng_next(s);
  }
}

static uint32_t pick_sound_id(uint64_t *s) {
  if (g_sound_count && rng_below(s, 6) != 0)
    return rng_below(s, g_sound_count);
  static const uint32_t odd[] = {0, 255, 256, UINT32_MAX, 1000};
  if (rng_below(s, 2))
    return g_sound_count;
  return odd[rng_below(s, 5)];
}

static Op make_op(uint64_t *s) {
  Op op;
  memset(&op, 0, sizeof op);
  uint32_t w = rng_below(s, 1000);
  /* Cumulative weights (per mille). */
  if (w < 8)
    op.kind = OP_RESET;
  else if (w < 25)
    op.kind = OP_INIT;
  else if (w < 33)
    op.kind = OP_SHUTDOWN;
  else if (w < 123)
    op.kind = OP_LOAD;
  else if (w < 173)
    op.kind = OP_TONE;
  else if (w < 333)
    op.kind = OP_PLAY;
  else if (w < 393)
    op.kind = OP_STOP;
  else if (w < 443)
    op.kind = OP_SET_VOL;
  else if (w < 493)
    op.kind = OP_SET_PITCH;
  else if (w < 543)
    op.kind = OP_SET_PAN;
  else if (w < 773)
    op.kind = OP_MIX;
  else if (w < 793)
    op.kind = OP_UPDATE;
  else if (w < 823)
    op.kind = OP_SET_MASTER;
  else if (w < 853)
    op.kind = OP_SET_SFX;
  else if (w < 873)
    op.kind = OP_SET_MUSIC;
  else if (w < 893)
    op.kind = OP_STOP_ALL;
  else if (w < 933)
    op.kind = OP_PAUSE_ALL;
  else if (w < 973)
    op.kind = OP_RESUME_ALL;
  else if (w < 986)
    op.kind = OP_BURST_LOAD;
  else
    op.kind = OP_BURST_PLAY;

  switch (op.kind) {
  case OP_LOAD: {
    op.name = NAMES[rng_below(s, rng_below(s, 10) == 0 ? 6 : 5)];
    op.id = (uint32_t)rng_next(s);
    uint32_t floats = rng_below(s, 10) == 0 ? rng_below(s, 4) : rng_below(s, 2048);
    op.length = floats * 4;
    if (rng_below(s, 5) == 0)
      op.length += 1 + rng_below(s, 3);
    op.data = g_pool + rng_below(s, POOL_FLOATS - 2049);
    if (op.length == 0 && rng_below(s, 2))
      op.data = NULL;
    break;
  }
  case OP_TONE: {
    static const float freq[] = {0.0f, 440.0f, -440.0f, 20000.0f, 1.0f, 22050.0f};
    op.name = NAMES[rng_below(s, rng_below(s, 10) == 0 ? 6 : 5)];
    switch (rng_below(s, 4)) {
    case 0:
      op.f1 = freq[rng_below(s, 6)];
      break;
    case 1:
      op.f1 = rng_any(s);
      break;
    default:
      op.f1 = rng_unit(s) * 8000.0f;
      break;
    }
    static const float dur[] = {0.0f, -0.0f, 1.0f / 44100.0f, 4.0f / 44100.0f, 0.0002f,
                                0.05f, 1e-9f};
    op.f2 = rng_below(s, 3) == 0 ? dur[rng_below(s, 7)] : rng_unit(s) * 0.1f;
    break;
  }
  case OP_PLAY:
  case OP_BURST_PLAY:
    op.id = pick_sound_id(s);
    op.f1 = rng_below(s, 4) == 0 ? rng_any(s) : rng_unit(s) * 1.5f;
    op.f2 = rng_pitch(s);
    op.flag = rng_below(s, 2);
    break;
  case OP_STOP:
    op.id = pick_voice_id(s);
    break;
  case OP_SET_VOL:
  case OP_SET_PAN:
    op.id = pick_voice_id(s);
    op.f1 = rng_any(s);
    break;
  case OP_SET_PITCH:
    op.id = pick_voice_id(s);
    op.f1 = rng_pitch(s);
    break;
  case OP_MIX:
    switch (rng_below(s, 8)) {
    case 0:
      op.frames = 0;
      op.null_out = rng_below(s, 2);
      break;
    case 1:
      op.frames = 1 + rng_below(s, MAX_FRAMES);
      break;
    default:
      op.frames = 1 + rng_below(s, 512);
      break;
    }
    op.fill_seed = (uint32_t)rng_next(s);
    break;
  case OP_UPDATE:
  case OP_SET_MASTER:
  case OP_SET_SFX:
  case OP_SET_MUSIC:
    op.f1 = rng_any(s);
    break;
  default:
    break;
  }
  return op;
}

int main(void) {
  memset(g_long_name, 'n', 300);
  g_long_name[300] = '\0';

  unsigned long long mismatched_ops = 0, desync_seeds = 0;
  int printed = 0;
  for (uint64_t seed = 1; seed <= SEEDS; seed++) {
    uint64_t s = seed * 0x2545F4914F6CDD1Dull;
    for (uint32_t i = 0; i < POOL_FLOATS; i++)
      g_pool[i] = rng_below(&s, 3) == 0 ? rng_any(&s) : rng_unit(&s) * 2.4f - 1.2f;
    shadow_clear();
    g_last_id = 0;
    g_shadow_desync = 0;

    Op reset;
    memset(&reset, 0, sizeof reset);
    reset.kind = OP_RESET;
    mismatched_ops += run(&reset, seed, -1, &printed);
    shadow_after(&reset);

    for (int i = 0; i < OPS && !g_shadow_desync; i++) {
      Op op = make_op(&s);
      if (!c_ref_audio_core_is_initialized())
        g_n_uninit_ops++;
      if (op.kind == OP_MIX && !op.null_out && c_ref_audio_core_is_initialized()) {
        /* Stop every voice the mix could drive past its copied bytes. */
        for (uint32_t v = g_voice_count; v-- > 0;) {
          if (g_voices[v].paused || voice_safe(&g_voices[v], op.frames))
            continue;
          Op stop;
          memset(&stop, 0, sizeof stop);
          stop.kind = OP_STOP;
          stop.id = g_voices[v].id;
          mismatched_ops += run(&stop, seed, i, &printed);
          shadow_after(&stop);
          g_n_forced_stop++;
        }
      }
      mismatched_ops += run(&op, seed, i, &printed);
      shadow_after(&op);
    }
    if (g_shadow_desync) {
      desync_seeds++;
      printf("SHADOW DESYNC seed=%llu (driver voice model lost track; seed stopped)\n",
             (unsigned long long)seed);
    }
  }
  APIS[0].shutdown();
  APIS[1].shutdown();

  printf("audio_core_parity: %d seeds, %llu ops compared (%llu log, %llu return, %llu probe "
         "events per side), %llu mixes, %llu samples (%llu non-zero, %llu clamped to +-1, %llu "
         "NaN)\n",
         SEEDS, g_n_ops, g_n_log, g_n_ret, g_n_probe, g_n_mix, g_n_samples, g_n_nonzero,
         g_n_clamped, g_n_nan);
  printf("audio_core_parity: %llu tones, %llu failed loads, %llu loads past 256, %llu plays "
         "past 256, %llu other failed plays, %llu ops while uninitialized, %llu safety stops\n",
         g_n_tone, g_n_load_fail, g_n_sound_full, g_n_voice_full, g_n_play_fail, g_n_uninit_ops,
         g_n_forced_stop);
  printf("audio_core_parity: %llu mismatching op(s), %llu desynced seed(s)\n", mismatched_ops,
         desync_seeds);
  int ok = mismatched_ops == 0 && desync_seeds == 0;
  printf("audio_core_parity: %s\n", ok ? "PASSED" : "FAILED");
  return ok || PARITY_REPORT_ONLY ? 0 : 1;
}
