/*
 * Golden transcript generator for engine_gameplay_spell.
 *
 * Includes the C reference (src/engine/gameplay/magic/spell_system.c) and runs a
 * fixed scenario: init and shutdown, spell registration and its refusals,
 * element combinations (including order-insensitive matching and refusals),
 * spell lookups and element names. Floats are printed as raw IEEE-754 bit
 * patterns. rust/engine_gameplay_spell/src/golden_tests.rs replays the same calls
 * and must match tests/golden/spell.golden byte for byte.
 *
 * Build (MinGW, from the repository root):
 *   gcc -std=c11 -O0 -Isrc/engine/include -Isrc/engine -Isrc \
 *       tests/golden/spell_golden.c -o spell_golden.exe -lm
 */
#include "../../src/engine/gameplay/magic/spell_system.c"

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
static void ps(const char *k, const char *v) { printf("%s %s\n", k, v ? v : "(null)"); }

static void dump_spell(const char *k, const SpellDefinition *s) {
  printf("%s\n", k);
  if (!s) { printf("  null\n"); return; }
  pu("  id", s->id);
  ps("  name", s->name);
  ps("  description", s->description);
  pu("  type", (unsigned)s->type);
  pu("  primary_element", (unsigned)s->primary_element);
  pf("  mana_cost", s->mana_cost);
  pf("  cooldown", s->cooldown);
  pf("  cast_time", s->cast_time);
  pf("  base_damage", s->base_damage);
  pf("  range", s->range);
  pf("  radius", s->radius);
  pf("  duration", s->duration);
  ps("  ability_name", s->ability_name);
}

static SpellDefinition make_spell(u32 id, const char *name, const char *desc,
                                  SpellType type, MagicElement el, f32 mana,
                                  f32 cooldown, f32 cast, f32 dmg, f32 range,
                                  f32 radius, f32 duration, const char *ability) {
  SpellDefinition s;
  memset(&s, 0, sizeof s);
  s.id = id;
  snprintf(s.name, sizeof s.name, "%s", name);
  snprintf(s.description, sizeof s.description, "%s", desc);
  s.type = type;
  s.primary_element = el;
  s.mana_cost = mana; s.cooldown = cooldown; s.cast_time = cast;
  s.base_damage = dmg; s.range = range; s.radius = radius; s.duration = duration;
  snprintf(s.ability_name, sizeof s.ability_name, "%s", ability);
  return s;
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
#ifdef _WIN32
  _setmode(_fileno(stdout), _O_BINARY); /* LF only, as the Rust side prints */
#endif
  MagicElement fire_ice[2] = {ELEMENT_ICE, ELEMENT_FIRE};
  MagicElement fire[1] = {ELEMENT_FIRE};
  MagicElement air_earth_life[3] = {ELEMENT_AIR, ELEMENT_EARTH, ELEMENT_LIFE};
  MagicElement six[6] = {ELEMENT_FIRE, ELEMENT_FIRE, ELEMENT_FIRE, ELEMENT_FIRE, ELEMENT_FIRE, ELEMENT_FIRE};
  MagicElement fire_fire[2] = {ELEMENT_FIRE, ELEMENT_FIRE};

  pu("combine_before_init", spell_system_combine(fire, 1));
  pb("register_before_init", spell_system_register_spell(make_spell(1, "x", "x", SPELL_TYPE_BEAM, ELEMENT_FIRE, 0, 0, 0, 0, 0, 0, 0, "x")));

  pb("init", spell_system_init());
  pb("init_again", spell_system_init());

  SpellDefinition s1 = make_spell(1, "Fireball", "Hurls a ball of fire", SPELL_TYPE_PROJECTILE, ELEMENT_FIRE, 10.0f, 1.5f, 0.5f, 30.0f, 25.0f, 0.0f, 0.0f, "ability.fireball");
  SpellDefinition s2 = make_spell(2, "Frost Nova", "Chills nearby foes", SPELL_TYPE_AREA_OF_EFFECT, ELEMENT_ICE, 25.0f, 8.0f, 1.0f, 12.0f, 0.0f, 6.0f, 2.5f, "ability.frost_nova");
  SpellDefinition s3 = make_spell(3, "Mend", "Restores life", SPELL_TYPE_SELF_BUFF, ELEMENT_LIFE, 15.0f, 4.0f, 0.0f, 0.0f, 0.0f, 0.0f, 10.0f, "ability.mend");
  SpellDefinition dup = make_spell(1, "Dup", "Duplicate id", SPELL_TYPE_BEAM, ELEMENT_DEATH, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f, "ability.dup");

  pb("register_fireball", spell_system_register_spell(s1));
  pb("register_frost_nova", spell_system_register_spell(s2));
  pb("register_mend", spell_system_register_spell(s3));
  pb("register_duplicate_id", spell_system_register_spell(dup));

  pb("combo_ice_fire_to_2", spell_system_register_combination(fire_ice, 2, 2));
  pb("combo_fire_to_1", spell_system_register_combination(fire, 1, 1));
  pb("combo_air_earth_life_to_3", spell_system_register_combination(air_earth_life, 3, 3));
  pb("combo_zero_elements", spell_system_register_combination(fire, 0, 1));
  pb("combo_six_elements", spell_system_register_combination(six, 6, 1));
  pb("combo_unknown_spell", spell_system_register_combination(fire, 1, 9));

  pu("combine_fire", spell_system_combine(fire, 1));
  pu("combine_fire_ice", spell_system_combine(fire_ice, 2));
  MagicElement ice_fire_again[2] = {ELEMENT_FIRE, ELEMENT_ICE};
  pu("combine_fire_ice_reordered", spell_system_combine(ice_fire_again, 2));
  MagicElement mixed3[3] = {ELEMENT_LIFE, ELEMENT_AIR, ELEMENT_EARTH};
  pu("combine_air_earth_life_shuffled", spell_system_combine(mixed3, 3));
  pu("combine_fire_fire_no_match", spell_system_combine(fire_fire, 2));
  pu("combine_zero_count", spell_system_combine(fire, 0));
  pu("combine_six_count", spell_system_combine(six, 6));
  pu("combine_unregistered", spell_system_combine(air_earth_life + 0, 2));

  dump_spell("get_1", spell_system_get_spell(1));
  dump_spell("get_2", spell_system_get_spell(2));
  dump_spell("get_missing", spell_system_get_spell(99));

  for (unsigned e = 0; e <= ELEMENT_COUNT; e++) {
    printf("element_name %u %s\n", e, spell_system_get_element_name((MagicElement)e));
  }

  spell_system_shutdown();
  pu("combine_after_shutdown", spell_system_combine(fire, 1));
  dump_spell("get_after_shutdown", spell_system_get_spell(1));
  pb("register_after_shutdown", spell_system_register_spell(s1));
  pb("init_after_shutdown", spell_system_init());
  dump_spell("get_1_after_reinit", spell_system_get_spell(1));
  pb("register_after_reinit", spell_system_register_spell(s1));
  pu("combine_after_reinit", spell_system_combine(fire, 1));
  spell_system_shutdown();
  pu("end", 0);
  return 0;
}
