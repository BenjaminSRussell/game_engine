/*
 * delta_compression_parity_test.c
 *
 * Runs the original C delta compression
 * (src/engine/network/replication/delta_compression.c) and the Rust port
 * (libengine_rs, rust/engine_net/src/delta_compression.rs) on the same random
 * inputs and compares every result bit for bit:
 *
 *   - bit streams: random mixes of write_bits/read_bits/write_bytes/
 *     read_bytes/flush, including over-long and out-of-room requests;
 *     return values, positions and buffer bytes after every call;
 *   - compressors: random set_state/create_snapshot/acknowledge/
 *     generate_delta/apply_delta/get_state sequences, with deltas fed back
 *     intact, truncated or corrupted; return values, sizes, every public
 *     counter, the current state bytes and the whole snapshot history;
 *   - quantization, checksums and state comparison on ordinary and special
 *     floats.
 *
 * The C reference is built with default flags (these functions have no
 * multiply-add the compiler could fuse). NaN inputs are skipped for
 * delta_quantize_vector3 only: the C code casts NaN to int there, which is
 * undefined (x86-64 gives INT_MIN, arm64 gives 0; Rust gives 0).
 */

#include "network/replication/delta_compression.h"

#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

#if UINTPTR_MAX == 0xFFFFFFFFFFFFFFFFu
/* rust/engine_net/src/delta_compression.rs asserts the same. */
_Static_assert(sizeof(StateSnapshot) == 40, "StateSnapshot layout");
_Static_assert(sizeof(DeltaDiff) == 32, "DeltaDiff layout");
_Static_assert(sizeof(DeltaCompressor) == 2624, "DeltaCompressor layout");
_Static_assert(sizeof(BitStream) == 24, "BitStream layout");
#endif

/* ---- the original C implementation, renamed by the build ---- */
BitStream *c_ref_bitstream_create(u32 buffer_size, bool is_writing);
void c_ref_bitstream_destroy(BitStream *stream);
bool c_ref_bitstream_write_bits(BitStream *stream, u32 value, u32 bit_count);
bool c_ref_bitstream_read_bits(BitStream *stream, u32 *value, u32 bit_count);
bool c_ref_bitstream_write_bytes(BitStream *stream, const void *data, u32 size);
bool c_ref_bitstream_read_bytes(BitStream *stream, void *data, u32 size);
bool c_ref_bitstream_flush(BitStream *stream);
DeltaCompressor *c_ref_delta_compressor_create(void);
void c_ref_delta_compressor_destroy(DeltaCompressor *compressor);
bool c_ref_delta_compressor_set_state(DeltaCompressor *compressor,
                                      const void *state_data, u32 state_size);
bool c_ref_delta_compressor_get_state(const DeltaCompressor *compressor,
                                      void *state_data, u32 *state_size);
bool c_ref_delta_compressor_create_snapshot(DeltaCompressor *compressor);
bool c_ref_delta_compressor_acknowledge_snapshot(DeltaCompressor *compressor,
                                                 u32 sequence);
bool c_ref_delta_compressor_generate_delta(DeltaCompressor *compressor,
                                           u32 base_sequence, void *diff_data,
                                           u32 *diff_size);
bool c_ref_delta_compressor_apply_delta(DeltaCompressor *compressor,
                                        const void *diff_data, u32 diff_size,
                                        u32 base_sequence);
f32 c_ref_delta_quantize_float(f32 value, f32 precision);
f32 c_ref_delta_dequantize_float(f32 quantized_value, f32 precision);
void c_ref_delta_quantize_vector3(const f32 *vector, f32 precision,
                                  u32 *quantized);
void c_ref_delta_dequantize_vector3(const u32 *quantized, f32 precision,
                                    f32 *vector);
u32 c_ref_delta_calculate_checksum(const void *data, u32 size);
bool c_ref_delta_compare_states(const void *state1, const void *state2,
                                u32 size);
void c_ref_delta_print_stats(const DeltaCompressor *compressor);

/* ---- bookkeeping ---- */
static u32 g_rng = 1;
static unsigned long g_checks, g_fail;
static const char *g_what = "";
static u32 g_case;

