# cocsim

cocsim plays Town Hall 18 Clash of Clans raids from the client's data tables. This folder holds the Rust simulator
(`sim/`), its Linux build (`lib/`, see [lib/README.md](lib/README.md)), the base layouts (`layouts/`), and the Python
harness that trains and scores Inkling-2-Mini on cocsim with Halo.

The client's data tables are not redistributed, so this repository does not hold their export. The simulator, the
prompts and the eval read it from `data/coc-18.600.7-th18.json` in this folder (`tables.EXPORT`), and refuse an export
whose sha256 is not the one the suite and the menu were built on.

## The task

An episode is one scouted training base under one of the suite's symmetries. The prompt lists the loadouts of a menu
file by id and contents (`menu.py`) and shows one example answer. The model answers one JSON object,
`{"loadout": ID, "actions": [...]}`, whose drops name the base's 64 deploy spots (`spots.py`), within 8,192 tokens,
reasoning included. The answer plays the way the game takes taps (`plan.Rules.read`):

- a deploy past the troops left is cut to them, and a recall past a camp's housing to it;
- a cast of a spell none of which is left is dropped, and so is an action at no deploy spot, with a unit the loadout
  lacks, past the battle's last tick, off the map, or out of turn (a hero deployed twice, an ability before its hero, a
  siege machine opened before it is out);
- actions play in time order, an ability with no tick right after its hero's first deploy, and a key the format
  lacks, such as a hero's mode on an action, is ignored.

Each repair is counted by kind (`plan.VIOLATIONS`), and an answer is legal only with none at all, an unknown key or an
action written out of the order it plays in included. An answer that is not one JSON object, names no loadout of the
menu or keeps no action scores 0. The eval takes nothing off for a violation. Beside the scores it reports `strict`, the
score with every answer holding a violation scored 0; `played`, 1 for an answer cocsim played; the share of answers the
rules never read (`unread`: cut at the token cap, or empty), which hold no violation; the share of answers with any
violation (`violation_rate`), the share holding each kind and each kind's count; and, by the loadout picked, the
answers, their share and mean reward. It also reports how many bases each loadout was picked most on
(`bases_by_top_pick`). A training run may take `violation_penalty` reward points (of 400) off the grade per violation,
down to 0: the environment's `violation_penalty`, or `--violation_penalty` on `grpo groups` and `--violation-penalty` on
the Modal `rounds`. It is off by default. Expert iteration (`grpo best`) keeps only legal answers as SFT rows, since a
repaired answer in the model's own words would teach the violation it holds.

