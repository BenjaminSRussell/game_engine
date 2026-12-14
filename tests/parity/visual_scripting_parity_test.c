/*
 * visual_scripting_parity_test.c
 *
 * Runs the original C node graph (src/engine/scripting/visual_scripting.c,
 * its exported names renamed to c_ref_*) and the Rust port (libengine_rs,
 * rust/engine_scripting_visual) side by side. Each operation runs on a C
 * graph and on a Rust graph with identical arguments:
 *
 *   - create (including a failed node or link array) and destroy (and NULL);
 *   - add_node for every node type, long / 63-byte / empty titles, slots
 *     poisoned beforehand (title bytes, pin arrays, counts) so untouched
 *     fields and strncpy padding are visible, and past capacity;
 *   - connect with real, unknown, reversed and duplicate pins, and past the
 *     link capacity;
 *   - execute from valid, invalid and pin-less entries and a NULL graph;
 *   - a seeded random phase of the above. A walk that would loop forever
 *     (it does on both sides) is detected by replaying it on the C graph
 *     first and skipped.
 *
 * After every op the driver compares the return value, every field of the
 * graph, of all node slots (whole capacity, every pin including padding-free
 * fields) and all link slots, the allocator calls (size, strategy, flags and
 * which block is freed), and the bytes written to stdout and stderr (both
 * redirected to files; the report goes to a duplicate of the original
 * stdout).
 */

#define _GNU_SOURCE

#include "core/memory/unified_memory_allocator.h"
#include "scripting/visual_scripting.h"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <io.h>
#define PARITY_DUP _dup
#define PARITY_FDOPEN _fdopen
#define PARITY_NULL_DEVICE "NUL"
#else
#include <unistd.h>
#define PARITY_DUP dup
#define PARITY_FDOPEN fdopen
#define PARITY_NULL_DEVICE "/dev/null"
#endif

#ifndef PARITY_REPORT_ONLY
#define PARITY_REPORT_ONLY 0
#endif

/* ---- the original C implementation (exported names renamed by the build) ---- */
VSGraph *c_ref_vs_graph_create(void);
void c_ref_vs_graph_destroy(VSGraph *graph);
VSNodeID c_ref_vs_graph_add_node(VSGraph *graph, const char *title, u32 type_id);
void c_ref_vs_graph_connect(VSGraph *graph, VSPinID from, VSPinID to);
void c_ref_vs_graph_execute(VSGraph *graph, VSNodeID entry_node);

/* The Rust port exports the original names; the header declares them. */

/* ---- report ---- */
static FILE *rep;
static unsigned long checks, mismatches;
static const char *op_name = "";

#define CHECK(cond, ...)                                                       \
  do {                                                                         \
    checks++;                                                                  \
    if (!(cond)) {                                                             \
      mismatches++;                                                            \
      if (mismatches <= 40) {                                                  \
        fprintf(rep, "MISMATCH [%s] ", op_name);                               \
        fprintf(rep, __VA_ARGS__);                                             \
        fputc('\n', rep);                                                      \
      }                                                                        \
    }                                                                          \
  } while (0)

/* ---- the allocator both sides call, provided by the driver ---- */
enum { SIDE_C = 0, SIDE_RS = 1, MAX_EVENTS = 64, MAX_BLOCKS = 4096 };

typedef struct {
  int kind; /* 0 alloc, 1 free */
  size_t size;
  int strategy;
  int flags;
  int block; /* ordinal of the block on its side; -1 = unknown / failed */
} AllocEvent;

static int side = -1; /* -1: not recording */
static AllocEvent events[2][MAX_EVENTS];
static int nevents[2];
static void *blocks[2][MAX_BLOCKS];
static int nblocks[2];
static size_t fail_size = (size_t)-1;

static void record(AllocEvent ev) {
  if (side < 0)
    return;
  if (nevents[side] < MAX_EVENTS)
    events[side][nevents[side]] = ev;
  nevents[side]++;
}

