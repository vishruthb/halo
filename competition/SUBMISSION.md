# Clashling Alpha teaches Inkling to plan and execute raids in Clash of Clans

## Track

- Track: `ft-inkling` on `thinkingmachines/Inkling-2-Mini`
- Team lead: @vishruthb
- Team: [@vishruthb](https://github.com/vishruthb) and [@0x3ddie](https://github.com/0x3ddie)
- Best-use tracks: `modal` and `openrouter`
- Public fork branch: `submission`
- [Research writeup](https://huggingface.co/spaces/vbharath/clashling-alpha) and [X post](https://x.com/ayocheddie/status/2132384934161715329)

## What changed and why

Inkling reads a Town Hall 18 scout report, chooses one of three armies and schedules the raid before battle. It decides where and when to deploy troops, use hero abilities, send in siege machines and cast spells. Our simulator executes the plan without further input. We measured how often the model followed the rules and how much damage its army did.

Clashling Alpha is **checkpoint 107**. We started from the original Inkling-2-Mini weights. We ran one epoch of [Halo LoRA SFT](cocsim/recipes/sft-inkling2-mini.yaml) on 1,701 examples. Halo reserved 35 of the 1,736 examples from 139 layouts for loss checks. Search in [cocsim](cocsim/README.md) produced plans for two of the three armies on the `fixr1-gated` menu. We rotated and mirrored the examples. This adapter received no GRPO. Modal hosted search, training and evaluation. OpenRouter served earlier development baselines.

## Result and limits

On 14 held-out bases with sampling seeds 0, 1 and 2, the **strict score rose from 9.3% to 41.4%**. The paired gain was 32.0 percentage points with a 95% bootstrap interval of +24.8 to +39.0 points across bases. Each plan earned (100 × stars + destruction percentage) / 400, averaged over battle seeds 0, 1 and 2. Any rule violation scored zero.

The comparison used temperature 1.0 for Base Inkling and 0.05 for the adapter, so it cannot isolate training from decoding. Base Inkling wrote 10 legal plans in 42 attempts. Clashling Alpha wrote 41. When the simulator played the usable parts of invalid plans, Base Inkling scored 44.0% and the adapter scored 42.9%. We found no evidence of stronger attacks under that scoring rule.

We used Goofy Goblins layouts and cocsim build `2561ce8`, calibrated against gameplay on one layout. These results measure simulator performance. The Rust source matches the build record. Clashling Alpha used the same opening in 38 of 42 plans, so we found little evidence of long-horizon planning.

## Reproduction

Check the [84 saved scores](cocsim/evidence/README.md) on CPU with `python competition/cocsim/evidence/verify.py`. Fresh scoring needs one H200 and the separate 18.600.7 client tables. We exclude these tables.

```bash
python -m competition.cocsim.reproduce --adapter vbharath/clashling-alpha --adapter-revision ea33d59a89f312e61f3ec161243bcaae5f0ada26
```

## Acknowledgment

@vishruthb read and accepted the rules on 2026-12-06. @0x3ddie did so on 2026-12-10.