static u32 rnd(void) {
  u32 x = g_rng;
  x ^= x << 13;
  x ^= x >> 17;
  x ^= x << 5;
  return g_rng = x;
}

static u32 below(u32 n) { return n ? rnd() % n : 0; }

static void mismatch(const char *detail) {
  g_fail++;
  if (g_fail <= 20)
    fprintf(stderr, "MISMATCH %s case %u: %s\n", g_what, g_case, detail);
}

static void same_u32(u32 c, u32 r, const char *detail) {
  g_checks++;
  if (c != r) {
    char msg[200];
    snprintf(msg, sizeof msg, "%s: C %u (0x%08x), Rust %u (0x%08x)", detail, c,
             c, r, r);
    mismatch(msg);
  }
}

static void same_bytes(const void *c, const void *r, size_t n,
                       const char *detail) {
  g_checks++;
  if (n && memcmp(c, r, n) != 0)
    mismatch(detail);
}

static u32 f32_bits(f32 f) {
  u32 u;
  memcpy(&u, &f, 4);
  return u;
}

/* Bit-identical, except that any NaN matches any NaN. */
static void same_f32(f32 c, f32 r, const char *detail) {
  if (isnan(c) && isnan(r)) {
    g_checks++;
    return;
  }
  same_u32(f32_bits(c), f32_bits(r), detail);
}

static f32 random_float(void) {
  static const f32 specials[] = {0.0f,      -0.0f,     INFINITY, -INFINITY,
                                 NAN,       FLT_MAX,   -FLT_MAX, FLT_MIN,
                                 1e-45f,    0.5f,      -0.5f,    1.5f,
                                 -2.5f,     2147483.5f, 1e30f,   -1e30f};
  switch (below(4)) {
  case 0:
    return specials[below(sizeof specials / sizeof specials[0])];
  case 1: {
    u32 bits = rnd();
    f32 f;
    memcpy(&f, &bits, 4);
    return f;
  }
  case 2:
    return ((f32)(i32)rnd()) / 65536.0f;
  default:
    return (f32)(i32)(rnd() % 20001) / 8.0f - 1250.0f;
  }
}

static f32 random_precision(void) {
  static const f32 p[] = {0.0f, 1.0f, 4.0f, 10.0f, 1000.0f, 0.001f, -8.0f};
  return below(3) ? p[below(sizeof p / sizeof p[0])] : random_float();
}

/* ---- bit streams ---- */
static void compare_streams(const BitStream *c, const BitStream *r) {
  same_u32(c->buffer_size, r->buffer_size, "buffer_size");
  same_u32(c->bit_position, r->bit_position, "bit_position");
  same_u32(c->byte_position, r->byte_position, "byte_position");
  same_u32(c->is_writing, r->is_writing, "is_writing");
  same_u32(c->huffman_enabled, r->huffman_enabled, "huffman_enabled");
  same_u32(c->buffer != NULL, r->buffer != NULL, "buffer allocated");
  if (c->buffer && r->buffer)
    same_bytes(c->buffer, r->buffer, c->buffer_size, "buffer bytes");
}