void *unified_memory_alloc(size_t size, MemoryStrategy strategy,
                           MemoryFlags flags, const char *file, int line,
                           const char *function) {
  (void)file;
  (void)line;
  (void)function;
  AllocEvent ev = {0, size, (int)strategy, (int)flags, -1};
  void *p = NULL;
  if (size != fail_size) {
    p = malloc(size ? size : 1);
    /* Zeroed only when asked for, like the real allocator; garbage otherwise
     * so a missing memset shows up. */
    memset(p, (flags & MEMORY_FLAG_ZERO) ? 0 : 0xA5, size);
    if (side >= 0 && nblocks[side] < MAX_BLOCKS) {
      ev.block = nblocks[side];
      blocks[side][nblocks[side]++] = p;
    }
  }
  record(ev);
  return p;
}

void unified_memory_free(void *ptr, const char *file, int line,
                         const char *function) {
  (void)file;
  (void)line;
  (void)function;
  AllocEvent ev = {1, 0, 0, 0, -1};
  if (side >= 0) {
    for (int i = 0; i < nblocks[side]; i++) {
      if (blocks[side][i] == ptr) {
        ev.block = i;
        blocks[side][i] = NULL;
        break;
      }
    }
  }
  record(ev);
  free(ptr);
}

/* ---- stdout / stderr capture ---- */
#define OUT_PATH "visual_scripting_parity.out"
#define ERR_PATH "visual_scripting_parity.err"
#define CAP 65536

static long out_off, err_off;
static char cap_out[2][CAP], cap_err[2][CAP];
static size_t cap_out_n[2], cap_err_n[2];

static size_t take(const char *path, long *off, char *buf) {
  fflush(stdout);
  fflush(stderr);
  FILE *f = fopen(path, "rb");
  if (!f)
    return 0;
  fseek(f, *off, SEEK_SET);
  size_t n = fread(buf, 1, CAP - 1, f);
  buf[n] = 0;
  /* Skip anything past the buffer so the next op starts clean. */
  fseek(f, 0, SEEK_END);
  *off = ftell(f);
  fclose(f);
  return n;
}

static void begin_side(int s) {
  take(OUT_PATH, &out_off, cap_out[s]);
  take(ERR_PATH, &err_off, cap_err[s]);
  side = s;
  nevents[s] = 0;
}

static void end_side(int s) {
  side = -1;
  cap_out_n[s] = take(OUT_PATH, &out_off, cap_out[s]);
  cap_err_n[s] = take(ERR_PATH, &err_off, cap_err[s]);
}

static unsigned long long traced_out, traced_err, alloc_calls;

static void compare_effects(void) {
  traced_out += cap_out_n[0];
  traced_err += cap_err_n[0];
  alloc_calls += (unsigned long long)nevents[0];
  CHECK(cap_out_n[0] == cap_out_n[1] &&
            memcmp(cap_out[0], cap_out[1], cap_out_n[0]) == 0,
        "stdout C=\"%s\" Rust=\"%s\"", cap_out[0], cap_out[1]);
  CHECK(cap_err_n[0] == cap_err_n[1] &&
            memcmp(cap_err[0], cap_err[1], cap_err_n[0]) == 0,
        "stderr C=\"%s\" Rust=\"%s\"", cap_err[0], cap_err[1]);
  CHECK(nevents[0] == nevents[1], "allocator calls C=%d Rust=%d", nevents[0],
        nevents[1]);
  int n = nevents[0] < nevents[1] ? nevents[0] : nevents[1];
  if (n > MAX_EVENTS)
    n = MAX_EVENTS;
  for (int i = 0; i < n; i++) {
    AllocEvent a = events[0][i], b = events[1][i];
    CHECK(a.kind == b.kind && a.size == b.size && a.strategy == b.strategy &&
              a.flags == b.flags && a.block == b.block,
          "allocator call %d: C=(%d,%zu,%d,%d,#%d) Rust=(%d,%zu,%d,%d,#%d)", i,
          a.kind, a.size, a.strategy, a.flags, a.block, b.kind, b.size,
          b.strategy, b.flags, b.block);
  }
}

