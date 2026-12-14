# libcocsim.so

The eval plays every battle through this compiled build of cocsim, because the public Halo image has no Rust
toolchain. `evaluate.py` and `grpo.py` load it from this folder by default; `--cocsim` points them at another build.
`scorer.py` calls its `cocsim_play` export through ctypes.

- Build: cocsim commit `2561ce899a2dd92322b92515f2688fd60bd21301` (ABI 1, version 0.1.0): the final-trial engine
  (5fbcbc8) with two fixes measured on real battles. A Ruin Witch deals no damage: once a non-wall building falls it
  walks to the nearest rubble it can reach, stands at its edge for 4 s and raises one Ruin Knight from it (5fbcbc8
  raised about three times the game's knights and let the witch attack). The Air Troop Launcher commits its shot, so
  its barrels land at the game's times. Built by `cargo build --release --locked --lib --bins; strip --strip-debug
  libcocsim.so` on manylinux2014 (glibc 2.17) with rustc 1.88.0. It needs glibc symbols up to
  2.16 and `libgcc_s.so.1`, so it loads on x86-64 Linux with glibc 2.17 or later.
- Clock: the build runs 16 ms a tick, 62.5 ticks a second, and a battle of 11,250 ticks (180 s). `plan.py`'s
  `TICK_MS`, `TICKS_PER_SECOND` and `BATTLE_TICKS` hold the same values, and the prompt states them.
- The Rust source in `../sim/src`, C header in `../sim/include` and the two Cargo files match the
  `engine_sha256` in the build record for `2561ce899a2dd92322b92515f2688fd60bd21301`. This checks
  the engine inputs. Rebuilding the binary also depends on the toolchain, target and build environment.
- Files: `SHA256SUMS` holds the checksums of the library and of its build record. `libcocsim.build.json` is that
  record as the build wrote it: commit, engine sha256, the sha256 of the library and of the build's binaries, rustc
  and the glibc versions the library needs. It records no battle checks.

The cocsim environment also plays the prompt's example plan on the suite's first base when it starts. A build that
cannot read the table export or the layouts stops the run there, before any answer is scored.

Run these checks from the repository root. The second digest should match `engine_sha256` in
`competition/cocsim/lib/libcocsim.build.json`.

```bash
(cd competition/cocsim/lib && shasum -a 256 -c SHA256SUMS)
(
  cd competition/cocsim/sim || exit 1
  git ls-files -z src include Cargo.toml Cargo.lock build.rs .cargo rust-toolchain rust-toolchain.toml |
    LC_ALL=C sort -z | xargs -0 shasum -a 256 | shasum -a 256
)
```

To build the engine from the repository root on Linux x86-64 with Rust 1.88.0, set the embedded
engine revision and build the library and command-line programs. Running battles requires the client
data export described in [the simulator guide](../README.md).

```bash
cd competition/cocsim/sim || exit 1
COCSIM_COMMIT=2561ce899a2dd92322b92515f2688fd60bd21301 cargo build --release --locked --lib --bins
strip --strip-debug target/release/libcocsim.so
```
