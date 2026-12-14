/*
 * cocsim C ABI: scoring Clash of Clans attack plans with the cocsim battle simulator.
 * Library: libcocsim.so (Linux), libcocsim.dylib (macOS). Source: src/abi.rs.
 *
 * Contract version COCSIM_ABI_VERSION (cocsim_version() reports it as "abi").
 *
 * Arguments
 *   data_path    NUL-terminated UTF-8 path of the game2sim table export (coc-18.600.7-th18.json). It is parsed on the
 *                first call that names it and kept for the life of the process, shared by all threads; it is parsed
 *                again when the file's size or modification time changes. Only the first call pays for the parse.
 *   layout_json  NUL-terminated UTF-8 JSON of one base in the cocsim layout format:
 *                  {"name": "...", "buildings": [{"defId": "town-hall", "x": 20, "y": 20,
 *                                                 "mode": "...", "facing": 90, "troops": "2x84-2x58"}, ...]}
 *                (name, mode, facing and troops optional; keys cocsim does not read, such as "slug", are ignored).
 *                Optional too: a placement's "level" (1-based), a "levels" map {"defId@x,y": level}, and who defends:
 *                on a hero banner "equipment": [{"name", "level"}] and "pet": {"name", "level"}, on the Clan Castle
 *                "castle": [{"name", "count", "level", "kind": "troop" | "spell"}], or, as the real-game runner
 *                writes them, "defender": {"heroes": [{"name", "level", "equipment", "pet"}], "clan_castle": [...]}
 *                and a banner's "game": {"hero_level", "equipment"}; a Clan Castle whose "game": {"mode"} is not 0
 *                is asleep and releases nothing (rules notes DEFENDING_HERO_LOADOUT and DEFENDING_CASTLE_CONTENTS).
 *   plan_json    NUL-terminated UTF-8 JSON of one battle Plan: {"army": {...}, "actions": [...], "deploys": [...],
 *                "seed": N}, all optional. Positions are map tiles (x right, y down), times are ticks of 16 ms
 *                (62.5 a second, the battle 11250 of them) from the battle's start, as in the cocsim command.
 *   out, out_len The caller's reply buffer.
 *
 * Every call is thread-safe and may run concurrently with any other.
 *
 * Replies (every function returning int64_t)
 *   n >= 0  Success. out[0..n) holds the reply: one UTF-8 JSON object (no NUL inside). out[n] is set to NUL when
 *           n < out_len.
 *   n < -1  Failure. out[0..-n) holds {"error": "<message>"} (NUL-terminated when it fits). When the reply did not
 *           fit, the object also has "needed": <bytes>; call again with a buffer of at least that many bytes. An error
 *           message too long for the buffer is cut short and ends in "...". A panic inside cocsim is caught and
 *           comes back this way ("cocsim panicked: ..."); it never unwinds into the caller.
 *   n == -1 (COCSIM_NO_BUFFER) out is NULL or out_len < COCSIM_MIN_BUFFER: nothing was written.
 *   A reply never exceeds out_len bytes. 1 MiB is ample for every reply here (no reply carries the event timeline).
 */
#ifndef COCSIM_H
#define COCSIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define COCSIM_ABI_VERSION 1
#define COCSIM_MIN_BUFFER 256
#define COCSIM_NO_BUFFER (-1)

/*
 * Static NUL-terminated JSON, valid for the life of the process:
 *   {"abi": 1, "version": "<crate version>", "commit": "<git commit the library was built from, or \"unknown\">"}
 */
const char *cocsim_version(void);

/*
 * Plays plan_json on the full base layout_json under battle seed `seed` and replies
 *   {"stars": 0..3, "percent": 0..100, "ticks": <battle length in ticks>, "town_hall_destroyed": bool,
 *    "warnings": ["...", ...]}
 * exactly as `cocsim --data DATA --layout BASE --plan PLAN --seed SEED` reports outcome.stars, outcome.percent,
 * outcome.ticks, outcome.town_hall_destroyed and warnings (both run battle::play_plan). `seed` takes the place of a
 * "seed" the plan carries. The seed only picks random choices of the game (a Super Wizard Tower's RandomizeTarget).
 *
 * Like the command, this plays any plan the battle can schedule: what the army cannot pay for, positions off the
 * ground, ticks past the time limit are skipped with a warning. Use cocsim_check for the eval's stricter verdict.
 * Errors: an unreadable export, layout_json or plan_json that is not JSON of the right shape, a base the battle cannot
 * read, a plan naming a troop the export lacks (the command fails on the same inputs, with the same message after its
 * "cocsim: " prefix, except that it names the files where this names "layout" and "plan").
 */
int64_t cocsim_play(const char *data_path, const char *layout_json, const char *plan_json, uint64_t seed, char *out,
                    size_t out_len);

/*
 * The base as the eval shows it to a policy (eval::observe then eval::layout_json; coceval's case "layout"):
 *   {"name": <layout_json's name>, "buildings": [{"defId", "x", "y", "mode"?, "facing"?}, ...]}
 * Buildings the export marks Hidden, traps, ids the export lacks and Clan Castle troops are removed; defending heroes
 * on their banners ("hero-banner", the hero in "mode") stay. Layout order is kept. Applying it to its own reply gives
 * the same reply.
 */
int64_t cocsim_scout(const char *data_path, const char *layout_json, char *out, size_t out_len);

