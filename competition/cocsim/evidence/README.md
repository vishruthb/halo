# Check the reported scores offline

From the checkout root, run

```sh
python competition/cocsim/evidence/verify.py
```

This standard-library check recomputes the means and paired intervals from saved scores. It requires no credentials, model, game data or GPU. It cannot verify the simulator verdicts, the model outputs or how the answers were graded. For a new evaluation, see [the reproduction instructions](../../SUBMISSION.md#reproduction).

The 84 rows cover base Inkling-2-Mini at temperature 1.0 and checkpoint 107 at 0.05 on the same 14 bases. The comparison includes the change in decoding. Each `row` is an anonymous base index. Each `seed` is a sampling seed (0, 1 or 2). Outcomes average the three battle seeds 0, 1 and 2. The file contains no prompts, plans, layouts or base names.

- `stars`, `percent` and `three_stars` give mean stars, destruction percentage and the fraction of three-star battles.
- `score` is the clamped score from playing the usable actions, (100 × stars + percent) / 400. Unplayable answers receive zero.
- `legal` is 1 for a rule-clean plan and 0 otherwise. The strict score is `score × legal`.

The script checks the CSV digest, coverage and scoring identities. As in [compare.py](../compare.py) and [evaluate.py](../evaluate.py), it averages paired differences across sampling seeds within each base, then resamples 14 whole bases with replacement 10,000 times using random seed 0. The interval endpoints are sorted draws 251 and 9,750, counting from one. Only the Python standard library is needed here because the script works directly from the saved numbers.

## Source logs

The CSV contains numeric fields from the two final evaluation logs. Their SHA-256 digests identify the source files for anyone with access to the originals.

| Model | Source log | SHA-256 |
| --- | --- | --- |
| Base | `heldout-base-t1/base.json` | `eab7e677ee8178cc1a94c7d2378fc35bfcd0a627f73a1c93013796768fd844ad` |
| Checkpoint 107 | `heldout-t005/trained.json` | `976db0215e60804241ea61e8cda08301d166d1ff4518b06e75126dc45bc6d0ec` |

## Separate deployment study

[Assigned-army results](assigned-dev.csv) report a development experiment on 15 layouts, six armies and three battle seeds. Each row summarizes 270 simulated battles. The two builds replayed the same 90 plans per policy. The earlier build reproduced all 1,350 original results before we used the corrected engine. The `average_score` column is the fraction of the maximum reward. The `three_stars` column counts complete raids.

These aggregates describe a separate experiment with different checkpoints and actions. They never enter the primary evaluation or the score verification script.
