/* C golden driver for engine_gameplay_dialogue.
 *
 * Includes the C source directly, stubs the logger, replays one scenario and
 * prints every observation. The Rust golden test replays the same calls and
 * must print the same bytes. dialogue_export_tree writes a file, so the
 * scenario leaves it out.
 *
 * Output format: one `key value` line per observation; `end 0` last.
 */
#include <stdio.h>
#include <string.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>

#include "../../src/engine/gameplay/dialogue_system.c"

#if defined(_WIN32)
#include <fcntl.h>
#include <io.h>
#endif

/* Logger stub. */
void unified_logger_log(LogLevel level, LogCategory category, const char* file,
                        int line, const char* function, const char* format, ...) {
    (void)level; (void)category; (void)file; (void)line; (void)function; (void)format;
}

static void kv_u(const char* key, unsigned long long v) { printf("%s %llu\n", key, v); }
static void kv_b(const char* key, int v) { printf("%s %d\n", key, v ? 1 : 0); }
static void kv_s(const char* key, const char* s) {
    printf("%s %s\n", key, s ? s : "(null)");
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
#if defined(_WIN32)
    _setmode(_fileno(stdout), _O_BINARY);
#endif

    kv_b("init", dialogue_init());

    uint32_t d = dialogue_create_tree("elder", 3);
    kv_u("tree_id", d);
    kv_b("node_welcome", dialogue_add_node(d, "Welcome, traveller.", "Elder"));
    kv_b("node_pick", dialogue_add_node(d, "Pick one.", "Elder"));
    kv_b("node_bye", dialogue_add_node(d, "Bye.", "Elder"));
    kv_b("choice_pick", dialogue_add_choice(d, 0, 1));
    kv_b("choice_bye", dialogue_add_choice(d, 0, 2));
    kv_b("condition_add", dialogue_add_condition(d, 0, DIALOGUE_CONDITION_QUEST_ACTIVE, 5, 1));
    kv_b("start_node", dialogue_set_start_node(d, 0));
    kv_b("end_node", dialogue_set_end_node(d, 2));
    kv_u("find_npc", dialogue_find_by_npc(3));
    kv_u("find_missing_npc", dialogue_find_by_npc(99));
    kv_u("find_id", dialogue_find_by_id("elder"));

    kv_b("start", dialogue_start_conversation(d, 42));
    kv_b("active_after_start", dialogue_is_active());
    kv_s("text", dialogue_get_current_text());
    kv_s("speaker", dialogue_get_current_speaker());
    kv_u("choice_count", dialogue_get_choice_count());

    char buf[128];
    memset(buf, 0, sizeof buf);
    kv_b("choice_text_ok", dialogue_get_choice_text(0, buf, sizeof buf));
    kv_s("choice_text", buf);

    kv_b("select", dialogue_select_choice(0));
    kv_s("text_after_select", dialogue_get_current_text());
    kv_b("advance", dialogue_advance_to_next());
    kv_s("text_after_advance", dialogue_get_current_text());

    memset(buf, 0, sizeof buf);
    dialogue_get_session_info(buf, sizeof buf);
    kv_s("session_info", buf);

    dialogue_end_conversation();
    kv_b("active_after_end", dialogue_is_active());
    memset(buf, 0, sizeof buf);
    dialogue_get_session_info(buf, sizeof buf);
    kv_s("session_info_idle", buf);

    dialogue_shutdown();
    printf("end 0\n");
    return 0;
}