static void bitstream_case(void) {
  g_what = "bitstream";
  u32 size = below(5) == 0 ? 0 : below(40);
  bool writing = below(2);
  BitStream *c = c_ref_bitstream_create(size, writing);
  BitStream *r = bitstream_create(size, writing);
  if (!c || !r) {
    same_u32(c != NULL, r != NULL, "create");
    c_ref_bitstream_destroy(c);
    bitstream_destroy(r);
    return;
  }
  if (!writing && size) {
    for (u32 i = 0; i < size; i++)
      c->buffer[i] = r->buffer[i] = (u8)rnd();
  }
  compare_streams(c, r);
  u32 ops = 1 + below(60);
  for (u32 k = 0; k < ops; k++) {
    u32 op = below(10);
    if (op < 4) {
      u32 value = rnd(), bits = below(36);
      same_u32(c_ref_bitstream_write_bits(c, value, bits),
               bitstream_write_bits(r, value, bits), "write_bits");
    } else if (op < 7) {
      u32 bits = below(36);
      u32 vc = 0xC0FFEEu, vr = 0xC0FFEEu;
      bool null_out = below(16) == 0;
      same_u32(c_ref_bitstream_read_bits(c, null_out ? NULL : &vc, bits),
               bitstream_read_bits(r, null_out ? NULL : &vr, bits),
               "read_bits");
      same_u32(vc, vr, "read_bits value");
    } else if (op == 7) {
      u8 data[16];
      u32 n = below(17);
      for (u32 i = 0; i < 16; i++)
        data[i] = (u8)rnd();
      same_u32(c_ref_bitstream_write_bytes(c, data, n),
               bitstream_write_bytes(r, data, n), "write_bytes");
    } else if (op == 8) {
      u8 dc[16], dr[16];
      memset(dc, 0xAB, sizeof dc);
      memset(dr, 0xAB, sizeof dr);
      u32 n = below(17);
      same_u32(c_ref_bitstream_read_bytes(c, dc, n),
               bitstream_read_bytes(r, dr, n), "read_bytes");
      same_bytes(dc, dr, sizeof dc, "read_bytes data");
    } else {
      same_u32(c_ref_bitstream_flush(c), bitstream_flush(r), "flush");
    }
    compare_streams(c, r);
  }
  c_ref_bitstream_destroy(c);
  bitstream_destroy(r);
}

/* ---- compressors ---- */
static void compare_compressors(const DeltaCompressor *c,
                                const DeltaCompressor *r) {
  for (u32 i = 0; i < DELTA_HISTORY_SIZE; i++) {
    const StateSnapshot *a = &c->history[i], *b = &r->history[i];
    same_u32(a->sequence, b->sequence, "history sequence");
    same_u32(a->state_size, b->state_size, "history state_size");
    same_u32(a->acknowledged, b->acknowledged, "history acknowledged");
    same_u32((u32)a->timestamp, (u32)b->timestamp, "history timestamp");
    same_u32(a->state_data != NULL, b->state_data != NULL, "history data");
    if (a->state_data && b->state_data)
      same_bytes(a->state_data, b->state_data, a->state_size,
                 "history bytes");
  }
  same_u32(c->history_head, r->history_head, "history_head");
  same_u32(c->history_tail, r->history_tail, "history_tail");
  same_u32(c->history_count, r->history_count, "history_count");
  same_u32(c->current_state_size, r->current_state_size, "current size");
  same_bytes(c->current_state, r->current_state, DELTA_MAX_STATE_SIZE,
             "current state bytes (all 4096)");
  same_u32(c->current_sequence, r->current_sequence, "current_sequence");
  same_u32(c->snapshots_created, r->snapshots_created, "snapshots_created");
  same_u32(c->diffs_generated, r->diffs_generated, "diffs_generated");
  same_u32(c->bytes_saved, r->bytes_saved, "bytes_saved");
  same_u32(c->compression_ratio, r->compression_ratio, "compression_ratio");
  same_u32(c->is_initialized, r->is_initialized, "is_initialized");
  same_u32(c->enable_quantization, r->enable_quantization, "quantization");
  same_u32(c->enable_huffman, r->enable_huffman, "huffman");
  same_u32(f32_bits(c->quantization_precision),
           f32_bits(r->quantization_precision), "precision");
}

static u8 g_state[DELTA_MAX_STATE_SIZE + 8];
static u8 g_last_diff[DELTA_MAX_DIFF_SIZE + 64];
static u32 g_last_diff_size;

static void mutate_state(u32 size) {
  u32 changes = below(4) == 0 ? below(size + 1) : below(8);
  for (u32 k = 0; k < changes && size; k++)
    g_state[below(size)] = (u8)rnd();
}