/* ---- state comparison ---- */
static void compare_pin(const VSPin *a, const VSPin *b, u32 node, const char *dir,
                        int idx) {
  CHECK(a->id == b->id && a->node_id == b->node_id && a->type == b->type &&
            a->direction == b->direction && a->is_connected == b->is_connected,
        "node %u %s[%d]: C=(id %#x node %u type %d dir %d conn %d) "
        "Rust=(id %#x node %u type %d dir %d conn %d)",
        node, dir, idx, a->id, a->node_id, a->type, a->direction,
        a->is_connected, b->id, b->node_id, b->type, b->direction,
        b->is_connected);
  CHECK(memcmp(a->name, b->name, sizeof a->name) == 0, "node %u %s[%d] name",
        node, dir, idx);
  CHECK(memcmp(&a->default_value, &b->default_value,
               sizeof a->default_value) == 0,
        "node %u %s[%d] default_value bytes", node, dir, idx);
}

static void compare_graph(const VSGraph *a, const VSGraph *b) {
  CHECK((a == NULL) == (b == NULL), "graph null C=%d Rust=%d", a == NULL,
        b == NULL);
  if (!a || !b)
    return;
  CHECK(a->node_count == b->node_count && a->node_capacity == b->node_capacity &&
            a->link_count == b->link_count &&
            a->link_capacity == b->link_capacity &&
            a->current_node == b->current_node,
        "graph C=(nodes %u/%u links %u/%u cur %u) Rust=(nodes %u/%u links "
        "%u/%u cur %u)",
        a->node_count, a->node_capacity, a->link_count, a->link_capacity,
        a->current_node, b->node_count, b->node_capacity, b->link_count,
        b->link_capacity, b->current_node);
  CHECK((a->nodes == NULL) == (b->nodes == NULL), "nodes null C=%d Rust=%d",
        a->nodes == NULL, b->nodes == NULL);
  CHECK((a->links == NULL) == (b->links == NULL), "links null C=%d Rust=%d",
        a->links == NULL, b->links == NULL);
  if (a->nodes && b->nodes && a->node_capacity == b->node_capacity) {
    for (u32 i = 0; i < a->node_capacity; i++) {
      const VSNode *x = &a->nodes[i], *y = &b->nodes[i];
      CHECK(x->id == y->id && x->type_id == y->type_id &&
                x->input_count == y->input_count &&
                x->output_count == y->output_count,
            "node %u C=(id %u type %u in %u out %u) Rust=(id %u type %u in %u "
            "out %u)",
            i, x->id, x->type_id, x->input_count, x->output_count, y->id,
            y->type_id, y->input_count, y->output_count);
      CHECK(memcmp(x->title, y->title, sizeof x->title) == 0,
            "node %u title C=\"%.64s\" Rust=\"%.64s\"", i, x->title, y->title);
      CHECK(memcmp(&x->position, &y->position, sizeof x->position) == 0,
            "node %u position bytes", i);
      for (int p = 0; p < 8; p++) {
        compare_pin(&x->inputs[p], &y->inputs[p], i, "in", p);
        compare_pin(&x->outputs[p], &y->outputs[p], i, "out", p);
      }
    }
  }
  if (a->links && b->links && a->link_capacity == b->link_capacity) {
    for (u32 i = 0; i < a->link_capacity; i++) {
      CHECK(a->links[i].from_pin == b->links[i].from_pin &&
                a->links[i].to_pin == b->links[i].to_pin,
            "link %u C=(%#x->%#x) Rust=(%#x->%#x)", i, a->links[i].from_pin,
            a->links[i].to_pin, b->links[i].from_pin, b->links[i].to_pin);
    }
  }
}

/* ---- paired operations ---- */
static VSGraph *gc, *gr; /* the C graph and the Rust graph */

static void op_create(const char *name) {
  op_name = name;
  begin_side(SIDE_C);
  gc = c_ref_vs_graph_create();
  end_side(SIDE_C);
  begin_side(SIDE_RS);
  gr = vs_graph_create();
  end_side(SIDE_RS);
  compare_effects();
  compare_graph(gc, gr);
}

static void op_destroy(const char *name) {
  op_name = name;
  begin_side(SIDE_C);
  c_ref_vs_graph_destroy(gc);
  end_side(SIDE_C);
  begin_side(SIDE_RS);
  vs_graph_destroy(gr);
  end_side(SIDE_RS);
  compare_effects();
  gc = gr = NULL;
}