/*
 * The eval's verdict on plan_json for base layout_json (the full base or its scouted view; the deploy zone comes from
 * the scouted view either way):
 *   {"valid": bool, "problems": ["...", ...], "warnings": ["...", ...]}
 * valid is true exactly when problems is empty, which is when `coceval run` would play the plan rather than score it
 * 0 as invalid, with the plan bringing its own army (no --army):
 *   - plan_json parses as a Plan with no field the battle does not read (eval::parse_plan: "cnt" for "count" is a
 *     problem, not a silently ignored key; empty values pass; {"plan": {...}} wrappers are read);
 *   - every rule of eval::plan_problems: the army is legal under the export's caps (army::Loadout::check: names, hero
 *     slots, equipment, pets, spell, troop and Clan Castle housing, super troop licences); deploys stay within the
 *     army's troops; deploy_hero names an army hero once; an ability names an army hero and has a tick or a "when";
 *     each cast spends one spell held in its source; deploy_siege needs the army's siege machine (once), deploy_cc
 *     its Clan Castle troops (once); every tick lies in 0..11250; troop, hero, siege, Clan Castle and recalled-troop
 *     drops are on legal deploy cells of the scouted base (half-tile cells within 3 tiles of the map, outside one
 *     tile around every visible building); spells land within the export's SPELL_CAST_MAX_TILES_OUTSIDE_MAP (8)
 *     tiles of the map, red zone included;
 *   - Battle::schedule accepts the plan on this base (it fails on a troop or level the export lacks).
 * problems lists every broken rule, in plan order, each naming the deploy or action ("action 3 (cast): ...").
 * warnings are what the battle reports while reading the base and scheduling the plan (cocsim_play's warnings before
 * the battle starts, such as "not simulated: ..."); they do not make a plan invalid.
 * Errors: an unreadable export, layout_json that is not a layout, a base the battle cannot read. A plan_json that is
 * not a plan is a problem, not an error.
 */
int64_t cocsim_check(const char *data_path, const char *layout_json, const char *plan_json, char *out, size_t out_len);

/*
 * layout_json under symmetry `sym` of the 44x44 grid (Layout::transformed, eval::Sym), every field kept (levels and
 * the defender's heroes and castle on their placements, in the cocsim layout format):
 *   0 identity, 1 quarter turn clockwise on screen, 2 half turn, 3 quarter turn anticlockwise, 4 mirror left-right,
 *   5 mirror top-bottom, 6 mirror on the main diagonal (x and y swap), 7 mirror on the other diagonal.
 * Each footprint (the export's Width; 2 for hero banners, 1 for ids the export lacks) lands where its moved square
 * does; facings turn with the grid. sym >= 8 is an error.
 */
int64_t cocsim_transform(const char *data_path, const char *layout_json, uint32_t sym, char *out, size_t out_len);

/*
 * plan_json under symmetry `sym` (eval::Sym::plan): every drop and spell target moved as a point of the grid;
 * abilities, siege openings, ticks, the army and the seed unchanged. The reply is the plan as the battle reads it
 * (defaults filled in, such as "count": 1 and "source": "camp"). Playing the reply on the base moved by the same
 * symmetry plays the same battle up to tie-breaking. sym >= 8 is an error.
 */
int64_t cocsim_transform_plan(const char *plan_json, uint32_t sym, char *out, size_t out_len);

/*
 * plan_json refined by local search on the full base layout_json (plan::refine; `cocplan refine` runs the same):
 * the army is kept; drops move between the base's 64 numbered deploy spots (DeployZone::point on the scouted base's
 * centred zone at s = (k + 0.5) / 16, the spots an Inkling answer names), ticks, ability ticks and conditions, spell
 * targets and the split of a troop between its drops move, and a change is kept when it raises the mean of
 * 100 x stars + percent over the battle seeds. plan_json needs "army" and a non-empty "actions" (no "deploys"); its
 * drops name either a "spot" (0..63, an answer) or a point ("x", "y"), and the refined plan comes back in the same
 * shape with every field the search does not move kept. options_json (NULL or "" for the defaults) is an object:
 *   {"budget": 200, "seeds": [0, 1, 2], "batch": 8, "seed": 1, "threads": 1, "sym": 0}
 * budget counts plans scored (the given one included; each plays one battle per seed), batch the neighbours tried
 * per round, seed the search's own random choices, sym turns the base first (as cocsim_transform). The reply:
 *   {"plan": {...}, "before": r, "after": r, "before_seeds": [r, ...], "after_seeds": [r, ...], "evaluations": n,
 *    "battles": n, "history": [[evaluations, r], ...], "kept": [["move", ...], ...],
 *    "changes": [{"action": i, "type": "...", "field": "...", "from": v, "to": v}, ...], "spot_form": bool,
 *    "spots": [[x, y], ...]}
 * The same inputs give the same reply whatever the threads. Errors: those of cocsim_play, options that are not such
 * an object, a plan without actions or with "deploys", a drop without a spot (or point), a plan the battle refuses.
 */
int64_t cocsim_refine(const char *data_path, const char *layout_json, const char *plan_json, const char *options_json,
                      char *out, size_t out_len);

/*
 * The same library also exports cocsim_vec_new, cocsim_vec_free, cocsim_vec_spec, cocsim_vec_reset and
 * cocsim_vec_step, the vectorised PPO environment (src/ffi.rs, python/cocsim_env.py); they follow their own
 * conventions and are not part of this contract.
 */

#ifdef __cplusplus
}
#endif

#endif /* COCSIM_H */