A menu file is JSON: `format` (1), `name`, `placeholder`, `export_sha256` (the table export it was built on), an
optional `cocsim_sha256`, `searched_on` (the training bases its search played), `loadouts` (at most 16, each
`{id, army, stats}`, the army in cocsim's `Loadout` form, the id `none` kept for answers that name no loadout) and
`example` (`{base, sym, answer, source}`). `read_menu` refuses a menu built on another export, one whose search played
a base of any of the suite's sets or off its training list, and one whose example sits on an eval base or does not play
as written on its training base. A menu's digest (`menu.menu_digest`) is the sha256 of its JSON without `example`, keys
sorted, separators `,` and `:`, non-ASCII kept, in UTF-8, so attaching the example leaves it unchanged. Every command
that prompts the model takes `--menu`. From a folder holding `competition/` (see Tests), with outputs outside the
repository:

- `python -m competition.cocsim.sft example MENU TEACHER --out MENU2` attaches the example: of the teacher answers on a
  loadout of the menu that play as written on their training base, the one with the most kinds of action, spots,
  heroes and casts.
- `python -m competition.cocsim.sft rows TEACHER --menu MENU --out ROWS --symmetries 0 1 2 3 4 5 6 7` writes the SFT
  rows, each answer turned by every symmetry and labelled with its loadout's id, and beside them their report
  (`ROWS` with the suffix `.report.json`: counts, skips, the menu's pin, the export's and the rows' sha256 and, with
  `--tokenizer`, the shortest and longest row in tokens). The Modal `sft` step refuses rows that are not the ones
  their report describes, rows built on another menu file (by sha256: the prompt shows the example too), and rows
  holding a row past the recipe's `max_length`, which Halo would drop. A menu teacher's record,
  `{base, sym, loadout, actions, menu, menu_sha256}`, is kept when its `menu_sha256` is the menu's digest and its
  loadout is on the menu; an earlier search's record, `{base, sym, plan, army}`, when its army is a loadout of the menu.
  Records on an eval base, off the training list or on the example's base, and answers that do not play as written,
  are skipped and counted by reason ("searched on another menu" for a record of another menu).
- `python -m competition.cocsim.sft placeholder TEACHER --out MENU` builds `PLACEHOLDER-teacher5-not-for-scoring`, one
  loadout per troop list of the teacher file, the army most of its records carry, to test the plumbing until the
  search's menu exists. Every scoring command refuses it (`menu.reject_placeholder`), apart from a dry run of the eval
  below and `floor`, which scores loadouts, not a model. On `teacher/teacher-spots.jsonl` its five loadouts match 9 of
  the 347 records exactly: the teacher's spells, heroes, pets and Clan Castle vary by base.
- `python -m competition.cocsim.evaluate --menu MENU --set heldout --seed 0 1 2 --output OUT` is the judged eval of
  one model: Inkling-2-Mini at its pinned commit, or the model `--adapter` or `--model` names. Several sets in one
  `--set` share one model load and one sequence of batches, and the result summarizes each in `by_set`.
- `python -m competition.cocsim.compare run --adapter REPO --menu MENU --output FOLDER` runs that eval on Inkling-2-Mini
  and on the trained model (`--adapter`, `--model` or both) under the same flags, by default on heldout, real and shift
  with seeds 0, 1 and 2, the two at once when the node has two GPUs. It prints them side by side, set by set: each
  model's clamped, strict and protocol score, legal share, stars, destruction and three-star share with 95% intervals,
  its violation rate, its share cut or empty and the shares that play nothing as not JSON, with no loadout named or with
  no action left, its three most picked loadouts and its clamped score by seed, and trained minus base on all three
  scores, paired by row and bootstrapped over bases. The protocol score zeroes only the answers holding a violation the
  suite's protocol calls invalid: every kind but an action written out of time order or past the first 48, a sequence
  violation included, since a hero, siege machine or Clan Castle dropped twice brings units beyond the loadout. It lies
  between the strict and clamped scores. The table lands in `FOLDER` as `comparison.txt` and `comparison.json` beside
  both results; `compare report FOLDER` prints it again. heldout_sym, the heldout bases under all 8 symmetries, is 112
  rows: `--set heldout heldout_sym real shift` adds it. `--dry_run`, on `evaluate` and on `compare run`, takes a
  placeholder menu and marks the result no score; without it both refuse a placeholder. `compare base --menu MENU --set
  heldout --seed 0 --output BASE.json` saves the base's eval alone, and `compare run --base BASE.json` under the same
  flags reuses it, refused unless it scored Inkling-2-Mini at its pinned commit, or scores the base into it when it is
  missing. `compare pair --trained T.json --base BASE.json --output FOLDER` tables two saved evals that differ only in
  temperature and top_p, each model sampled at its own, and its header names both; any other difference, or an
  `--output` folder holding other evals, is refused, and so is `compare report` on the folder it writes when the
  samplings differ. An eval resumes from its sidecar (`OUT.rows.jsonl`) by seed and row, and the sidecar's header names
  every flag but the seeds, so an eval at seeds 0 1 2 whose sidecar starts as a copy of a seed-0 eval's samples only
  seeds 1 and 2: before such a compare, copy the seed-0 run's `BASE.json.rows.jsonl` and
  `FOLDER/trained.json.rows.jsonl` to the new outputs' sidecars. Any other flag that differs, the adapter's path
  included, makes the eval refuse the copy.
- `python -m competition.cocsim.floor --menu MENU --out OUT.json --workers 8` checks each loadout for what it leaves out
  of a full army (`Roster.gaps`: hero slots, a hero's equipment or pet, the siege machine, housing in the camps, the
  spell factories and the Clan Castle) and scores it on the 15 dev bases with plans no model wrote, graded as the eval
  grades: everything dropped at one random spot, spells on the air defenses, or each unit at a random spot and tick in
  the first 30 seconds. It prints each loadout's mean reward of 400 by plan with a 95% interval over bases, `--draws`
  plans of each kind a base (4 by default), then each loadout and kind of plan with an illegal or unplayed plan (an
  unplayed plan scores 0, as in the eval), and takes a placeholder menu. Most teacher armies (301 of 347 rows) leave 2
  of the camps' 352 housing unused; the Rocket Balloon and Super Dragon armies fill it.

## Migrating from the old answer format

Before commit f3932e97 the model chose its own army: it answered `{"army": {...}, "actions": [...]}`, the army keyed
by `troops`, `spells`, `heroes`, `siege`, `cc_troops` and `cc_spells`, and a plan that broke any rule scored 0. Code
written against that format, such as a dev script that builds prompts and grades answers, changes in four places:

- The answer is `{"loadout": ID, "actions": [...]}`. The army is the loadout's, and the actions keep their shape. An
  answer that still writes `army` names no loadout and scores 0.
- The loadout ids are the `id` of each entry of the menu file's `loadouts`, which the system turn lists with the
  loadout's contents. Run the plumbing on the placeholder (`sft placeholder`, above) with `evaluate --dry_run` or
  `compare run --dry_run`; without it, they and every other step that scores a model refuse it.
- Whatever prompts or grades takes the menu: `CocsimEnvironment(cocsim, menu, ...)` takes the file's path, and
  `prompt.system_text(tables, menu)` and `prompt.messages(tables, menu, scouted)` take `menu.read_menu`'s result.
  `evaluate` and the `grpo` commands take `--menu`. `environment.episode_context` is gone: a context is
  `{"base": ..., "sym": ...}`.
- `evaluate.score_answer` keeps its arguments. Its verdict adds `strict`, `played`, `loadout`, `violations`,
  `dropped` and `unread`. `legal` now means an answer with no violation, since the rules repair a broken one and
  count each repair instead of refusing the plan.

## Halo version

cocsim is written against Halo 1.3.1. `modal_runs.py` runs everything in Halo's `hopper-1.3.1` image and its 1.3.1 vLLM
image, which bring their own Halo at `/workspace`; the Hopper image gets this folder added under it, the vLLM image only
`sample.py`. Python started from the repository root imports the repository's own `halo/`, which must be 1.3.1 as well:
Halo's competition branch at b9da225f holds the same files as the image's `/workspace/halo`. With Halo 1.3.1's
dependencies installed (transformers 5.26.0), Halo 1.3.0 fails at import, in `halo/kernels/hub_kernel_dispatch.py`.
cocsim has not been tested on Halo 1.3.0.

## Tests

The Python tests need Python 3.12, a checkout of Halo's `v1.3.1` tag (it is on the `halo` remote) and that version's
dependencies. Run them from a folder outside the repository that holds an empty `competition/__init__.py` and a link to
this folder, so that this repository's `halo/` stays off the import path. From the repository root:

```sh
run=$(mktemp -d) && mkdir "$run/competition" && touch "$run/competition/__init__.py"
ln -s "$PWD/competition/cocsim" "$run/competition/cocsim"
cd "$run" && PYTHONPATH=/path/to/halo-v1.3.1 python -m pytest -q -p no:cacheprovider competition/cocsim
```

`test_generation.py` loads Inkling-2-Mini's tokenizer and generation config at `BASE_REVISION` (in `generation.py`) from
the Hugging Face Hub, or from the local cache with `HF_HUB_OFFLINE=1`. On December 12, in the `hopper-1.3.1` image with
Halo at b9da225f first on the import path, the suite gave 208 passed, 1 skipped (`test_tables.py`'s letter-case check,
which only runs on a case-insensitive disk) and 19 subtests passed, with the table export in place; the tests that read
it need the copy described at the top of this file. Halo imports triton, which has no macOS build, so a
run on a Mac needs a stand-in triton module loaded first; the stand-in is not in this repository.

The simulator's tests run from `sim/`, where git ignores cargo's `target/`. They passed (369 tests) with Rust 1.88.0:

```sh
cargo test --release --locked
```

## Runs on Modal

The docstring of `modal_runs.py` gives example commands for its entry points: `rows`, `sft`, `score`, `compare`,
`floor`, `vllm_score`, `rescore`, `pool`, `rounds`, `expert`, `conduct`, `merge`, and `setup`, `export` and
`import_adapter` (next section). `conduct` runs a teacher pass on Modal alone: it waits until the files `--wait` names
are on the Volume (with `--settle`, unchanged for that many seconds), then builds the rows, fine-tunes and merges, and
at once compares the adapter at seed 0 in each answer mode against the base's eval in that mode, which it saves once in
the pass folder while the fine-tune trains, scores the merged model on dev and runs expert rounds from it once the think
compare ends, unless more than `--cut-limit` (10%) of the adapter's answers there ran past the answer budget; a rerun
picks up from the Volume, and a run from a merged model (`--start`) names its own `--work`. `sft` leaves `train.done`
and `merge.done` in its folder, and a rerun skips a step that left its marker, refusing other epochs. Its merge takes
only the run's last checkpoint; `merge --adapter CHECKPOINT --partial` merges a checkpoint of a run that stopped short
into `merged-step<N>` beside its `train` folder. It merges a copy of the checkpoint's adapter kept as `adapter-step<N>`,
which a resumed run's checkpoint rotation leaves alone, and its `partial.json` names that copy, the checkpoint, its step
and the run's max_steps. An export of that model carries the record on its link, sets `partial` in its manifest and
leaves out the run's dev scores. Each that prompts the model takes `--menu`, a menu file on the Volume, and `sft` takes
`--rows`, which `rows` builds on that menu. A run that scores a model on a placeholder menu is refused before it starts;
`floor` takes one. Each folder a step writes records the menu file it ran on by sha256 in `menu-pin.json`, and an `sft`
run's folder its rows file in `rows-pin.json`. A step refuses another file, and a folder that holds steps but no such
record, so a rerun never reuses steps run on another menu or rows file. Offline GRPO rounds also record their violation
penalty in `penalty-pin.json`. The rounds and the vLLM scores pin nothing else: such a folder reused with another model
or seed keeps the answers it already drew. `rounds` and `expert` start only from a model Halo's merge wrote, such as the
merged warm start, unless `--from-release` asks for another, such as the release. The judged eval (`score`) resumes only
an eval whose whole header matches its own: model, menu, cocsim build, seeds and sampling. Offline GRPO refuses a round
whose prompts pass the recipe's `max_prompt_length`, and expert iteration one whose kept rows pass
`rounds.PROMPT_TOKENS` plus `--cap`. Only a launch under a Modal profile of `modal_runs.EXPORT_PROFILES` (`workbench`,
the main one, and `rltesting`) ships the table export, the layouts, the suite, `lib/`, `teacher/` and `fixtures/` in its
image, and only it runs the steps that build prompts or play battles. They run in the Modal workspace of whoever
launches them and read and write one Volume there, which holds the Hub cache, the cocsim builds and each run's output:
`raidbench-inkling-cache`, or the name in `COCSIM_VOLUME`, set on every command and created when missing. `--cocsim`
defaults to the build the image ships, `lib/libcocsim.so`. A folder begun under another path, such as `--cocsim
/vol/cocsim-8f5277f/libcocsim.so`, resumes only under that path again: the eval refuses to resume under another.
`plan.py`'s clock is the shipped build's, so a build with another clock, such as 8f5277f's 10,800-tick battles, drops
late actions that the rules call legal: rescore compares only builds that share it. `sim/modal/` holds the simulator's
own Modal scripts. The Rust engine and headers in `sim/` match the source digest for cocsim 2561ce8.
See the [build record](lib/README.md) for the clock, compiler and target. The scripts `plan.py`, `teacher.py`, `train.py`
(PPO) and `eval.py` fan the planner, the SFT teacher, training and the simulator's eval out over containers. Each
docstring shows its command.

## Training in another workspace

`setup`, `export`, `merge`, `import_adapter` and an `sft` with no eval and no dev answers run in a workspace whose Modal
profile is not in `modal_runs.EXPORT_PROFILES`, and their images there carry no table export. Apart from `setup`, which
cached the release once on a scratch volume, they have run only in `test_transfer.py` and `test_modal_runs.py`.

The launching machine needs only the Modal client. On an Intel Mac:

```sh
alias modal='uvx --python 3.12 --from modal==1.7.0 --with cbor2==5.7.1 modal'
```

Modal 1.7.0 pulls cbor2 6, which has no Intel Mac wheel and does not build without Rust; cbor2 5.7.1 has one. Both
images are public on Amazon ECR Public, no run uses a Modal secret, and Inkling-2-Mini is public and ungated, so no
Hugging Face token is needed. The warm start needs one H200 there, or four with `--train-gpus 4`, and its merge a CPU
container. Every command below names its workspace with `MODAL_PROFILE`, `E` (a profile of `EXPORT_PROFILES`) or `NEW`
(the other workspace's), so none changes the active profile.

`setup` recreates, in the workspace it runs in:

- the Volume (`COCSIM_VOLUME`, by default `raidbench-inkling-cache`), created when missing;
- Inkling-2-Mini at `BASE_REVISION` in the Volume's Hub cache, which downloaded in about a minute;
- Halo's Hopper image, built on first use. Every run ships the code, the recipes and, under an export profile, the
  cocsim build from the checkout.

Everything else is built in `E` and copied over. Sizes are as of December 12:

| What | Size | Built in `E` by |
| --- | --- | --- |
| the menu `M` | 9 KB (the placeholder's 5 loadouts) to 14 KB (16 loadouts) | the menu teacher, then `sft example` |
| the SFT rows `R` and `R.report.json` | 21 KB a row on the earlier task (its 2,776 warm-start rows took 58 MB); a menu's listing adds to each | `rows` |
| a model, as the adapters that made it | about 42 MB a link: the 15.5 MB adapter and the 26 MB tokenizer | `export` |

A merged model (19.6 GB of shards) never moves: `import_adapter` merges its adapters onto the release again and holds
each merge's shards to the sender's by sha256. The copies go through the launching machine, outside the repository:

```sh
mkdir -p /tmp/cocsim-move
MODAL_PROFILE=E modal volume get raidbench-inkling-cache cocsim/menus/M.json /tmp/cocsim-move/
MODAL_PROFILE=E modal volume get raidbench-inkling-cache cocsim/rows/R.jsonl /tmp/cocsim-move/
MODAL_PROFILE=E modal volume get raidbench-inkling-cache cocsim/rows/R.report.json /tmp/cocsim-move/
MODAL_PROFILE=NEW modal volume put raidbench-inkling-cache /tmp/cocsim-move/M.json cocsim/menus/M.json
MODAL_PROFILE=NEW modal volume put raidbench-inkling-cache /tmp/cocsim-move/R.jsonl cocsim/rows/R.jsonl
MODAL_PROFILE=NEW modal volume put raidbench-inkling-cache /tmp/cocsim-move/R.report.json cocsim/rows/R.report.json
```

A warm start in `NEW`, scored in `E`, from the repository root:

1. `MODAL_PROFILE=NEW modal run competition/cocsim/modal_runs.py::setup`
2. `MODAL_PROFILE=NEW modal run --detach competition/cocsim/modal_runs.py::sft --work /vol/cocsim/menu/warm-start
   --rows /vol/cocsim/rows/R.jsonl --menu /vol/cocsim/menus/M.json --split ''`. It refuses rows their report does not
   describe, rows built on another menu file and a row past the recipe's `max_length`. `--train-gpus 4` trains data
   parallel on four H200s, each accumulating a quarter of the recipe's batch, as an expert round's fine-tune does.
   `--start` names a merged fine-tune on the volume to train a new adapter on instead of the release, such as an
   earlier warm start; the adapter merges into it, and an export follows the chain back to the release.
3. `MODAL_PROFILE=NEW modal run --detach competition/cocsim/modal_runs.py::export --model
   /vol/cocsim/menu/warm-start/merged` writes the model's adapters, each with its run's recipe, and a manifest: the
   release commit, the round, its dev scores, the commit of this checkout and every file's sha256. It prints the `modal
   volume get` line that downloads the folder; give it `MODAL_PROFILE=NEW`, then put the folder on `E`'s Volume under
   `cocsim/imports/`.
4. `MODAL_PROFILE=E modal run --detach competition/cocsim/modal_runs.py::import_adapter --folder
   /vol/cocsim/imports/menu-warm-start` checks every file against the manifest, merges the adapters onto the cached
   release in order under the folder's `work/`, moves the last into `merged/` once its shards match, and prints that
   path, which `score` and `expert --start` take. A model later trained on that import exports the import's adapters
   before its own, so a chain can cross workspaces more than once.

The import has not run on Modal. Its shard check holds only if Halo's streaming merge writes the same bytes in
both workspaces. If they differ, the import refuses its first link.

What needs the table export itself, and so stays in `E` unless the export goes with it:

- the judged eval (`score`, `compare`, and `sft` with a `--split`) and every dev score (`vllm_score`, `rescore`,
  `--dev-answers`);
- expert and GRPO rounds, in every round: `grpo requests` renders the prompts, and `grpo best` and `grpo groups` play
  each sampled answer;
- building rows, menus and their examples.

The environment renders each prompt from the export (unit stats, building sizes and hitpoints, the deploy spots) and
holds each answer to its roster, and the cocsim library reads the export by path for every battle. A round's
sampling, fine-tune and merge read none of it, but each round needs both kinds of step. As things stand, only the warm
start trains without the export. The rows that go over carry the numbers it lists as text: unit stats in the system
turn, and building sizes, hitpoints and deploy-spot coordinates in the user turn.

Measured on rltesting on December 12, at about $4.54 per H200-hour and $6.25 per B200-hour, on the earlier task: the
warm start (one epoch, 2,776 rows, 170 steps on one H200, with its merge and a dev score) took 2 h 46 min and $15.23;
an expert round with K = 32 on one B200 and one H200 took 69 min and $7.74.

`teacher/teacher-spots.jsonl` (347 records on the 140 training bases, sha256
`7568c6a513df7012f7802041baf8463a5b46286dd37dcf568bf8cb60f504f921`) holds cocsim's plans on the layouts and their
scores, battles that read the table export. cocsim's planner (`sim/modal/teacher.py`) attacked each training base with
five armies typed into that script under two search labels, 980 plans on the 8f5277f build. Each positioned drop then
moved to the nearest of the base's 64 deploy spots (`spots.py`): 0.9 tiles on average, 4.3 at most. Every spot-form plan
compiled, and replays at battle seeds 0 to 2 scored 313.8 on average, against the originals' 330.2. For each base and
army the best spot-form plan was kept when it scored within 10 points of the base's best; that selection used the seeds
it reports, so those means are optimistic. The translation scripts are not in the repository, and nothing here needs
them.

The teacher's armies come from that script, so `sft rows` on a menu keeps only the records whose army is one of the
menu's loadouts. A teacher run on the menu's loadouts would give every base a row.