static VSNodeID op_add(const char *name, const char *title, u32 type_id) {
  op_name = name;
  begin_side(SIDE_C);
  VSNodeID a = c_ref_vs_graph_add_node(gc, title, type_id);
  end_side(SIDE_C);
  begin_side(SIDE_RS);
  VSNodeID b = vs_graph_add_node(gr, title, type_id);
  end_side(SIDE_RS);
  CHECK(a == b, "add_node(\"%.20s\", %u) C=%#x Rust=%#x", title, type_id, a, b);
  compare_effects();
  compare_graph(gc, gr);
  return a;
}

static void op_connect(const char *name, VSPinID from, VSPinID to) {
  op_name = name;
  begin_side(SIDE_C);
  c_ref_vs_graph_connect(gc, from, to);
  end_side(SIDE_C);
  begin_side(SIDE_RS);
  vs_graph_connect(gr, from, to);
  end_side(SIDE_RS);
  compare_effects();
  compare_graph(gc, gr);
}

/* The pin get_pin in the C file would find: nodes in order, inputs first. */
static const VSPin *find_pin(const VSGraph *g, VSPinID id) {
  for (u32 i = 0; i < g->node_count; i++) {
    const VSNode *n = &g->nodes[i];
    for (u32 j = 0; j < n->input_count && j < 8; j++)
      if (n->inputs[j].id == id)
        return &n->inputs[j];
    for (u32 j = 0; j < n->output_count && j < 8; j++)
      if (n->outputs[j].id == id)
        return &n->outputs[j];
  }
  return NULL;
}

/* Replays the walk vs_graph_execute does. False if it would revisit a node,
 * which means it never ends (on either side), so the op is skipped. */
static bool walk_terminates(const VSGraph *g, VSNodeID entry) {
  if (!g || !g->nodes || entry >= g->node_count)
    return true;
  const VSNode *cur = &g->nodes[entry];
  for (u32 steps = 0; steps <= g->node_count; steps++) {
    if (!(cur->output_count > 0 && cur->outputs[0].type == VS_PIN_FLOW))
      return true;
    const VSNode *next = NULL;
    for (u32 i = 0; i < g->link_count; i++) {
      if (g->links[i].from_pin != cur->outputs[0].id)
        continue;
      const VSPin *target = find_pin(g, g->links[i].to_pin);
      if (target) {
        if (target->node_id < g->node_count)
          next = &g->nodes[target->node_id];
        break;
      }
    }
    if (!next)
      return true;
    cur = next;
  }
  return false;
}

static unsigned long skipped_loops;

static void op_execute(const char *name, VSNodeID entry, bool null_graph) {
  op_name = name;
  if (!null_graph && !walk_terminates(gc, entry)) {
    skipped_loops++;
    return;
  }
  begin_side(SIDE_C);
  c_ref_vs_graph_execute(null_graph ? NULL : gc, entry);
  end_side(SIDE_C);
  begin_side(SIDE_RS);
  vs_graph_execute(null_graph ? NULL : gr, entry);
  end_side(SIDE_RS);
  compare_effects();
  compare_graph(gc, gr);
}

/* Applies the same poison to the next free node slot of both graphs. */
static void poison_next(int how) {
  VSNode *slots[2] = {&gc->nodes[gc->node_count], &gr->nodes[gr->node_count]};
  for (int s = 0; s < 2; s++) {
    VSNode *n = slots[s];
    memset(n->title, 'Z', sizeof n->title);
    memset(&n->position, 0x3C, sizeof n->position);
    for (int p = 0; p < 8; p++) {
      memset(n->inputs[p].name, 'i', sizeof n->inputs[p].name);
      memset(n->outputs[p].name, 'o', sizeof n->outputs[p].name);
      n->inputs[p].default_value.i_val = 0x1234 + p;
      n->outputs[p].default_value.f_val = 2.5f;
      n->inputs[p].is_connected = true;
    }
    if (how == 1) {
      /* A pin-less node type keeps these: input pins 0x5000 + slot * 16 + p
       * and a flow output 0x7700 + slot, so the walk can pass through it. */
      u32 slot = s == 0 ? gc->node_count : gr->node_count;
      n->input_count = 3;
      for (int p = 0; p < 3; p++)
        n->inputs[p].id = 0x5000 + (slot << 4) + (u32)p;
      n->output_count = 2;
      n->outputs[0].id = 0x7700 + slot;
      n->outputs[0].type = VS_PIN_FLOW;
      n->outputs[1].id = 0x7800 + slot;
      n->outputs[1].type = VS_PIN_INT;
    }
  }
}

