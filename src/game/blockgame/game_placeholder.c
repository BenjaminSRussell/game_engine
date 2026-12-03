/* Keeps the Game library non-empty on platforms where the player sources are
 * excluded (they include headers that do not exist yet). */
int blockgame_placeholder_symbol(void) { return 0; }
