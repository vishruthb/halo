# Clashling Alpha

By [@vishruthb](https://github.com/vishruthb) and [@0x3ddie](https://github.com/0x3ddie)

Team lead: [@vishruthb](https://github.com/vishruthb)

## Research summary

Clashling Alpha teaches Inkling to plan and execute raids in Clash of Clans. We test each plan in a simulator.

A Clash of Clans raid can last three minutes. The first troop drop can put an army beyond the reach of a spell a minute later. The attacker has a limited army and cannot see every trap. We chose this task to study how a model plans for consequences that take time to unfold.

The model reads a scout report, chooses an army from a menu and schedules the entire raid before the battle begins. It gets no feedback during the raid. Our Rust simulator, cocsim, runs each plan with several battle seeds. We measure how often the plan follows the rules and how much of the base the army destroys.

We used White Circle Halo to train **Clashling Alpha**, a rank-16 LoRA adapter for [Inkling-2-Mini](https://huggingface.co/thinkingmachines/Inkling-2-Mini). We searched for attacks on training bases and used supervised fine-tuning to teach Inkling the commands. In 42 attempts across 14 held-out layouts, Clashling Alpha submitted **41 legal plans**. Base Inkling submitted **10**. The average score across bases rose from 9.3% to 41.4% when we gave invalid plans zero points. We sampled the base at temperature 1.0 and Clashling Alpha at 0.05, so the experiment measures the combined effect of training and decoding.

When cocsim skipped invalid actions and ran the rest, Base Inkling scored 44.0% and Clashling Alpha scored 42.9%. In 38 of 42 plans, Clashling Alpha deployed every unit at a single spot and cast every spell at the start. We found stronger evidence for better rule compliance than for better strategy.

An early simulator version let Ruin Witches attack directly and summoned about three times as many Ruin Knights as we saw in gameplay. We checked the simulator against recordings on our own base, fixed the mechanics and repeated the army search. We then trained a new adapter from Base Inkling. All Clashling Alpha results use build `2561ce8`.

All paths start at the root of the [submission branch](https://github.com/vishruthb/halo/tree/submission). Detailed tables use fractions of the maximum score, so 0.414 means 41.4%.

## Raid planning

**Scout report.** The model sees a Town Hall 18 layout with visible buildings, hero banners and 64 deployment spots. We hide traps, hidden buildings and Clan Castle troops. The system prompt lists the army IDs, their contents and unit statistics. It also gives one example plan.

**Raid plan.** The model returns a single JSON object, `{"loadout": ID, "actions": [...]}`. The 8,192-token limit covers both reasoning and the answer. The model selects a menu army and schedules troop, hero, siege machine and Clan Castle deployments. It also chooses when to activate hero abilities, open the siege machine and cast spells at specific locations.

**Battle execution.** The simulator runs actions in time order. It caps each deployment at the remaining troop count and skips invalid actions. Examples include unavailable spells, unknown units, invalid locations and actions beyond the battle time limit. We count each type of correction. A plan scores zero if it lacks a single valid JSON object, names an unknown army or contains no playable action.

**Scoring.** We run each playable plan on the full base, including traps, with three battle seeds. Each star earns 100 points and each percentage point of destruction earns one point, up to 400 points. The strict score gives zero for any violation. The adjusted score uses the simulator’s corrections without a penalty. We also report legal plans, token limits, violation types and army choices for each base.

**Training feedback.** Most early Base Inkling plans broke at least one rule. Adjusted scores helped us distinguish a small mistake from an unusable plan. We use strict scores for the main comparison.

## Battle simulator

cocsim reads every stat (hit points, damage, speeds, ranges, housing, spell timings, hero equipment, pets) from the table export of the 18.600.7 client. Behaviour the tables do not state is a named rule in `competition/cocsim/sim/src/rules.rs`, so a measurement in the real game can settle it. It plays the attacking side (troops, heroes with equipment and abilities, pets, spells, siege machines, Clan Castle troops and summoned units) against defenses, traps, defending heroes and the Clan Castle.

- **Speed.** We recorded about 35 ms per battle on one core and 493 battles per second on a 32-core Modal container for the defensive simulator. We have no equivalent timing for the current attack simulator.
- **Build.** Halo loads `competition/cocsim/lib/libcocsim.so` because its image lacks a Rust toolchain. We built 2561ce8 with Rust 1.88.0 on manylinux2014 (glibc 2.17). This version adds the Ruin Witch and Air Troop Launcher fixes to 5fbcbc8. The source and headers under `competition/cocsim/sim` match the digest in `competition/cocsim/lib/README.md`.
- **Verification.** Build 8f5277f matched all 394 battles across Linux, macOS and Halo’s `hopper-1.3.1` image. It passed 369 simulator tests. Build 154c608 passed 412 tests. We did not repeat the full suite or the 394-battle check on 2561ce8.
- **Layout effects.** Summon locations do not follow layout transformations. Across the seven rotations and reflections, the planner’s score drops by 3 to 6 points on average. We evaluate each test base in its original orientation.

## Training and evaluation data

**Sources.** We used 99 Town Hall 18 layouts and 96 Town Hall 17 layouts from [Goofy Goblins](https://goofygoblins.gg). We also recorded 3 of our own Town Hall 18 bases in the game.

**Dataset splits** for `th18-v2`

| Set | Bases | Use |
| --- | --- | --- |
| train | 140 (69 TH18, 71 TH17), under all 8 symmetries | search, SFT rows, expert rounds |
| dev | 15 TH18 | model selection, training curves |
| heldout | 14 TH18 | the judged eval |
| heldout_sym | the same 14 under all 8 symmetries | robustness |
| shift | 23 TH17 designs built at TH18 levels | distribution shift |
| real | 3 of our own bases | the bases of the real-game raids, in `competition/cocsim/layouts/nulls_real` |

A training layout is dropped, with its near-copy group, when under any symmetry its buildings match an eval base's: a Jaccard of 0.6 or more on (type, x, y), or half of each base's non-wall buildings with a same-type building within 2 tiles in the other. Menus and SFT rows refuse any eval base: a menu whose search played one, an example answer on one, and a teacher record on one are all rejected.

We built 1,736 training examples from 217 planner demonstrations on 139 of 140 training bases. We reserved the remaining base for the prompt example. Each demonstration has 8 orientations and uses 6,782 to 7,542 tokens. Our earlier dataset used 390 demonstrations on 139 bases with the same 8 orientations, for 3,120 examples of 7,399 to 8,058 tokens each.

## Army selection

Our search algorithm built the army menu from training bases. The model chose an army for each base. We used these search results for the planner, prompt example, evaluation and emulator raids.

**Army strength.** In an early experiment, we replayed one planner attack on each of 140 training bases. The full armies averaged 388.5 of 400 points. Keeping just one hero lowered the average to 106.1. Removing pets alone gave 269.2. Removing the siege machine and Clan Castle troops gave 281.2. When we matched the early model’s usual army and deployment pattern, the score fell to 38.4.

**Army search.** The planner described here (cocsim's `discover` work) is in the builds both tournaments ran, 4e75e06 and 2561ce8. The source for 2561ce8 lives in `competition/cocsim/sim`. It searches the whole army with the plan: four troop-kind slots over the troops the export trains at Town Hall 18, with shares splitting the camp housing, plus heroes with equipment and pets, spells, a siege machine and Clan Castle troops and spells. Every candidate decodes to a legal, complete army by construction, and templates that steer the search name no unit.

### Army selection rounds

We generated candidates through open search on 140 training bases and random troop draws. The planner chose heroes, spells and siege machines for each draw. We also tested alternative siege machines.

1. We removed duplicates and tested each candidate on 6 bases.
2. We kept 60 armies, including the top 10 ground, air and hybrid armies. Each faced 12 bases with two search seeds.
3. We kept 12 finalists, including at least 3 per family.

The ranking gave 50% weight to the planner’s attack, 25% to a single deployment point and 25% to random plans. We grouped armies by family, siege machine and heroes. We kept up to 8 group winners within 30 points of the best score. Each menu records its source tables and search bases. The scorer rejects placeholder menus.

The first tournament (fast1, on cocsim 4e75e06) started from 260 proposal searches: 140 open searches, 30 troop lists carried over from an earlier screen of 300 random armies, and 90 random draws. With siege variants added and duplicates merged they made 302 candidates. The final stage played its 12 on all 140 training bases. That is 5,192 searches, $49.71 of Modal CPU in 37 minutes. Its menu, tournament-fast1, holds gro1 (ground, Wall Wrecker), hyb1 (hybrid, Wall Wrecker) and hyb2 (hybrid, Air Troop Launcher), and all three carry Ruin Witches (6, 10 and 9). So did 62 of the 140 open proposals, all of the top 12 after stages 1 and 2, and 9 of the 12 finalists. The simulator it ran on raised about three times the game's Ruin Knights (Simulator accuracy), and the open search, whose population is seeded mostly with one-kind armies of every troop, settled on 13 Ruin Witches, as many as the camp holds, in 29 of its 140 searches (19 distinct armies).

**Second army search.** Once the Ruin Witch was fixed, the first menu could not be trusted, so we ran the tournament again on cocsim 2561ce8 (run fixr1). We dropped the 30 screen lists, which had been ranked on a build with the Ruin Witch error, and ran a reduced schedule: the final stage played 40 of the training bases instead of 140. A local pilot had already shown what to expect: on the first engine fix (154c608, before the launcher change that 2561ce8 adds) the 22 candidate loadouts with Ruin Witches fell from a composite of 251.3 to 200.6 on the one base it searched, and from 239.6 to 164.7 in plays with no search over 6 bases, while the 14 without them held (209.5 and 209.4 with no search). The first menu's hyb2 fell the most, from 305.1 to 138.1.

The second search produced 253 candidates in 71 groups from 140 open searches and 90 random draws. The candidates included 83 distinct open-search armies, 90 random armies and 80 siege variants. The three rounds ran 1,518, 1,440 and 480 tasks. Modal CPU time cost $20.48 for 19 minutes.

Only 2 of 140 open proposals included Ruin Witches, down from 62. No Ruin Witch army reached the final round. The most common main troops were Super Yetis (15), Dragon Riders (14) and Electro Titans (13). Seven armies finished within 30 points of the leader.

| Loadout | Kind | Camp troops | Siege machine | Heroes | Composite | Three-star share |
| --- | --- | --- | --- | --- | --- | --- |
| gro1 | ground | 10 Super Yeti, 1 Wall Breaker | Wall Wrecker | Archer Queen, Barbarian King, Dragon Duke, Grand Warden | 263.1 | 32% |
| air1 | air | 19 Balloon, 8 Rocket Balloon, 6 Dragon Rider, 1 Super Dragon, 1 Minion | Air Troop Launcher | Barbarian King, Dragon Duke, Grand Warden, Minion Prince | 261.3 | 56% |
| hyb1 | hybrid | 6 Electro Titan, 4 Lava Hound, 1 Electro Dragon, 1 Baby Dragon | Wall Wrecker | Archer Queen, Barbarian King, Grand Warden, Royal Champion | 252.0 | 44% |
| gro2 | ground | 10 Super Yeti, 1 Wall Breaker | Wall Wrecker | Archer Queen, Barbarian King, Grand Warden, Royal Champion | 259.9 | 31% |
| air2 | air | 10 Baby Dragon, 5 Electro Dragon, 2 Ice Hound, 1 Inferno Dragon, 1 Balloon, 1 Minion | Troop Launcher | Barbarian King, Dragon Duke, Grand Warden, Minion Prince | 256.0 | 40% |
| air3 | air | 14 Dragon Rider, 1 Minion | Air Troop Launcher | Archer Queen, Dragon Duke, Grand Warden, Minion Prince | 255.9 | 52% |
| hyb2 | hybrid | as hyb1 | Troop Launcher | Archer Queen, Barbarian King, Grand Warden, Royal Champion | 245.2 | 40% |

These scores cover 40 bases. The first search used 140 bases and an earlier simulator, so scores across searches are not directly comparable. The search included Clan Castle troops and spells. We removed them for the emulator checks and training. The model could choose `yeti` (gro2), `loondr` (air1) or `drider` (air3). We excluded Dragon Rider demonstrations after the emulator checks.

### Demonstration selection

The planner searched each army on the original orientation of each training base. It used 24 candidates, 24 iterations and 4 beliefs. We mapped each plan to 64 deployment spots and refined the actions locally.

We ranked plans by average score on battle seeds 0 to 2, then by average score on seeds 3 to 7. Each base contributed its best plan and up to two close alternatives. The dataset card gives the selection rule.

**Clashling Alpha.** All 420 searches finished on build 2561ce8. The evaluation scorer reproduced all 326 initial scores. The search cost $8.67 on Modal CPUs against a $20 budget.

After excluding `drider`, we repeated selection on the same search results. We kept 219 plans across 140 bases, including 95 for `yeti` and 124 for `loondr`. Of these, 205 came from the first selection and 14 replaced other plans. They averaged 397.4 of 400 on seeds 0 to 2 and 392.4 on seeds 3 to 7.

Dragon Riders had led on 55 bases. Another army also scored 400 on 53 of those bases. The best alternatives on the other two scored 296 and 292.3.

**Earlier model.** The first search used 5fbcbc8 and tournament-fast1. Its 420 tasks produced 393 records (136 gro1, 126 hyb1 and 131 hyb2). The averages were 400.0 and 399.5 for the two seed groups. CPU search cost $13.72. The older teacher file in the repository contains 347 plans from five manually specified armies. Use the release dataset to reproduce the final training labels.

## Model training

We used Halo 1.3.1 on Modal. We tested two training methods.

1. **Warm start (SFT).** Halo LoRA SFT with rank 16 on the text tower's attention, one GPU at EP1, built from Halo's `examples/sft/inkling2/inkling2-mini-1gpu-lora.yaml` (recipe `competition/cocsim/recipes/sft-inkling2-mini.yaml`): learning rate 1e-4, cosine, 8 warm-up steps, 16 accumulation steps of one row, rows up to 11,264 tokens. A row is one training base under one symmetry, with the teacher's answer turned with the base, its loadout id, and as reasoning a tally of what the actions spend.
2. **Expert rounds.** Each round samples the current model on the training rows with Inkling 2's vLLM server and plays every answer in cocsim. It keeps each row's best legal answers that scored above 0 as SFT rows in the model's own words, fine-tunes a fresh LoRA on the sampled model for one epoch with the same recipe on every row kept so far, and folds it in with Halo's streaming merge. A repaired answer is never kept: it would teach the violation it held. Rounds train on rows up to 18,368 tokens. One H200 step peaked at 136 GiB.
3. **Final training recipe.** We trained Clashling Alpha with one SFT pass from the original model weights. Our first model also used only SFT. Neither model used expert iteration or offline GRPO (`competition/cocsim/recipes/offline-grpo-inkling2-mini.yaml`). We drafted an environmental GRPO recipe (`competition/cocsim/recipes/env-grpo-inkling2-mini.yaml`) but did not run it.

### Checkpoint 107

We trained a rank-16 adapter from Inkling-2-Mini revision `fcd43a42`. Halo reserved 35 of 1,736 examples for validation. One epoch over 1,701 examples took 107 steps with a global batch size of 16. We used four H200s and four gradient accumulation steps per GPU.

Training took 1,299 seconds. Mean training loss was 0.2505. Validation loss fell from 0.2635 at step 25 to 0.2084 at step 107. We released the last checkpoint as `vbharath/clashling-alpha` with SHA-256 prefix `50e8d3a25ef2`. Training and merging occupied four H200s for about 27 minutes, or 1.8 H200-hours.

Our first model, the earlier stage, was that warm start on 3,120 rows (390 teacher answers on 139 bases under 8 symmetries, Halo held out 63 as its test split and trained on 3,057), one epoch of 192 steps of 16 rows, data parallel on 4 H200s with 4 accumulation steps a GPU. Training took 2,503 s and its container 2.95 H200-hours. The test loss went from 0.2619 at step 25 to 0.1952 at step 192.

## Test results

**Test conditions.** Both models used think mode, the fixr1-gated army menu and cocsim 2561ce8. Each model produced 42 plans across 14 bases with sampling seeds 0, 1 and 2. We used battle seeds 0 to 2. We sampled Clashling Alpha at temperature 0.05 and Base Inkling-2-Mini at the default 1.0. For each 95% percentile interval, we drew 10,000 bootstrap samples of whole bases. The `compare.py` script pairs plans by sampling seed and row.

| | Base, T 1.0 | Ours, T 0.05 | Ours − base (paired, 95% CI) |
| --- | --- | --- | --- |
| strict score | 0.093 [0.046, 0.143] | 0.414 [0.341, 0.484] | +0.320 [+0.248, +0.390] |
| protocol score | 0.102 [0.057, 0.150] | 0.414 [0.341, 0.484] | +0.311 [+0.238, +0.384] |
| repaired (clamped) score | 0.440 [0.365, 0.505] | 0.429 [0.364, 0.491] | -0.011 [-0.104, +0.073] |
| mean reward, of 400 | 176.0 [146.1, 201.9] | 171.5 [145.6, 196.4] | -4.5 [-41.6, +29.4] |
| stars | 1.159 [0.897, 1.389] | 1.119 [0.889, 1.341] | -0.040 [-0.365, +0.270] |
| destruction % | 60.1 | 59.6 | -0.5 [-7.5, +6.2] |
| three-star share % | 0.0 | 0.0 | |
| rule-clean answers | 10 of 42 | 41 of 42 | +0.738 [+0.619, +0.857] (share) |
| cut at the token cap | 1 of 42 | 0 of 42 | |
| strict score by sampling seed 0, 1, 2 | 0.104, 0.066, 0.111 | 0.364, 0.481, 0.396 | |
| loadout picks | `yeti` 21, `loondr` 18, `drider` 2, none (cut) 1 | `yeti` 28, `loondr` 14 | |
| All troops at one spot and all spells at tick 0 | 0 of 42 | 38 of 42 | |

Clashling Alpha earned a higher strict score on all 14 bases. Base Inkling lost credit for 32 of 42 plans. It broke a rule in 31 plans and hit the token limit once. Clashling Alpha lost credit once. After corrections, Clashling Alpha scored higher on 8 bases and lower on 6. The confidence intervals for differences in adjusted score, mean reward, stars and destruction all include zero. We did not evaluate Clashling Alpha on the shift or real sets.

**Model selection.** We compared both models on 15 development bases in think mode at temperature 0.05 with sampling seed 0 and battle seeds 0 to 2. Clashling Alpha used the fixr1-gated menu. Our first model used tournament-fast1. We used cocsim 2561ce8 to score both models and reused the first model’s original plans.

| | Our first model, re-graded | Clashling Alpha | Clashling Alpha minus first (paired, 95% CI) |
| --- | --- | --- | --- |
| mean reward, of 400 | 180.5 | 216.8 | +36.3 [-4.7, +79.5] |
| strict score | 0.292 | 0.542 | |
| stars | 1.16 | 1.51 | |
| destruction % | 64.9 | 65.7 | |
| rule-clean answers | 9 of 15 | 15 of 15 | |
| loadout picks | hyb2 13, gro1 1, hyb1 1 | `yeti` 10 (mean reward 240.5), `loondr` 5 (169.4), `drider` 0 | |

Clashling Alpha beat our first model on 9 development bases, tied on 1 at 400 points and lost on 5. The confidence interval includes zero. The first model also had a different menu with Ruin Witches and Clan Castle troops, so the comparison measures both model and army changes.

### Deployment patterns

At temperature 0.05, Clashling Alpha deployed all troops at one spot and cast all spells at the start in 14 of 15 development plans and 38 of 42 test plans. In 37 of those test plans, every spell targeted the same point. Base Inkling never used this opening.

The planner used more varied deployments. Its Super Yeti plans averaged 5.01 locations and 6.5 deployment times. Its `loondr` plans averaged 7.91 locations and 12.9 deployment times. The model learned to submit legal plans more consistently than it learned to vary deployment timing.

### Sampling temperature

Before testing temperature 1.0, we set two requirements for switching from 0.05. The new setting had to average at least 216.8 points on the development bases and match a legal plan rate of 13 in 15. We sampled three plans per base using seeds 0, 1 and 2, think mode, menu fixr1-gated and build 2561ce8.

Temperature 1.0 missed both targets. It averaged 179.9 points with a paired difference of -36.9 [-77.4, +3.6]. Only 21 of 45 plans followed every rule. Plans averaged 6.3 deployment locations, 10.0 deployment times and 7.8 spell times. None used the repeated opening.

### Earlier checkpoint results

The following tables cover checkpoint 192. We first scored it on 5fbcbc8, which overestimated Ruin Witch attacks. We then replayed the same plans on 2561ce8.

We trained checkpoint 192 for one epoch with rank-16 LoRA on Inkling-2-Mini’s text attention. The base revision was fcd43a4241eb71e9f56f5f4d4bb125438cc613d9. The SHA-256 prefix for `adapter_model.safetensors` was 164db1dbc0df.

- **Inputs.** Both models used tournament-fast1 (SHA-256 prefix 3d5bf561cd19, digest ba6cce0d), cocsim 5fbcbc8 (library prefix caf05b75) and battle seeds 0 to 2.
- **Sampling.** Each response had an 8,192-token limit, top_p 1.0 and batch size up to 16. The sampler rejects zero temperature, so we used 0.05 for near-greedy decoding.
- **Coverage.** Both models at 1.0 and checkpoint 192 at 0.05 used sampling seeds 0 to 2. Base Inkling at 0.05, plan mode and development runs used seed 0 only. We reused the seed 0 answers in the three-seed runs.
- **Scoring.** We divided rewards by 400, averaged within each base and weighted bases equally. We used 10,000 bootstrap draws for 95% intervals. The pair step in compare.py matches rows by seed and row, including across temperatures. Training-base figures come from our logs.
Sampling seeds 1 and 2 of the base model at 0.05, of plan mode and of dev were not run. Those stay seed-0 points.

Heldout set, 14 bases, think mode. The first three columns cover sampling seeds 0, 1 and 2. The base model at 0.05 covers sampling seed 0 only:

| | Base, T 1.0 | Ours, T 1.0 | Ours, T 0.05 | Base, T 0.05 |
| --- | --- | --- | --- | --- |
| sampling seeds (answers) | 0, 1, 2 (42) | 0, 1, 2 (42) | 0, 1, 2 (42) | 0 (14) |
| strict score | 0.171 [0.105, 0.238] | 0.166 [0.076, 0.274] | 0.539 [0.424, 0.653] | 0.000 [0.000, 0.000] |
| repaired (clamped) score | 0.426 [0.365, 0.491] | 0.545 [0.466, 0.630] | 0.617 [0.520, 0.708] | 0.238 [0.089, 0.401] |
| protocol score | 0.191 [0.126, 0.252] | 0.182 [0.083, 0.298] | 0.578 [0.476, 0.682] | 0.000 [0.000, 0.000] |
| stars | 1.127 [0.937, 1.333] | 1.476 [1.214, 1.746] | 1.698 [1.381, 2.000] | 0.643 [0.214, 1.143] |
| destruction % | 57.7 [51.0, 64.3] | 70.5 [62.5, 78.5] | 76.9 [68.8, 84.0] | 31.0 [12.4, 50.9] |
| three-star share % | 10.3 [3.2, 19.0] | 16.7 [4.8, 31.0] | 24.6 [11.9, 38.1] | 0.0 [0.0, 0.0] |
| rule-clean answers | 11 of 42 | 11 of 42 | 36 of 42 | 0 of 14 |
| cut at the token cap | 1 of 42 | 0 of 42 | 0 of 42 | 8 of 14 |
| loadout picks | hyb1 29, gro1 5, hyb2 2, none 6 (1 cut, 5 not JSON) | gro1 16, hyb2 15, hyb1 10, none (not JSON) 1 | hyb2 33, hyb1 9 | hyb1 6, none (cut) 8 |

Paired differences on the same 14 test bases, first minus second (95% CI), over the sampling seeds each row names:

| Pairing | sampling seeds | strict | repaired (clamped) | protocol |
| --- | --- | --- | --- | --- |
| ours at 0.05 − base at 1.0, each at its better temperature (the headline) | 0, 1, 2 | +0.368 [+0.223, +0.511] | +0.191 [+0.083, +0.298] | +0.387 [+0.262, +0.511] |
| ours − base, both at 1.0 | 0, 1, 2 | -0.006 [-0.119, +0.114] | +0.119 [+0.026, +0.214] | -0.009 [-0.128, +0.117] |
| ours − base, both at 0.05 | 0 | +0.519 [+0.343, +0.690] | +0.369 [+0.141, +0.580] | +0.563 [+0.406, +0.720] |
| ours at 0.05 − ours at 1.0 | 0, 1, 2 | +0.374 [+0.216, +0.518] | +0.071 [-0.044, +0.193] | +0.396 [+0.285, +0.517] |
| base at 0.05 − base at 1.0 | 0 | -0.223 [-0.435, -0.046] | -0.318 [-0.533, -0.109] | -0.223 [-0.435, -0.046] |

In stars, the same bootstrap gives +0.571 [+0.222, +0.929] for the headline pairing and +0.349 [+0.056, +0.651] for both at 1.0 (sampling seeds 0, 1 and 2). Part of the repaired-score gain in both pairings is that the base model at 1.0 wrote no playable plan in 6 of its 42 answers (5 not JSON, 1 cut at the token cap), and each of those scores 0, ours wrote a playable plan in all 42 at 0.05 and in 41 of 42 at 1.0.

Dev set, 15 bases, think mode, both models at 0.05, sampling seed 0 only: the run that chose the temperature.

| | Base | Ours | Ours − base (paired, 95% CI) |
| --- | --- | --- | --- |
| strict score | 0.054 [0.000, 0.163] | 0.380 [0.196, 0.572] | +0.326 [+0.082, +0.555] |
| repaired (clamped) score | 0.366 [0.206, 0.519] | 0.548 [0.394, 0.696] | +0.182 [-0.049, +0.406] |
| protocol score | 0.054 [0.000, 0.163] | 0.482 [0.295, 0.665] | +0.428 [+0.177, +0.654] |
| stars | 0.956 [0.533, 1.400] | 1.489 [1.000, 1.978] | |
| destruction % | 50.7 [30.7, 69.3] | 70.2 [57.1, 82.2] | |
| three-star share % | 2.2 [0.0, 6.7] | 15.6 [0.0, 35.6] | |
| rule-clean answers | 1 of 15 | 9 of 15 | |
| cut at the token cap | 5 of 15 | 0 of 15 | |
| loadout picks | hyb1 10, none (cut) 5 | hyb2 13, gro1 1, hyb1 1 | |

Plan mode (the answer with no reasoning), heldout, both models at 1.0, sampling seed 0 only. It scores below think mode at the same temperature on every score, for both models, whether think is taken at seed 0 or over seeds 0, 1 and 2. Think was the answer mode before any result and stays it.

| | Base | Ours | Ours − base (paired, 95% CI) |
| --- | --- | --- | --- |
| strict score | 0.048 [0.000, 0.144] | 0.000 [0.000, 0.000] | -0.048 [-0.144, +0.000] |
| repaired (clamped) score | 0.274 [0.151, 0.402] | 0.219 [0.096, 0.356] | -0.055 [-0.252, +0.156] |
| protocol score | 0.048 [0.000, 0.144] | 0.000 [0.000, 0.000] | -0.048 [-0.144, +0.000] |
| stars | 0.690 [0.333, 1.071] | 0.571 [0.214, 1.000] | |
| destruction % | 40.6 [24.5, 57.3] | 30.5 [14.0, 47.9] | |
| three-star share % | 0.0 [0.0, 0.0] | 0.0 [0.0, 0.0] | |
| rule-clean answers | 1 of 14 | 0 of 14 | |
| cut at the token cap | 1 of 14 | 1 of 14 | |
| not one JSON object | 3 of 14 | 6 of 14 | |
| loadout picks | hyb1 7, hyb2 3, none 4 | gro1 4, hyb1 2, hyb2 1, none 7 | |

At temperature 1.0 each model produced 11 legal plans in 42 attempts. The first adapter improved the adjusted score by +0.119 [+0.026, +0.214]. The strict difference was -0.006 [-0.119, +0.114].

At 0.05 the first adapter produced 36 legal plans in 42 attempts. Its strict score rose by +0.374 [+0.216, +0.518]. Base Inkling reached the token limit on 8 of 14 attempts at this temperature and produced no legal plans. That comparison used only seed 0.

Against Base Inkling at 1.0, the first adapter at 0.05 led by +0.368 on strict score, +0.387 on protocol score and +0.191 on adjusted score. These results use the earlier simulator.

How far our first model's attacks are from its teacher's, as far as we measured it on 14 training bases and the saved answers (sampling seed 0): the centre of its troop entry spots is about as far from the teacher's as a random spot at temperature 1.0 and somewhat closer at 0.05 (15.5 spots apart on average at 1.0 and 13.1 at 0.05, against 16.0 for a random spot, 14 bases, no interval), and no answer reproduces a teacher action. On those bases the teacher scores 400 and our first model about 251 to 261. All three loadouts reach 400 after refinement on all 140 training bases, so the loadout labels carry no per-base signal. At 0.05 the model picks hyb2 in 33 of 42 test answers (sampling seeds 0, 1 and 2).

**Order of experiments.** We tested think and plan modes at temperature 1.0 with seed 0 before choosing a temperature. On 14 training bases, lowering the first adapter’s temperature from 1.0 to 0.05 raised mean reward from 251 to 261 and legal plans from 5 to 13. We chose 0.05 on the development set, where the strict gain was +0.326 [+0.082, +0.555]. We had already seen both models’ seed 0 test results at 1.0. We ran seeds 1 and 2 after the choice.

### Simulator correction

We replayed 126 test plans on both builds with battle seeds 0 to 2. We kept each original legality decision. Build 5fbcbc8 reproduced all 126 original rewards. The correction affected Ruin Witches and Air Troop Launchers. Every first-menu army included Ruin Witches.

| | Base, T 1.0 | Ours, T 1.0 | Ours, T 0.05 |
| --- | --- | --- | --- |
| strict score | 0.171 → 0.099 [0.057, 0.143] | 0.166 → 0.106 [0.033, 0.194] | 0.539 → 0.348 [0.255, 0.442] |
| repaired (clamped) score | 0.426 → 0.267 [0.211, 0.322] | 0.545 → 0.353 [0.266, 0.447] | 0.617 → 0.385 [0.302, 0.467] |
| stars | 1.127 → 0.651 [0.460, 0.849] | 1.476 → 0.873 [0.587, 1.190] | 1.698 → 0.968 [0.675, 1.262] |
| destruction % | 57.7 → 41.7 [37.3, 45.6] | 70.5 → 54.0 [46.9, 61.5] | 76.9 → 57.2 [51.4, 63.0] |

Paired differences on 2561ce8, first minus second (95% CI), with the value on 5fbcbc8 in parentheses:

| Pairing | strict | repaired (clamped) | stars |
| --- | --- | --- | --- |
| ours at 0.05 − base at 1.0 (the headline pairing) | +0.248 [+0.147, +0.355] (was +0.368) | +0.118 [+0.018, +0.222] (was +0.191) | +0.317 [-0.024, +0.683] (was +0.571) |
| ours − base, both at 1.0 | +0.006 [-0.080, +0.104] (was -0.006) | +0.086 [-0.012, +0.191] (was +0.119) | +0.222 [-0.103, +0.571] (was +0.349) |
| ours at 0.05 − ours at 1.0 | +0.242 [+0.106, +0.370] (was +0.374) | +0.032 [-0.092, +0.153] (was +0.071) | +0.095 [-0.349, +0.532] (was +0.222) |

The error inflated every score, ours at 0.05 most: our strict score at 0.05 was 0.191 too high, about 35% of what the eval reported, and the base model's at 1.0 was 0.072 too high. On the fixed build our lead over the base model at its better temperature is a third smaller and its interval still excludes 0, and near-greedy decoding still raises our strict score. At the same temperature 1.0 the repaired lead shrinks to +0.086 and its interval now includes 0, as do the intervals in stars. On the 15 dev bases (both models at 0.05, sampling seed 0) the re-grade gives ours a strict 0.292 against 0.037 (+0.256 [+0.073, +0.441]) and a mean reward of 180.5 against 122.7 of 400. Those are the first model's figures in the swap rule (Changes to the original plan).

There is no dev curve to show: neither Clashling Alpha nor our first has an expert round.

## Training experiments

We also tested how well each method handled deployment when we chose the army. Each method produced 90 legal schedules across six armies and 15 development bases. We ran each schedule with three battle seeds for 270 raids per method on each simulator build. This experiment restricted deployment commands. Clashling Alpha chose among three armies and used a different plan format, so we report its results separately.

We used supervised fine-tuning (SFT) to teach Inkling to imitate examples. Offline group relative policy optimization (GRPO) rewarded higher scores for the same army and base. In the counterfactual experiment, we varied entry points and spell targets together. A fixed script served as the control.

| Engine | Policy and checkpoint | Average score | Stars | Destruction | Three stars |
| --- | --- | ---: | ---: | ---: | ---: |
| `6a8df94` | Base Inkling | 52.7% | 1.430 | 67.73% | 19/270 |
| `6a8df94` | SFT 102 | 60.1% | 1.637 | 76.53% | 38/270 |
| `6a8df94` | SFT + GRPO 98 | 64.8% | 1.793 | 79.94% | 56/270 |
| `6a8df94` | Counterfactual 168 | 60.8% | 1.674 | 75.66% | 49/270 |
| `6a8df94` | Scripted | 70.7% | 1.993 | 83.39% | 87/270 |
| `2561ce8` | Base Inkling | 38.9% | 0.989 | 56.73% | 0/270 |
| `2561ce8` | SFT 102 | 50.1% | 1.348 | 65.40% | 12/270 |
| `2561ce8` | SFT + GRPO 98 | 48.6% | 1.293 | 65.16% | 15/270 |
| `2561ce8` | Counterfactual 168 | 48.5% | 1.296 | 64.34% | 9/270 |
| `2561ce8` | Scripted | 56.0% | 1.530 | 71.09% | 7/270 |

The old engine reproduced all 1,350 original outcomes. We then replayed the same schedules on build `2561ce8`. SFT had the highest average score among the learned policies. SFT plus GRPO had the most three-star raids, but the difference from SFT was only 1.11 percentage points with a paired 95% interval of −0.74 to +3.70 points. The fixed script had the best average score. The counterfactual round failed to beat that script.

The file `competition/cocsim/evidence/assigned-dev.csv` contains the aggregate results. These layouts informed development. No result in this section uses the 14 held-out bases, and none of these checkpoints contributed weights to Clashling Alpha.

## Simulator accuracy

We tested the simulator in friendly challenges against our own base. We used a private-server copy of the 18.600.7 game client. The runner logged when and where each action landed. We replayed the recorded actions in cocsim to distinguish mistakes in timing from errors in the simulator. The [side-by-side comparison](https://huggingface.co/spaces/vbharath/clashling-alpha) shows two raids on that base. The Super Yeti clip shows a separate attack with a simple troop drop.

- The runner lands units where planned: median distance from the planned point 0.03 to 0.10 tile per battle, 0.41 tile at worst. The result it records equalled the result screen in every battle checked (four, from 36% and 0 stars to 100% and 3 stars).
- Eleven test plans (not model plans) replayed in cocsim's shipped build from their executed form: the destruction differs by 7.1 points on average, stars agree in 7 of 11 battles, and the Town Hall result in 8 of 11.

**Mechanics tests.** We isolated interactions involving walls, troop paths, traps, hero abilities, defending heroes and the Clan Castle. Each discrepancy led to a change in cocsim or the emulator controls.

| What the game showed | Change | Where it stands |
| --- | --- | --- |
| A battle lasts 11,250 ticks of 16 ms after it starts (a battle with no drop ended at tick 13,125 = 1,875 of scouting + 11,250). cocsim played 10,800 ticks at 60 a second | cocsim [C] 9f45ebd: 16 ms ticks everywhere, 11,250-tick battles | in 5fbcbc8 and 2561ce8 |
| A hero whose ability button was never pressed falls without using it. cocsim fired it at the fall | cocsim [C] 1587a80: player abilities no longer start as a hero falls. One probe base: 39% → 30% (game: 30%), over 13 replayed battles the mean destruction error went from 6.69 to 6.00 points | in 5fbcbc8 and 2561ce8 |
| Defending heroes are often below top level (one defending King had 1,556 hit points). cocsim played every defender at top level | cocsim [C] d0b6331: a layout from the runner carries the defenders' levels, equipment and Clan Castle contents. Training and eval layouts carry no such record and play as before | in 5fbcbc8 and 2561ce8 |
| A sleeping Clan Castle keeps its troops in | runner: the layout gives the castle troops only when it is awake, with that, the two probes on such bases match cocsim's destruction exactly (11% and 17%) | runner |
| Under load the runner's taps land up to 96 ticks late in large batches, and a median 0.03 to 0.10 tile from the planned point | cocsim [C] 05e8901: score a plan under K jittered copies, each action delayed by the runner's measured lateness and moved within a 0.2-tile disc | cocsim branch, not in 2561ce8 |
| Wall Breakers pick other walls than cocsim's: they choose a wall by the building behind it, not the nearest wall piece | cocsim [C] 5f23229 and 527fe59: a Wall Breaker heads for the nearest building it reaches more cheaply by breaking walls than by walking round, and hits the wall piece facing that building. Walls destroyed in common with the game rose in four of five ground probes (from 2 to 12 of 16 in one) | in 5fbcbc8 and 2561ce8 |

The build our first model was trained and scored on, cocsim 5fbcbc8, holds all of these but the jitter. The build of the final training and eval, 2561ce8, is 5fbcbc8 with two more changes, to the Ruin Witch and the Air Troop Launcher, which the battles below found.

**Sixteen battles with our first menu.** The runner played 16 battles on our base with the first menu's armies. Three were plain drops, the camp troops released at four points along one edge and the heroes and siege machine between them, with no searched plan, thirteen were the first model's answers for that base, one of them played eight times (Emulator tests lists each). Replayed from their executed plans at battle seeds 0 to 2 on 5fbcbc8, they missed the game's destruction by 21.4 points on average, and every miss over 15 points was too high: three battles that ended in the game at 39%, 46% and 64% came out at 100% and 3 stars. The stars matched in 26 of 48 replays.

### Ruin Witch behavior

We tracked 190 Ruin Knights and 96 Ruin Witches in 12 raids and reserved four raids (fc16 to fc19) for verification. A Ruin Witch deals no direct damage. After a building falls, she walks to the nearest unused rubble she can reach without crossing a wall. She waits within 0.3 tiles for 4 seconds, summons one knight and waits another 4 seconds. Several witches can share rubble, but each pile yields only one knight.

The earlier engine allowed direct attacks and summoned knights without requiring movement. On one raid at seed 0, it produced 49 knights. The client produced 13 and the corrected engine produced 15. Limiting each witch to 2 knights instead of 10 cut the error to 8.4 points but killed witches about 3,000 ticks early. We corrected the engine and kept the original data tables.

**Air Troop Launcher timing.** In one of those battles the game's launcher brought its barrels' Minions at battle ticks 382, 888 and 1,382, 5fbcbc8 brought them at 1,130, 1,873 and 2,373, because when its target fell during a shot's windup it chose a new target and started the shot again. Now, once a shot's windup has begun, it fires at the place its target stood, between shots it still retargets when its target falls (a first version that held the target through the whole gap between shots sent later barrels onto rubble 126 to 397 ticks after the building fell, in three battles). The barrels now come at 383, 883 and 1,383.

Replayed from the executed plans at battle seeds 0 to 2, mean absolute error of the final destruction percentage:

| cocsim | All 16 battles | The 4 kept back (fc16 to fc19) | Stars matched, of 48 replays |
| --- | --- | --- | --- |
| 5fbcbc8, as our first model used it | 21.4 | 22.3 | 26 |
| 5fbcbc8 with the export stand-in | 8.4 | 7.9 | 24 |
| 154c608, the first engine fix | 7.4 | 6.3 | 29 |
| 2561ce8, the final build | 7.1 | 5.8 | 32 |

In review, the first engine fix (154c608) changed only battles with a Ruin Witch or an Air Troop Launcher, gave the same result for the same seed every time, ran 1.19 to 1.41 times as fast as 5fbcbc8 on these battles, and passed the simulator's 412 tests. Its 0.3-tile reach is the 90th percentile of the witch-to-rubble distances we read in the game, not a value tuned on these battles: a reach of 0.1 tiles, the median distance, would have scored better on them (7.0 and 3.7 instead of 7.4 and 6.3).

**The Dragon Rider gap.** The gate (Emulator tests) played a Dragon Rider army (G2) twice, with the same plan: the game gave 2 stars, 71% and 59%, 2561ce8 gives 1 star, 32% and 38%. Averaged over 8 slightly nudged copies of each plan, two separate runs gave 34% and 36% for the first battle and 32% and 34% for the second: 25 to 37 points low. It is not the Dragon Rider's numbers: the simulator plays it at level 6, the Town Hall 18 cap, with 5,900 hit points, and every defense, trap and defender hit on it matches the table export. We traced three places where the simulator departs from the game, and fixed none of them before the retrain:

1. **The Grand Warden in air mode does not follow the Dragon Riders.** He follows the nearest unit whose group is heavy enough, and in the simulator that is the Minion Prince's pet, the Crow, standing at the Town Hall, so his Eternal Tome shields no Dragon Rider. In the game 9 of the 12 Dragon Riders were within the Tome's 9 tiles of him. In the simulator none was.
2. **The attacking Barbarian King dies at tick 893 instead of 2,971.** The Air Sweeper's push moves the Dragon Riders 4 tiles in one tick, out of a single-target Inferno's 9-tile range, and the Inferno turns to the King.
3. **The attacking Dragon Duke dashes to the middle of the base** at tick 1,429 (the game's priority for that dash is not simulated), sets off the central Seeking Air Mines and dies at 1,587. In the game it flew to the north-east corner and lived to 3,135.

With the Tome covering every unit and the King immune to the Inferno, as diagnostic switches rather than fixes, the two battles reach 51% and 57% over the nudged copies (game 71% and 59%), and about as many Dragon Riders are alive at tick 2,500 as in the game (8.1 and 7.0 against 8). About 20 points of the first battle remain: late in the battle the simulator's Dragon Riders stay near the middle and die there, where the game's flew north.

### Air Sweeper experiment

The client pushes air troops about 0.1 tiles per tick. The table speed is 0.096. Our simulator moves them 4 tiles in one tick. We tried a gradual push on eight position variants. The two Dragon Rider averages changed from 34.2% to 32.9% and from 34.2% to 34.1%.

The change affected 20 of 27 raids. On 16 calibration raids, mean error improved from 7.34 to 7.20 points, but exact star matches fell from 74 to 66 of 128 replays. A moving wave could also catch troops beyond its normal range. We kept build 2561ce8.

## Emulator tests

We tested each army on our own base. These tables cover every completed emulator raid with an army from our search. We replayed each action sequence in the simulator with battle seeds 0 to 2. The tables report average destruction and show separate star counts when the seeds disagree. “Castle” refers to the attacker’s Clan Castle. Our defending Clan Castle always held 2 level 4 Headhunters, a level 8 Witch and 2 level 9 Ice Golems. We used the same defenders in cocsim.

**First model.** We ran 13 raids on our base before the Ruin Witch fix. We kept the original plan numbers. Plan 6 used hyb2 for eight raids. The last three included 2 Dragons, a Baby Dragon and a Balloon in the Clan Castle.

| Battle | Answer | Castle | Game | cocsim 5fbcbc8 | cocsim 2561ce8 |
| --- | --- | --- | --- | --- | --- |
| fc6 | hyb2, answer 0 | empty | 0★ 46 | 3★ 100 | 1★ 53 |
| fc7 | gro1, answer 12 | empty | 1★ 30 | 2★ 66 | 2★ 50 |
| fc8 | hyb2, answer 1 | empty | 0★ 42 | 0★ 39 | 0★ 37 |
| fc10 | gro1, answer 11 | empty | 1★ 65 | 2/1/1★ 73 | 1/1/2★ 65 |
| fc11 | hyb2, answer 6 | empty | 2★ 63 | 2★ 66 | 2★ 57 |
| fc12 | hyb2, answer 6 | empty | 2★ 56 | 2★ 72 | 2★ 63 |
| fc13 | hyb2, answer 6 | empty | 1★ 52 | 2★ 83 | 1★ 55 |
| fc14 | hyb2, answer 6 | empty | 1★ 56 | 2★ 80 | 1★ 57 |
| fc15 | hyb2, answer 6 | empty | 2★ 63 | 2★ 60 | 2★ 59 |
| fc16 | hyb2, answer 6 | troops | 2★ 62 | 2★ 69 | 2★ 69 |
| fc17 | hyb2, answer 6 | troops | 2★ 65 | 2★ 77 | 2★ 57 |
| fc18 | hyb2, answer 6 | troops | 1★ 64 | 3★ 100 | 2★ 61 |
| fc19 | gro1, answer 2 | empty | 1★ 52 | 2/3/2★ 87 | 0★ 46 |

The game gave these answers 1.23 stars and 55% on average. 5fbcbc8 put them 19.6 points too high and matched the stars in 20 of 39 replays, 2561ce8 puts them 1.0 point too high (5.8 points off on average) and matches the stars in 26 of 39. None of them reached 3 stars in the game.

**Initial army menu.** Across three raids, we deployed an army from the first menu at four points along one edge without a planner schedule.

| Battle | Loadout | Castle | Game | cocsim 5fbcbc8 | cocsim 2561ce8 |
| --- | --- | --- | --- | --- | --- |
| fc3 | gro1 | empty | 1★ 33 | 1★ 41 | 1★ 44 |
| fc5 | gro1 | an Archer and a Bowler | 1★ 32 | 1★ 38 | 1★ 37 |
| fc9 | hyb2 | empty | 1★ 39 | 3★ 100 | 2★ 60 |

Here 2561ce8 is still 12 points high on average (5fbcbc8: 25), mostly from hyb2's drop.

### Army validation

We deployed each army with an empty attacking Clan Castle. We compared the client’s destruction percentage with the simulator average over battle seeds 0 to 2. Before testing, we set a tolerance of 15 percentage points per army. G1 to G4 came from the pilot search on 154c608. G5 to G9 came from the new menu.

| Army | Camp troops, siege machine | In the menu | Battle | Game | cocsim 2561ce8 | Sim − game |
| --- | --- | --- | --- | --- | --- | --- |
| G1 | 19 Yeti, Valkyrie, Wall Breaker, Wall Wrecker | no | fc21 | 1★ 31 | 1★ 29 | −2 |
| | | | fc22 | 1★ 40 | 1★ 32 | −8 |
| G2 | 14 Dragon Rider, Minion, Stone Slammer | no | fc23 | 2★ 71 | 1★ 32 | −39 |
| | | | fc24 | 2★ 59 | 1★ 38 | −21 |
| G3 | 11 Dragon Rider, 3 Super Hog Rider, 2 Super Valkyrie, Archer, Wall Wrecker | no | fc25 | 2★ 54 | 2★ 50 | −4 |
| | | | fc26 | 1★ 49 | 1★ 46 | −3 |
| G4 | 8 Super Witch, 6 Hog Rider, Wall Breaker, Wall Wrecker | no | fc27 | 1★ 39 | 1★ 37 | −2 |
| | | | fc28 | 2★ 52 | 1★ 32 | −20 |
| G5 | 10 Super Yeti, Wall Breaker, Wall Wrecker | gro2, taught as `yeti` | fc29 | 2★ 56 | 1★ 44 | −12 |
| | | | fc30 | 2★ 56 | 1★ 44 | −12 |
| G6 | 19 Balloon, 8 Rocket Balloon, 6 Dragon Rider, Super Dragon, Minion, Air Troop Launcher | air1, taught as `loondr` | fc32 (an Ice Hound for the Super Dragon) | 2★ 50 | 1★ 45 | −5 |
| | | | fc33 | 1★ 46 | 1★ 49 | +3 |
| | | | fc34 | 2★ 54 | 1★ 49 | −5 |
| G7 | 6 Electro Titan, 4 Lava Hound, Electro Dragon, Baby Dragon, Wall Wrecker | hyb1, not taught | fc37 | 2★ 52 | 2★ 75 | +23 |
| | | | fc38 | 1★ 47 | 2★ 74 | +27 |
| G8 | 10 Baby Dragon, 5 Electro Dragon, 2 Ice Hound, Inferno Dragon, Balloon, Minion, Troop Launcher | air2, not taught | fc39 | 1★ 45 | 2★ 59 | +14 |
| | | | fc41 | 1★ 49 | 2★ 65 | +16 |
| G9 | 14 Dragon Rider, Minion, Air Troop Launcher | air3, listed as `drider`, dropped from training | fc35 | 2★ 55 | 1★ 63 | +8 |
| | | | fc36 | 1★ 40 | 1★ 69 | +29 |

Across 19 raids, the simulator underestimated destruction by 0.7 percentage points on average. Mean absolute error was 13.3 points. It awarded one fewer star in 8 raids and one extra star in 3. G2, G7 and G9 missed the tolerance. G8 landed exactly on the limit.

**Test order.** We tested G1 to G5 before choosing the training menu. We completed the later tests during and after demonstration generation. This matters because the G9 result changed which plans we kept.

**Exceptions.** We excluded fc20 after a troop bar error deployed only 1 of 19 Yetis. One G8 attempt returned no result. We retained fc32 in the G6 validation average even though an Ice Hound replaced the Super Dragon. We exclude it from the direct comparison with Clashling Alpha’s army.

### Super Yeti comparison

A simple deployment of G5 earned 2 stars and 56% destruction twice. Before testing the planner, we set a target of more than 2 stars or 2 stars with at least 66% destruction. Fewer than 2 stars or less than 46% destruction counted as a worse outcome. We ran the planner’s attack twice with an empty Clan Castle.

| Battle | What was played | Game | Town Hall | cocsim 2561ce8, battle seeds 0, 1, 2 | Sim − game |
| --- | --- | --- | --- | --- | --- |
| fc42 | the teacher's plan | 1★ 62 | standing | 3★ 100, 1★ 81, 3★ 100 | +32 |
| fc43 | the teacher's plan | 1★ 58 | standing | 3★ 100, 2★ 97, 1★ 82 | +35 |
| fc29, fc30 (G5) | plain drop of the same army | 2★ 56, 2★ 56 | destroyed both times | 1★ 44 in each | −12 |

The planner averaged 60% destruction but missed the Town Hall in both attacks. It earned 1 star each time. The simulator overestimated destruction by 32 and 35 points. We had planned to report any regression before training, but both raids finished after training began.

**Clashling Alpha.** Before the test, we set a target of 2.0 stars on average across two runs with an empty Clan Castle. We compared the model’s plan at temperature 0.05 with a simple deployment of the same army. The model chose `loondr`. The client executed all 28 actions in both runs. In fc46, two deployments used 7 and 5 troops instead of 6 each. After an earlier crash, we limited each deployment wave to 24 units for both runs.

| Battle | What was played | Game | Town Hall | cocsim 2561ce8 | Sim − game |
| --- | --- | --- | --- | --- | --- |
| fc46 | Clashling Alpha's answer | 2★ 50 | destroyed | 1★ 46 | −4 |
| fc47 | Clashling Alpha's answer | 1★ 48 | destroyed | 1★ 39 | −9 |
| fc33, fc34 (G6) | plain drop of the same army | 1★ 46, 2★ 54 | destroyed both times | 1★ 49, 1★ 49 | +3, −5 |

Clashling Alpha averaged 1.5 stars and 49% destruction in runs of 107 and 75 seconds. The simple deployment averaged 1.5 stars and 50% in fc33 and fc34. We excluded fc32 from this comparison because the army differed.

The model scheduled 24 actions at tick 0. The client spread most troop deployments across ticks 0 to 18. A retry delayed two units until ticks 90 to 120. The siege machine and eight spells followed about 2 to 3 seconds after the first drop. All four hero abilities triggered on time. The simulator underestimated destruction by 4 and 9 points when we replayed the actual inputs.

## Changes to the original plan

We chose the training menu after rescoring the first model, reviewing 16 calibration raids and testing G1 to G5. We tested G6 to G9 afterward. The final demonstration selection excluded Dragon Riders.

- **Simulator version.** Build 5fbcbc8 overestimated every army on the first menu. We used 2561ce8 for the new army search, training demonstrations, model selection and final evaluation. No Ruin Witch army made the new menu.
- **Dragon Rider exception.** We initially overrode our validation rule because G2 earned 2 stars twice while the simulator underestimated destruction by 30 points. We kept a variant with an Air Troop Launcher and Archer Queen in place of the Stone Slammer and Barbarian King. That variant, G9, earned 2 stars at 55% and 1 star at 40%. The simulator predicted 1 star at 63% and 1 star at 69%. Its 18.5-point overestimate contradicted our reason for keeping it. The agent running the experiment reapplied the original rule and repeated selection without `drider`. It remained on the menu, but Clashling Alpha never chose it on the 15 development bases. We also added `loondr` before testing it. It later passed as G6.
- **Clan Castle capacity.** The initial army search included Clan Castle troops and spells. We tested each army without them in the emulator, so we excluded them from the fixr1-gated menu and the training examples. The planner reported 55 unused troop spaces and 4 unused spell spaces. The defending Clan Castle held troops in every emulator raid and simulator replay.
- **Army coverage.** Our budget allowed three menu options. We named gro2 `yeti`, air3 `drider` and air1 `loondr`. We excluded `drider` from the training examples after validation. We tested gro2 in G5. The gro1 variant replaced the Royal Champion with the Dragon Duke and scored 3.2 more composite points, but we did not test it in the emulator. Training also excluded hyb1, hyb2 and air2.
- **Starting model.** We trained a new adapter from Inkling-2-Mini because the first adapter had learned the three Ruin Witch armies. We ran one SFT epoch on 4 H200s and skipped expert iteration.
- **Model selection rule.** Before seeing the new results, we set two conditions for replacing the first model. The new model had to match or exceed its average reward across 15 development bases and produce at most 2 fewer legal plans. We used sampling seed 0, think mode, temperature 0.05, battle seeds 0 to 2 and build 2561ce8. We rescored the first model’s plans and measured 180.5 out of 400 with 9 legal plans. Base Inkling scored 122.7. Clashling Alpha met both conditions with 216.8 and 15 legal plans. The paired difference was +36.3 [-4.7, +79.5]. The interval includes zero, and the models used different army menus. We cannot conclude that Clashling Alpha plans better. We used 2561ce8 for the final evaluation.
- **Sampling temperature.** We defined the switch criteria before measuring 1.0. It missed both development targets, so we kept 0.05.
- **Planner check.** We began GPU training before we had the two Super Yeti results. Our original plan called for the opposite order.
- **Second army search.** We removed the 30 troop lists from the earlier simulator and reduced the final round from 140 training bases to 40.

## Early experiments

Our first prototype averaged about 6 of 400 points on the development set. In that version the model wrote its own army as well as the plan, the prompt showed one fixed example (a Dragon army, Rage spells and the Barbarian King with one piece of equipment, dropped at spots 55 to 57), answers were cut at 3,072 tokens, and any rule violation scored 0.

We sampled 8 plans per model on each of 15 development bases. Mean rewards were 4.58 for Base Inkling, 6.16 after the first expert round and 9.88 for the SFT warm start. The planner averaged about 390. We identified three causes.

1. **Prompt imitation.** Of the base model's 99 answers with an army, 98 brought Rage, 91 brought exactly one hero, 64 brought no pet and 64 used spot 55, 56 or 57. The teacher's own plans, cut to that shape, fall from 388.5 to 38.4.
2. **Strict scoring.** Of Base Inkling’s 120 plans, 21 hit the token limit and 79 broke an army or action rule. We counted 34 violations of the 352 troop capacity and 24 violations of the 11 spell capacity. All invalid plans scored 0. The 20 legal plans averaged 27.5. The SFT warm start produced only 6 legal plans (5%), but they averaged 197.6.
3. **Round 1 started from the base model.** The first expert round was launched in the same minute as the warm-start fine-tune, so it sampled the base model. The 276 answers it kept averaged 43.8, and none reached 200.

We verified all 120 scores locally. Layout transformations changed scores by 3 to 6 points. Two format rules for hero modes and action order affected mean reward by 2.39 to 4.00 points.

We switched to a menu of armies, increased the token budget to 8,192 and tracked corrections alongside the strict score. We also changed expert iteration to start from the SFT model and keep only legal plans. Neither the first model nor Clashling Alpha used expert iteration for its final training run.

## Reproduction steps

To check the reported averages and confidence intervals, run `python competition/cocsim/evidence/verify.py`. It uses 84 anonymized score rows from the original evaluation logs. This verifies the arithmetic. It does not call the model or replay a raid.

To check the training labels on CPU, download the `vbharath/clashbench-th18` dataset into `DATASET_DIR`. From the repository root run

```bash
python competition/cocsim/generation/rebuild.py DATASET_DIR
```

This command discards the assistant responses, keeps the original prompts and rebuilds all 1,736 answers from 219 teacher records and the army menu. It checks the exact output bytes against the training hash. It does not recreate the scout prompts or run a battle.

For fresh model inference and battle scoring, use one H200 with the Halo 1.3.1 Hopper image. The scorer needs the Supercell 18.600.7 client table export at `competition/cocsim/data/coc-18.600.7-th18.json` with SHA-256 `c356e255d2b696136ddee8f2d877ae6b31620047ab6f4eaf433d33e35c756f3d`. We exclude the export from the release. Without it the command stops before loading a model.

```bash
python -m competition.cocsim.reproduce --adapter vbharath/clashling-alpha --adapter-revision ea33d59a89f312e61f3ec161243bcaae5f0ada26
```

The launcher runs base Inkling at temperature 1.0 and Clashling Alpha at 0.05. Each run uses the same menu, 14 bases, three sampling seeds and three battle seeds. It writes both score files and the paired comparison to a new temporary folder. We have no timing for this combined command. Batch size 16 exceeded the memory of an 80 GB H100 in our earlier tests.

Modal training commands appear in the docstring for `competition/cocsim/modal_runs.py`.

1. The Rust planner in `competition/cocsim/sim/src/plan` includes the search and refinement routines. The original orchestration scripts for the tournament, teacher pass and selection without `drider` remain outside this release. The dataset supplies the selected teacher records.
2. SFT rows: `python -m competition.cocsim.sft rows TEACHER --menu MENU --out ROWS --symmetries 0 1 2 3 4 5 6 7`.
3. SFT. Clashling Alpha builds its rows with `modal run --detach competition/cocsim/modal_runs.py::rows --teacher TEACHER --menu MENU --out ROWS --symmetries "0 1 2 3 4 5 6 7"`, where TEACHER is the teacher pass's records selected again without `drider` (219 records) and MENU is fixr1-gated, and trains from the release with `modal run --detach competition/cocsim/modal_runs.py::sft --work WORK --rows ROWS --menu MENU --epochs 1 --train-gpus 4 --split '' --dev-answers 0`, which trains and merges. Our first model: `modal run --detach competition/cocsim/modal_runs.py::conduct --folder FOLDER --wait FOLDER/DONE --symmetries '0 1 2 3 4 5 6 7' --epochs 1 --train-gpus 4`, which builds the rows, trains and merges.
4. Expert rounds (`modal_runs.py::expert`) trained neither model, so the chain ends at step 3.
5. The release uses checkpoint-107 of Clashling Alpha's run (adapter sha256 50e8d3a25ef2), with the model ID `vbharath/clashling-alpha`.

The dataset ID is `vbharath/clashbench-th18`. The full training rows support SFT without the client export. Scout generation and battle scoring require the export.

## Third-party resources

| What | Version | Use |
| --- | --- | --- |
| thinkingmachines/Inkling-2-Mini | commit fcd43a4241eb71e9f56f5f4d4bb125438cc613d9 | the base model |
| Halo | 1.3.1, competition branch at b9da225f, images `hopper-1.3.1` and `vllm-0.34.0rc1.dev1133-1.3.1` | training, merging, sampling |
| goofygoblins.gg layouts | fetched by December 12, 2026 (the newest was published on December 11) | train, dev, heldout and shift bases |
| Clash of Clans client data tables (Supercell) | game version 18.600.7, not redistributed | every number in cocsim |
| Rust | 1.88.0 | building cocsim |

## Platforms used

### Modal

We ran army search, demonstration generation and scoring on CPUs. We used Halo’s Hopper image for training and evaluation and its vLLM image for expert iteration. Only some evaluation logs identify the GPU directly.

| Experiment | Resources | Recorded usage |
| --- | --- | --- |
| Initial SFT, merge and development check | One H200, 2,776 examples | 2 h 46 min, $15.23 |
| Initial expert round | One B200 and one H200 | 69 min, $7.74 |
| First army search and demonstrations | Modal CPUs | $49.71 for 37 min of search and $13.72 for demonstrations |
| First menu model | H200 | 2.95 H200-hours |
| Clashling Alpha search | Modal CPUs | 19 min, $20.48 |
| Clashling Alpha demonstrations | Modal CPUs | 26 min, $8.67 plus $0.13 for a trial |
| Clashling Alpha training and merge | Four H200s | 1,299 s of training, about 1.8 H200-hours with the merge |
| Model selection and two test runs | One H200 per run | No final GPU bill |

These figures cover part of the project. We did not calculate total costs.

### Other platforms

- **OpenRouter.** We tested base Inkling on an earlier interface that allowed the model to assemble any army. OpenRouter reported $0.01359 for first responses and $0.02260 for 55 responses with validation feedback. Six earlier calls in a separate simulator cost $0.00578. These runs did not train Clashling Alpha.
- **White Circle Halo.** We used Halo for SFT, the streaming LoRA merge and model loading during evaluation. Neither Clashling Alpha nor our first model used offline GRPO.
- **Hugging Face.** We used the original Inkling weights. The release includes the adapter `vbharath/clashling-alpha`, the training data `vbharath/clashbench-th18` and the Clashling Alpha Space.

## Limitations

- **One calibration base.** We used one layout for every emulator check. Build 2561ce8 runs 11,250 ticks and no longer triggers unused abilities when a hero falls. The simulator missed destruction by 5.8 points on average for the first model and 13.3 points across 19 simple deployments. It overestimated both planner attacks and underestimated both Clashling Alpha attacks.
- **Air and hybrid armies.** The simulator underestimated G2 by 30 points and overestimated G9 by 18.5, G7 by 25 and G8 by 15. The current build still has gaps in hero behavior and air troop movement.
- On the test bases, Clashling Alpha gained points by following the rules more often. After simulator corrections, Base Inkling averaged 176.0 points out of 400 and 1.159 stars. Clashling Alpha averaged 171.5 points and 1.119 stars. The adjusted score difference was -0.011 with a 95% interval of [-0.104, +0.073]. We did not evaluate Clashling Alpha on the shift or real sets.
- Clashling Alpha averaged 36.3 more points out of 400 than our first model on 15 development bases. The 95% interval of [-4.7, +79.5] includes zero, and the models used different menus.
- At temperature 0.05, Clashling Alpha used the same opening in 14 of 15 development plans and 38 of 42 test plans. It deployed every unit at one spot and cast every spell at tick 0. All but one of these plans targeted a single spell location. The planner demonstrations used several locations and times. Temperature 1.0 increased variety but reduced the average development score from 216.8 to 179.9. Only 21 of 45 plans followed every rule.
- On our base the teacher's searched plan for `yeti` scored 1 star in both real plays, against 2 stars in both for the plain drop of the same army, while the simulator gave the plan 3 stars in 3 of its 6 replays.
- Every base uses the same army menu. Training examples cover `yeti` and `loondr`. The model can also choose `drider`, but no training example demonstrates it.
- The simulator includes traps and hidden buildings that the model cannot see during scouting.
- **Emulator evidence.** We used emulator raids to check the simulator and select training armies. The benchmark scores come from simulation. Clashling Alpha averaged 1.5 stars in two emulator raids, below our 2.0-star target.
- Only two of the seven candidate armies appear in training. Both use an empty attacking Clan Castle. We excluded Dragon Rider plans after the simulator overestimated their destruction.
- **Earlier model.** We chose the first adapter’s temperature after seeing seed 0 test results at 1.0. The 84 think-mode plans all fit the token limit, but no seed 0 plan-mode answer followed every rule. The first adapter’s performance also depended on an earlier simulator that overestimated Ruin Witch attacks.