static VSPinID flow_out(VSNodeID n) { return gc->nodes[n].outputs[0].id; }
static VSPinID flow_in(VSNodeID n) { return gc->nodes[n].inputs[0].id; }

/* ---- seeded random phase ---- */
static uint32_t rng = 0x5EED1234u;
static uint32_t next_rand(void) {
  rng = rng * 1664525u + 1013904223u;
  return rng >> 8;
}

static void random_round(int ops) {
  op_create("rand create");
  char title[96];
  for (int i = 0; i < ops; i++) {
    uint32_t r = next_rand() % 100;
    if (r < 35) {
      size_t len = next_rand() % 80;
      for (size_t k = 0; k < len; k++)
        title[k] = (char)(' ' + next_rand() % 95);
      title[len] = 0;
      if (gc->node_count < gc->node_capacity && next_rand() % 4 == 0)
        poison_next((int)(next_rand() % 2));
      op_add("rand add", title, next_rand() % 5);
    } else if (r < 75) {
      VSPinID from, to;
      u32 n = gc->node_count;
      if (n >= 2 && next_rand() % 5 != 0) {
        /* Forward flow link: from node a's output 0 to node b > a's input. */
        u32 a = next_rand() % (n - 1);
        u32 b = a + 1 + next_rand() % (n - 1 - a);
        from = gc->nodes[a].outputs[0].id;
        to = gc->nodes[b].inputs[next_rand() % 2].id;
        if (gc->nodes[a].output_count == 0 || gc->nodes[b].input_count == 0) {
          from = next_rand() % 0x50000;
          to = next_rand() % 0x50000;
        }
      } else if (n > 0 && next_rand() % 2 == 0) {
        /* Any pin-shaped id, in any direction (may link backwards). */
        from = ((next_rand() % n) << 16) | (1 + next_rand() % 3);
        to = ((next_rand() % n) << 16) | (1 + next_rand() % 3);
      } else {
        from = next_rand() % 8 == 0 ? 0 : (next_rand() % 0x50000);
        to = next_rand() % 0x50000;
      }
      op_connect("rand connect", from, to);
    } else {
      u32 n = gc->node_count;
      VSNodeID entry = next_rand() % (n + 3);
      op_execute("rand execute", entry, next_rand() % 20 == 0);
    }
  }
  op_destroy("rand destroy");
}