static void compressor_case(void) {
  g_what = "compressor";
  DeltaCompressor *c = c_ref_delta_compressor_create();
  DeltaCompressor *r = delta_compressor_create();
  compare_compressors(c, r);
  u32 size = below(300);
  for (u32 i = 0; i < size; i++)
    g_state[i] = (u8)rnd();
  g_last_diff_size = 0;

  u32 ops = 20 + below(200);
  for (u32 k = 0; k < ops; k++) {
    u32 op = below(20);
    if (op < 4) {
      /* new state: same size, grown, shrunk, or too big */
      u32 roll = below(10);
      if (roll == 0)
        size = DELTA_MAX_STATE_SIZE + below(3);
      else if (roll == 1)
        size = below(DELTA_MAX_STATE_SIZE + 1);
      else if (roll < 4)
        size = below(300);
      if (size <= DELTA_MAX_STATE_SIZE)
        mutate_state(size);
      bool null_data = below(32) == 0;
      same_u32(c_ref_delta_compressor_set_state(c, null_data ? NULL : g_state,
                                                size),
               delta_compressor_set_state(r, null_data ? NULL : g_state, size),
               "set_state");
    } else if (op < 8) {
      same_u32(c_ref_delta_compressor_create_snapshot(c),
               delta_compressor_create_snapshot(r), "create_snapshot");
    } else if (op < 9) {
      u32 seq = below(3) ? c->current_sequence - below(70) : rnd();
      same_u32(c_ref_delta_compressor_acknowledge_snapshot(c, seq),
               delta_compressor_acknowledge_snapshot(r, seq), "acknowledge");
    } else if (op < 14) {
      u32 base = below(4) ? c->current_sequence - below(70) : below(5);
      u32 cap = below(4) ? DELTA_MAX_DIFF_SIZE + 64 : below(64);
      u8 dc[DELTA_MAX_DIFF_SIZE + 64], dr[DELTA_MAX_DIFF_SIZE + 64];
      memset(dc, 0x5A, sizeof dc);
      memset(dr, 0x5A, sizeof dr);
      u32 nc = cap, nr = cap;
      bool okc = c_ref_delta_compressor_generate_delta(c, base, dc, &nc);
      bool okr = delta_compressor_generate_delta(r, base, dr, &nr);
      same_u32(okc, okr, "generate_delta");
      same_u32(nc, nr, "generate_delta size");
      same_bytes(dc, dr, sizeof dc, "generate_delta output buffer");
      if (okc && okr) {
        memcpy(g_last_diff, dc, nc);
        g_last_diff_size = nc;
      }
    } else if (op < 18) {
      u8 diff[DELTA_MAX_DIFF_SIZE + 64];
      u32 n = g_last_diff_size;
      memcpy(diff, g_last_diff, n);
      switch (below(6)) {
      case 0: /* truncate */
        n = below(n + 1);
        break;
      case 1: /* flip a bit */
        if (n)
          diff[below(n)] ^= (u8)(1u << below(8));
        break;
      case 2: /* random garbage */
        n = below(64);
        for (u32 i = 0; i < n; i++)
          diff[i] = (u8)rnd();
        break;
      default:
        break;
      }
      u32 base = below(3) == 0 ? 0 : c->current_sequence - below(70);
      same_u32(c_ref_delta_compressor_apply_delta(c, diff, n, base),
               delta_compressor_apply_delta(r, diff, n, base), "apply_delta");
    } else {
      u8 oc[DELTA_MAX_STATE_SIZE], orr[DELTA_MAX_STATE_SIZE];
      u32 nc = 7, nr = 7;
      same_u32(c_ref_delta_compressor_get_state(c, oc, &nc),
               delta_compressor_get_state(r, orr, &nr), "get_state");
      same_u32(nc, nr, "get_state size");
      same_bytes(oc, orr, nc, "get_state bytes");
    }
    compare_compressors(c, r);
  }
  c_ref_delta_compressor_destroy(c);
  delta_compressor_destroy(r);
}

