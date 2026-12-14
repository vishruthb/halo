---
# The model card: this text is README.md of the model's Hugging Face repo.
license: apache-2.0
base_model: thinkingmachines/Inkling-2-Mini
base_model_relation: adapter
library_name: peft
pipeline_tag: text-generation
tags:
- white-circle-halo-competition
- halo
- lora
- clash-of-clans
- planning
datasets:
- "vbharath/clashbench-th18"
---

# Clashling Alpha

We trained this adapter for the **White Circle Halo Competition** in the `ft-inkling` track. Clashling Alpha reads a scout report, picks one of three armies and writes a schedule for a simulated Town Hall 18 raid in Clash of Clans. We trained checkpoint 107 with one epoch of supervised fine-tuning in Halo 1.3.1. We used rank-16 LoRA on the original [Inkling-2-Mini](https://huggingface.co/thinkingmachines/Inkling-2-Mini/tree/fcd43a4241eb71e9f56f5f4d4bb125438cc613d9) weights.

We began with free-form army selection. Only 20 of 120 early plans followed every rule. For this proof of concept we offered three armies and taught the model how to deploy two of them. The simulator overestimated the third army’s destruction by 18.5 percentage points in our emulator checks.

On 14 unseen bases, Clashling Alpha wrote 41 legal plans out of 42. Base Inkling wrote 10. Average scores rose from 9.3% to 41.4% when invalid plans earned zero. With automatic fixes, Base Inkling scored 44.0% and Clashling Alpha scored 42.9%. We used different sampling temperatures, so the comparison cannot isolate the effect of training.

[Training data](https://huggingface.co/datasets/vbharath/clashbench-th18)

## Files

| File | What |
| --- | --- |
| `adapter_model.safetensors` | the adapter, checkpoint-107 of the training run, the final checkpoint with SHA-256 `50e8d3a25ef21e70c8cf73ae68a002841b5f7674b445dc7605e87b917d3a18bf` |
| `adapter_config.json` | PEFT LoRA config: rank 16, alpha 32, the text tower's attention, base revision `fcd43a42` |
| `tokenizer.json`, `tokenizer_config.json`, `chat_template.jinja`, `processor_config.json` | the tokenizer, chat template and processor config Halo saved with the checkpoint, for the base model |
| `recipe.yaml` | the config that trained this adapter |
| `trainer_state.json` | the run's per-step training log and its test losses |
| `LICENSE` | the license (Provenance and licensing) |

The optimizer, scheduler and RNG states of the checkpoint are not included.

The model was trained and scored with the menu `fixr1-gated` (`competition/cocsim/menus/fixr1-gated.json`, sha256 `9657f28fc47e30a4da68d5aae1c07de4bfbf08acd561aebd1dd1087e82ed5629`, added in commit `a43686d6`) and cocsim 2561ce8 (library sha256 `49622c2027aa2c97148afd13ddf599a5883038e52b7ea3f1b5ebc573fabef7e7`).

## What it does

Given one scouted Town Hall 18 base and the loadout menu `fixr1-gated`, it answers one JSON object, `{"loadout": ID, "actions": [...]}`: which of the menu's armies to bring, and timed troop, hero and siege machine deploys at the base's 64 deploy spots, hero abilities and spell casts. In think mode it reasons first. In plan mode it writes the answer at once. Generation stops at 8,192 new tokens, reasoning included, and an answer cut there is not read and scores 0. The prompt is built by `competition/cocsim/prompt.py` from the scouted base, the menu and the client's data tables (not redistributed). The model is not meant for another prompt format.

The menu's loadouts, each with camp troops, four heroes with equipment and pets, spells and a siege machine, and no Clan Castle troops or spells:

| Loadout | Kind | Camp troops | Siege machine | Heroes | Taught |
| --- | --- | --- | --- | --- | --- |
| `yeti` | ground | 10 Super Yeti, 1 Wall Breaker | Wall Wrecker | Archer Queen, Barbarian King, Grand Warden, Royal Champion | yes |
| `loondr` | air | 19 Balloon, 8 Rocket Balloon, 6 Dragon Rider, 1 Super Dragon, 1 Minion | Air Troop Launcher | Barbarian King, Dragon Duke, Grand Warden, Minion Prince | yes |
| `drider` | air | 14 Dragon Rider, 1 Minion | Air Troop Launcher | Archer Queen, Dragon Duke, Grand Warden, Minion Prince | no |

An army tournament in cocsim chose seven loadouts from 253 candidate armies on the training bases: armies the planner proposed by open search, and seeded random troop draws whose heroes, spells and siege machine the planner searched. No army was written by hand. Three of the seven, chosen for budget, were written into this menu with the attacking Clan Castle left empty. Plain drops of each in the real game were compared with the simulator under a rule fixed before the plays, and `drider` failed it, 18.5 points high, so no training row teaches it. We had first kept it after another Dragon Rider army failed the same rule, a departure from that rule. The menu still lists it.

cocsim, a battle simulator built from the client's data tables, plays the answer and scores 100 × stars + destruction percent, out of 400. The headline strict score gives an answer that breaks any rule 0. The clamped (repaired) score plays what it can of a broken answer and counts each violation, and the protocol score zeroes only the violations the suite's protocol calls invalid. This model was trained, chosen and scored on cocsim 2561ce8.

## Intended use

Research on planning with language models in a simulated game, and reproducing the competition result. Not for live play: it was trained and scored only in cocsim, its one check in the real game failed the pass we had set for it in advance and did no better than a plain drop of the same army (Results), and it plays only the menu it was trained with.

## Results

### Held-out evaluation

The 14 heldout bases of the suite `th18-v2`, sampling seeds 0, 1 and 2 (42 answers per model), think mode, battle seeds 0 to 2, menu `fixr1-gated`, cocsim 2561ce8. This model samples at temperature 0.05 and the base model at 1.0. Scores are shares of 400.

| | Base Inkling-2-Mini, T 1.0 | This model, T 0.05 | This − base (paired by base, 95% CI) |
| --- | --- | --- | --- |
| strict score | 0.093 [0.046, 0.143] | 0.414 [0.341, 0.484] | +0.320 [+0.248, +0.390] |
| protocol score | 0.102 [0.057, 0.150] | 0.414 [0.341, 0.484] | +0.311 [+0.238, +0.384] |
| clamped score | 0.440 [0.365, 0.505] | 0.429 [0.364, 0.491] | -0.011 [-0.104, +0.073] |
| mean reward, of 400 | 176.0 [146.1, 201.9] | 171.5 [145.6, 196.4] | -4.5 [-41.6, +29.4] |
| stars | 1.159 [0.897, 1.389] | 1.119 [0.889, 1.341] | -0.040 [-0.365, +0.270] |
| destruction % | 60.1 | 59.6 | -0.5 [-7.5, +6.2] |
| rule-clean answers | 10 of 42 | 41 of 42 | +0.738 [+0.619, +0.857] (share) |
| cut at the token cap | 1 of 42 | 0 of 42 | |
| loadout picks | `yeti` 21, `loondr` 18, `drider` 2, none 1 (the answer cut at the cap) | `yeti` 28, `loondr` 14, `drider` 0 | |
| one-spot, tick-0 template answers | 0 of 42 | 38 of 42 | |

The whole gain is rule-following. The strict score gives an answer that breaks any rule 0, and 32 of the base model's 42 answers were not rule-clean (31 broke a rule and one was cut at the token cap), against 1 of this model's. Scored as played, with what can be played of a broken answer (the clamped score), the base model's answers attack about as well as this model's: the clamped score, the mean reward and the stars are level, and each of their intervals includes 0. Base by base, this model's strict score is higher on all 14 bases. Its clamped score is higher on 8 and lower on 6. The strict score by sampling seed 0, 1 and 2 is 0.364, 0.481 and 0.396 for this model and 0.104, 0.066 and 0.111 for the base model. No heldout battle of either model reached 3 stars.

### How it was chosen

At 02:48 UTC on December 14, before this model had a result, we wrote down that it would ship only if, on the 15 dev bases (sampling seed 0, think mode, temperature 0.05, battle seeds 0 to 2, cocsim 2561ce8), its mean reward minus our first model's, paired by base, was 0 or more, and it gave no more than 2 fewer rule-clean answers. Our first model's saved dev answers were re-graded on 2561ce8, nothing sampled again.

| | Our first model, re-graded | This model | This − first (paired, 95% CI) |
| --- | --- | --- | --- |
| mean reward, of 400 | 180.5 | 216.8 | +36.3 [-4.7, +79.5] |
| strict score | 0.292 | 0.542 | |
| stars | 1.16 | 1.51 | |
| rule-clean answers | 9 of 15 | 15 of 15 | |
| loadout picks | hyb2 13, gro1 1, hyb1 1 | `yeti` 10, `loondr` 5, `drider` 0 | |

Both conditions hold, so this model ships. The interval includes 0, so 15 bases do not establish that it plans better than our first model, and the two chose from different menus: our first among three Ruin Witch armies with Clan Castle troops, this one among the castle-empty armies above.

### One template

At temperature 0.05 it mostly writes one template rather than a plan for the base. In 14 of its 15 dev answers and 38 of its 42 heldout answers, it drops every unit at one deploy spot at tick 0 and casts every spell at tick 0, all on one point except in one heldout answer that spreads its spells over 8 points, with hero abilities set to fire when the hero falls below 50% of its hit points. The spot and the cast point vary by base. The teacher plans it learned from use 5.01 drop spots and 6.5 drop ticks per answer on average for `yeti`, and 7.91 and 12.9 for `loondr`. Our reading is that its reward rests on the army it picks and that template.

### Temperature 1.0

At 04:56 UTC on December 14, before any result of this model at temperature 1.0 existed, we wrote down that 1.0 would replace 0.05 only if, on the 15 dev bases at sampling seeds 0, 1 and 2 (45 answers), its mean reward, paired by base, was at least the 0.05 run's 216.8 and its rule-clean rate was at least 13 of 15. At 1.0 its mean reward was 179.9 against 216.8, paired by base -36.9 [-77.4, +3.6], and 21 of its 45 answers were rule-clean. Both conditions fail, so 0.05 stays. At 1.0 its plans vary: 6.3 drop spots, 10.0 drop ticks and 7.8 cast ticks per answer, and no template answer. They break the rules more often and score lower.

### Gameplay check

We played this model's own answer for the team's own base (temperature 0.05. It picked `loondr` and wrote 28 actions) twice in the game (a private-server copy of the game client at the same version, 18.600.7. We do not name the server), with the attacking Clan Castle empty, after writing down a pass of a mean of 2.0 stars or more. It won 2 stars at 50%, destroying the Town Hall, in 107 s, and 1 star at 48%, destroying the Town Hall, in 75 s: a mean of 1.5 stars and 49%, so it fails. Plain drops of the same army on the same base won 1 star at 46% and 2 stars at 54%, a mean of 1.5 stars and 50%: the model's plan did no better than the plain drop. A third plain drop, 2 stars at 50%, fielded an Ice Hound in place of the Super Dragon, so it is not the same army. All 28 actions executed in both plays. In the first, two deploys put down one unit more or fewer than planned (7 where the plan had 6, and 5 where it had 6). The plan puts 24 of its actions at tick 0, which taps cannot land in one tick: in the game the troops landed in ticks 0 to 18 (the Super Dragon and the Minion at about 90 to 120, after a retried tap), the siege machine and all 8 spells at about ticks 133 to 184, 2 to 3 seconds after the first drop, and the four hero abilities on time. The runner that plays the actions was changed between an earlier attempt, which crashed, and these two plays: it now caps a wave at 24 units. Replaying the two plays as executed, cocsim 2561ce8 gives 1 star at 46% and 1 star at 39%: destruction 4 and 9 points below the game's, and one star fewer in the first play.

### Earlier adapter

Our first model was trained on the menu `tournament-fast1`, three Ruin Witch armies (gro1, hyb1, hyb2) with Clan Castle troops, and scored on cocsim 5fbcbc8, which overrated those armies: on 16 battles played in the real game with them, 5fbcbc8 missed the destruction by 21.4 points on average, and the fixed build 2561ce8 by 7.1. On the 14 heldout bases, at sampling seeds 0, 1 and 2, it scored a strict 0.539 at temperature 0.05 against 0.171 for base Inkling-2-Mini at 1.0 (+0.368 [+0.223, +0.511]), with 36 of its 42 answers rule-clean against 11 of 42. Replayed on 2561ce8 (the same 126 saved heldout answers, nothing sampled again), the two strict scores fall to 0.348 and 0.099, a difference of +0.248 [+0.147, +0.355]. Its clamped score at 0.05 falls from 0.617 to 0.385, and at 1.0 its clamped lead over the base model falls from +0.119 to +0.086 [-0.012, +0.191]. Temperature 0.05 was chosen for it on the dev set after both models' heldout results at 1.0 (sampling seed 0) had been seen.

Its heldout figures on 5fbcbc8, think mode, scores as shares of 400 with 95% intervals over bases. The first three columns cover sampling seeds 0, 1 and 2. The base model at 0.05 covers sampling seed 0 only:

| | Base, T 1.0 | First model, T 1.0 | First model, T 0.05 | Base, T 0.05 |
| --- | --- | --- | --- | --- |
| sampling seeds (answers) | 0, 1, 2 (42) | 0, 1, 2 (42) | 0, 1, 2 (42) | 0 (14) |
| strict score | 0.171 [0.105, 0.238] | 0.166 [0.076, 0.274] | 0.539 [0.424, 0.653] | 0.000 [0.000, 0.000] |
| clamped score | 0.426 [0.365, 0.491] | 0.545 [0.466, 0.630] | 0.617 [0.520, 0.708] | 0.238 [0.089, 0.401] |
| protocol score | 0.191 [0.126, 0.252] | 0.182 [0.083, 0.298] | 0.578 [0.476, 0.682] | 0.000 [0.000, 0.000] |
| stars | 1.127 [0.937, 1.333] | 1.476 [1.214, 1.746] | 1.698 [1.381, 2.000] | 0.643 [0.214, 1.143] |
| destruction % | 57.7 [51.0, 64.3] | 70.5 [62.5, 78.5] | 76.9 [68.8, 84.0] | 31.0 [12.4, 50.9] |
| three-star share % | 10.3 [3.2, 19.0] | 16.7 [4.8, 31.0] | 24.6 [11.9, 38.1] | 0.0 [0.0, 0.0] |
| legal (rule-clean) answers | 11 of 42 | 11 of 42 | 36 of 42 | 0 of 14 |
| cut at the token cap | 1 of 42 | 0 of 42 | 0 of 42 | 8 of 14 |

Paired differences, first model minus the base, on 5fbcbc8: both at 1.0 (sampling seeds 0, 1 and 2), strict -0.006 [-0.119, +0.114], clamped +0.119 [+0.026, +0.214], protocol -0.009 [-0.128, +0.117]. Both at 0.05 (sampling seed 0 only), strict +0.519 [+0.343, +0.690], clamped +0.369 [+0.141, +0.580], protocol +0.563 [+0.406, +0.720], most of it the base model breaking at near-greedy. In plan mode (both at 1.0, sampling seed 0) none of its answers was rule-clean. Sampling seeds 1 and 2 of the base model at 0.05 and of plan mode were not run, for the first model those stay seed-0 points.

## Training

- Data: vbharath/clashbench-th18. Attacks found in cocsim 2561ce8 on the 140 training bases of `th18-v2`: for each base and loadout of the menu, a search of how to use the loadout, its plan moved to the base's 64 deploy spots, then a local refinement. Each answer was replayed at battle seeds 0 to 7, and each base kept its best by mean score at seeds 0 to 2, then by mean at seeds 3 to 7, and up to two more close to it. With `drider` left out, the selection kept 219 answers on all 140 bases (`yeti` 95, `loondr` 124). Each kept answer is a row under each of 8 symmetries, except the 2 on the base of the prompt's example, so the rows come from 139 bases: 1,736 rows of 6,782 to 7,542 tokens. Halo holds out 2% of the rows, a random split by row, not by base, as its test split (the recipe's `test_size: 0.02`) and does not train on them: 35 held out, 1,701 trained.
- Recipe: Halo LoRA SFT, rank 16 on the text tower's attention, learning rate 1e-4, cosine, 8 warm-up steps, rows up to 11,264 tokens, seed 0 (`competition/cocsim/recipes/sft-inkling2-mini.yaml`). The config that trained is that file with 1 epoch and 4 accumulation steps a GPU in place of its 2.0 and 16, published here as `recipe.yaml`: data parallel on 4 H200s with 4 accumulation steps of one row each, 16 rows an optimizer step, starting from the release, not from our first adapter. One epoch is 107 optimizer steps, training took 1,299 s, the mean training loss was 0.2505, and the test loss went from 0.2635 at step 25 to 0.2084 at step 107. This adapter is the run's last checkpoint, checkpoint-107.
- Hardware: Modal, 4 H200s for training, one H200 for each eval, CPU containers for cocsim. The army tournament that chose the menu cost $20.48 of Modal CPU and the teacher pass $8.67, as their drivers counted them. By its log the training container held its 4 H200s for about 27 minutes, training and merge (03:27 to 03:55 UTC on December 14), about 1.8 H200-hours, Modal's bill for the training and the evals was not read.

## How to evaluate

Use the command below in the Halo 1.3.1 Hopper image on one H200. Replace `ADAPTER_COMMIT` with the full revision of this repository. The evaluation needs the 18.600.7 client export, which we do not distribute. The launcher checks the export before it starts. It scores the original base at temperature 1.0 and Clashling Alpha at 0.05 over the same three sampling seeds and battle seeds.

```bash
python -m competition.cocsim.reproduce --adapter vbharath/clashling-alpha --adapter-revision ADAPTER_COMMIT
```

## Limitations

- Trained, chosen and scored only in cocsim. cocsim takes its numbers from the client's data tables, but behaviour the tables do not state is a named rule, and only part of it has been checked against the real game, all of it on one base layout. Replayed on 2561ce8, 19 plain drops of searched armies in the real game came out 0.7 points low on average, 13.3 points off in absolute value, and matched the game's stars in 24 of 57 replays (3 battle seeds per play).
- 2561ce8 is unreliable for air and hybrid armies that lean on heroes: it put one Dragon Rider army 30 points low, for three causes we traced and did not fix, and three others 15 to 25 points high, `drider` among them (18.5). `loondr`'s three plain drops (one of them with an Ice Hound in place of the Super Dragon) were 2.3 points low on average and `yeti`'s two 12 points low.
- On the team's base the teacher's searched `yeti` plan, the kind of answer this model learns from, won 1 star in both real plays (62% and 58%), against 2 stars in both for the plain drop of the same army, 2561ce8 put the plan 32 and 35 points too high.
- This model's own answer for that base failed its real-game pass: 1.5 stars and 49% over two plays, no better than the 1.5 stars and 50% of two plain drops of the same army (Results).
- At temperature 0.05 it mostly writes one template rather than a plan for the base: 38 of its 42 heldout answers and 14 of its 15 dev answers drop every unit at one spot at tick 0 and cast every spell at tick 0, on one point in all but one heldout answer. At temperature 1.0 its plans vary, but it breaks rules more often and scores lower.
- On heldout its whole lead over the base model is rule-following: scored as played, the base model's answers attack about as well (clamped score -0.011 [-0.104, +0.073], mean reward 176.0 against 171.5, stars 1.159 against 1.119). The suite's shift and real sets were not scored for it.
- Its lead over our first model on the dev set, +36.3 of 400 [-4.7, +79.5] on 15 bases, includes 0, and the two chose from different menus.
- It plays two loadouts of one menu, `yeti` and `loondr`. The prompt also lists `drider`, which no row teaches, and it cannot field another army. The taught armies leave the attacking Clan Castle empty.
- Separate work auditing every unit, equipment and pet mechanic and fixing hero behaviour is still under way. Nothing from it is in the build this model was trained and scored on.
- Sampling it at batch 16 needs an H200: on an 80 GB H100 the eval runs out of memory at the first prefill (the experts load as bfloat16, about 49 GiB).

## Provenance and licensing

Clashling Alpha uses the [Apache 2.0 license of Inkling-2-Mini](https://huggingface.co/thinkingmachines/Inkling-2-Mini). The [competition terms](https://whitecircle.com/halo/competition/terms.md) distinguish the trained model from changes to the Halo framework. Third-party materials retain their original terms. The package excludes base weights and Supercell’s client tables.