int main(void) {
  rep = PARITY_FDOPEN(PARITY_DUP(1), "w");
  if (!rep)
    return 2;
  fflush(stdout);
  fflush(stderr);
  if (!freopen(OUT_PATH, "wb", stdout) || !freopen(ERR_PATH, "wb", stderr)) {
    fprintf(rep, "cannot redirect stdout/stderr\n");
    return 2;
  }

  /* -- scripted scenario -- */
  op_create("create");
  VSNodeID entry = op_add("add entry", "Event: Start", VS_NODE_ENTRY);
  VSNodeID p1 = op_add("add print", "Print String", VS_NODE_PRINT);
  VSNodeID p2 = op_add("add print 2", "Second", VS_NODE_PRINT);
  poison_next(1);
  VSNodeID addf = op_add("add poisoned add_float", "Add Float", VS_NODE_ADD_FLOAT);
  VSNodeID xf = op_add("add set_transform", "Set Transform", VS_NODE_SET_TRANSFORM);
  poison_next(0);
  op_add("add long title", "0123456789012345678901234567890123456789012345678"
                           "9012345678901234567890123456789",
         99);
  poison_next(0);
  op_add("add 63-byte title",
         "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijk", 1);
  poison_next(0);
  op_add("add empty title", "", 0);
  poison_next(0);
  VSNodeID lone = op_add("add poisoned print", "hi", VS_NODE_PRINT);

  op_connect("entry -> p1", flow_out(entry), flow_in(p1));
  op_connect("p1 -> p2", flow_out(p1), flow_in(p2));
  op_connect("p2 -> add_float poisoned pin", flow_out(p2), flow_in(addf));
  op_connect("add_float poisoned out -> missing pin", flow_out(addf), 0x9999);
  op_connect("unknown pins", 0xDEAD, 0xBEEF);
  op_connect("reversed", flow_in(lone), flow_out(lone));
  op_connect("duplicate", flow_out(entry), flow_in(p1));
  op_connect("string pin", flow_out(lone), gc->nodes[p2].inputs[1].id);
  op_connect("pin 0", 0, 0);

  op_execute("execute entry", entry, false);
  /* The capture itself works: the C trace is what visual_scripting.c prints. */
  CHECK(strcmp(cap_out[SIDE_C], "VS: Start execution at node 0 (Event: Start)\n"
                                "VS: Execution finished\n") == 0,
        "captured C stdout \"%s\"", cap_out[SIDE_C]);
  op_execute("execute p2", p2, false);
  op_execute("execute pinless", xf, false);
  op_execute("execute add_float", addf, false);
  op_execute("execute lone (link to string pin)", lone, false);
  op_execute("execute invalid", 500, false);
  CHECK(strcmp(cap_err[SIDE_C], "VS: Invalid entry node 500\n") == 0 &&
            cap_out_n[SIDE_C] == 0,
        "captured C stderr \"%s\"", cap_err[SIDE_C]);
  op_execute("execute at node_count", gc->node_count, false);
  op_execute("execute null graph", 7, true);

  while (gc->node_count < gc->node_capacity)
    op_add("fill nodes", "filler", gc->node_count % 3);
  op_add("add past capacity", "overflow", VS_NODE_PRINT);
  op_add("add past capacity 2", "overflow", VS_NODE_ENTRY);
  while (gc->link_count < gc->link_capacity)
    op_connect("fill links", 0x40000 + gc->link_count, 7);
  op_connect("connect past capacity", flow_out(p2), flow_in(lone));
  op_execute("execute after fill", entry, false);
  op_destroy("destroy");

  op_name = "destroy null";
  begin_side(SIDE_C);
  c_ref_vs_graph_destroy(NULL);
  end_side(SIDE_C);
  begin_side(SIDE_RS);
  vs_graph_destroy(NULL);
  end_side(SIDE_RS);
  compare_effects();

  /* A failed node array: C keeps going with nodes == NULL. */
  fail_size = 64 * sizeof(VSNode);
  op_create("create, node array fails");
  fail_size = (size_t)-1;
  op_connect("connect without nodes", 1, 2);
  op_execute("execute without nodes", 0, false);
  op_destroy("destroy without nodes");

  /* A failed link array: add_node still works (connect would crash in C). */
  fail_size = 128 * sizeof(VSLink);
  op_create("create, link array fails");
  fail_size = (size_t)-1;
  op_add("add without links", "Event: Start", VS_NODE_ENTRY);
  op_execute("execute without links", 0, false);
  op_destroy("destroy without links");

  unsigned long scripted = checks;
  for (int round = 0; round < 12; round++)
    random_round(250);

  fflush(stdout);
  fflush(stderr);
  freopen(PARITY_NULL_DEVICE, "wb", stdout);
  freopen(PARITY_NULL_DEVICE, "wb", stderr);
  remove(OUT_PATH);
  remove(ERR_PATH);

  fprintf(rep,
          "visual_scripting parity: %lu checks (%lu scripted, %lu random), "
          "%lu mismatches, %lu looping walks skipped; compared %llu stdout "
          "bytes, %llu stderr bytes, %llu allocator calls per side\n",
          checks, scripted, checks - scripted, mismatches, skipped_loops,
          traced_out, traced_err, alloc_calls);
  fflush(rep);
  if (mismatches && !PARITY_REPORT_ONLY)
    return 1;
  return 0;
}