/* ---- quantization and utilities ---- */
static void scalar_case(void) {
  g_what = "quantize";
  f32 v = random_float(), p = random_precision();
  same_f32(c_ref_delta_quantize_float(v, p), delta_quantize_float(v, p),
           "quantize_float");
  same_f32(c_ref_delta_dequantize_float(v, p), delta_dequantize_float(v, p),
           "dequantize_float");

  f32 vec[3];
  if (isnan(p))
    p = 1.0f; /* NaN precision would make every product NaN */
  for (int i = 0; i < 3; i++) {
    do
      vec[i] = random_float();
    while (isnan(vec[i] * (p == 0.0f ? 1.0f : p)));
  }
  u32 qc[3] = {1, 2, 3}, qr[3] = {1, 2, 3};
  c_ref_delta_quantize_vector3(vec, p, qc);
  delta_quantize_vector3(vec, p, qr);
  for (int i = 0; i < 3; i++)
    same_u32(qc[i], qr[i], "quantize_vector3");

  u32 q[3] = {rnd(), rnd(), below(2) ? qc[2] : rnd()};
  f32 dc[3], dr[3];
  c_ref_delta_dequantize_vector3(q, p, dc);
  delta_dequantize_vector3(q, p, dr);
  for (int i = 0; i < 3; i++)
    same_f32(dc[i], dr[i], "dequantize_vector3");

  g_what = "checksum";
  u8 a[64], b[64];
  u32 n = below(65);
  for (u32 i = 0; i < 64; i++)
    a[i] = b[i] = (u8)rnd();
  if (below(2) && n)
    b[below(n)] ^= 1;
  same_u32(c_ref_delta_calculate_checksum(a, n),
           delta_calculate_checksum(a, n), "checksum");
  same_u32(c_ref_delta_compare_states(a, b, n), delta_compare_states(a, b, n),
           "compare_states");
}

static void null_cases(void) {
  g_what = "null arguments";
  u32 v = 0;
  same_u32(c_ref_bitstream_write_bits(NULL, 1, 1),
           bitstream_write_bits(NULL, 1, 1), "write_bits NULL");
  same_u32(c_ref_bitstream_read_bits(NULL, &v, 1),
           bitstream_read_bits(NULL, &v, 1), "read_bits NULL");
  same_u32(c_ref_bitstream_flush(NULL), bitstream_flush(NULL), "flush NULL");
  same_u32(c_ref_delta_compressor_set_state(NULL, &v, 1),
           delta_compressor_set_state(NULL, &v, 1), "set_state NULL");
  same_u32(c_ref_delta_compressor_create_snapshot(NULL),
           delta_compressor_create_snapshot(NULL), "snapshot NULL");
  same_u32(c_ref_delta_compressor_acknowledge_snapshot(NULL, 1),
           delta_compressor_acknowledge_snapshot(NULL, 1), "ack NULL");
  same_u32(c_ref_delta_calculate_checksum(NULL, 0),
           delta_calculate_checksum(NULL, 0), "checksum NULL 0");
  same_u32(c_ref_delta_calculate_checksum(NULL, 5),
           delta_calculate_checksum(NULL, 5), "checksum NULL 5");
  same_u32(c_ref_delta_compare_states(NULL, &v, 4),
           delta_compare_states(NULL, &v, 4), "compare NULL");
  c_ref_bitstream_destroy(NULL);
  bitstream_destroy(NULL);
  c_ref_delta_compressor_destroy(NULL);
  delta_compressor_destroy(NULL);
  c_ref_delta_print_stats(NULL);
  delta_print_stats(NULL);
}

int main(void) {
  null_cases();
  const u32 streams = 20000, compressors = 3000, scalars = 200000;
  for (g_case = 0; g_case < streams; g_case++)
    bitstream_case();
  for (g_case = 0; g_case < compressors; g_case++)
    compressor_case();
  for (g_case = 0; g_case < scalars; g_case++)
    scalar_case();

  /* Both print through C stdio; the lines must read the same. */
  DeltaCompressor *c = c_ref_delta_compressor_create();
  DeltaCompressor *r = delta_compressor_create();
  c_ref_delta_print_stats(c);
  delta_print_stats(r);
  c_ref_delta_compressor_destroy(c);
  delta_compressor_destroy(r);

  printf("delta compression parity: %u stream cases, %u compressor cases, %u "
         "scalar cases, %lu comparisons, %lu mismatches\n",
         streams, compressors, scalars, g_checks, g_fail);
  if (g_fail && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
