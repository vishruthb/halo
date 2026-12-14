import hashlib
import json
import shutil
import tempfile
import unittest
from pathlib import Path

from .transfer import (
    IMPORTED,
    MANIFEST,
    PARTIAL,
    export_chain,
    import_chain,
    imported_links,
    is_release,
    merge_partial,
    require_partial,
    verify_export,
)

RELEASE, REVISION = "org/model", "abc123"
SHARD = "model-00001-of-00001.safetensors"
HARNESS = {"git_sha": "f00", "dirty": False}
# A checkpoint's resume files: a single process's, and each rank's under torchrun.
RESUME_FILES = ("optimizer.pt", "scheduler.pt", "rng_state.pth", "optimizer_shard_00000.pt", "optimizer_meta.pt")
RESUME_FILES += ("rng_state_1.pth", "prefetch_pending-0-of-4.pt")


def snapshot_of(root):
    """A Hub cache's snapshot of the release under ``root``, its one shard written."""
    snapshot = root / "hf" / "models--org--model" / "snapshots" / REVISION
    snapshot.mkdir(parents=True)
    (snapshot / SHARD).write_bytes(b"release")
    return snapshot


def merger(snapshot):
    """A stand-in for Halo's streaming merge: the shard it writes hashes the base's shard with the adapter, so it equals
    the source's only when the adapter sits on the same base."""

    def merge(adapter, output, revision):
        base = json.loads((Path(adapter) / "adapter_config.json").read_text())["base_model_name_or_path"]
        if (base == RELEASE) != (revision == REVISION):
            raise AssertionError(f"merge of {adapter} on {base} at revision {revision}")
        folder = snapshot if base == RELEASE else Path(base)
        weights = (folder / SHARD).read_bytes() + (Path(adapter) / "adapter_model.safetensors").read_bytes()
        Path(output).mkdir(parents=True)
        (Path(output) / SHARD).write_text(hashlib.sha256(weights).hexdigest())

    return merge


def trained(run, base, weights, merge, *, revision=None, step=4):
    """``run``'s fine-tune of ``base`` (an adapter with resume files, its recipe) and its merged model."""
    adapter = run / "train" / f"checkpoint-{step}"
    adapter.mkdir(parents=True)
    config = {"base_model_name_or_path": str(base), "revision": revision, "r": 16}
    (adapter / "adapter_config.json").write_text(json.dumps(config))
    (adapter / "adapter_model.safetensors").write_bytes(weights)
    (adapter / "tokenizer.json").write_text("{}")
    (adapter / "trainer_state.json").write_text(json.dumps({"global_step": step, "max_steps": step}))
    for name in RESUME_FILES:
        (adapter / name).write_bytes(b"resume")
    (run / "recipe.yaml").write_text(f"learning_rate: 1.0e-04  # {run.name}\n")
    merge(adapter, run / "merged", REVISION if str(base) == RELEASE else None)
    return run / "merged"


class TransferTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root)
        self.snapshot = snapshot_of(self.root / "source")
        merge = merger(self.snapshot)
        cocsim = self.root / "source" / "cocsim"
        self.warm = trained(cocsim / "warm-start", RELEASE, b"warm", merge, revision=REVISION)
        (cocsim / "warm-start" / "vllm").mkdir()
        (cocsim / "warm-start" / "vllm" / "dev-score.json").write_text(json.dumps({"summary": {"score": 0.02}}))
        self.round1 = trained(cocsim / "expert" / "round-1", self.warm, b"r1", merge, step=2)
        self.round2 = trained(cocsim / "expert" / "round-2", self.round1, b"r2", merge, step=3)
        (cocsim / "expert" / "round-2" / "dev-score.json").write_text(json.dumps({"summary": {"score": 0.03}}))
        (cocsim / "expert" / "round-2" / "dev-score-8f5277f.json").write_text(json.dumps({"summary": {"score": 0.04}}))

    def export(self, model, out=None):
        out = out or self.root / "source" / "exports" / "run"
        return out, export_chain(model, out, release=RELEASE, revision=REVISION, harness=HARNESS)

    def received(self, out, workspace="other"):
        """The export copied onto another workspace, which caches its own copy of the release, with the workspaces the
        export came from out of reach: the import reads only what was copied."""
        other = self.root / workspace
        snapshot = snapshot_of(other)
        shutil.copytree(out, other / "imports" / out.name)
        for gone in self.root.iterdir():
            if gone != other and not gone.name.startswith("away-"):
                gone.rename(gone.with_name(f"away-{gone.name}"))
        return other / "imports" / out.name, snapshot

    def test_a_round_exports_each_adapter_back_to_the_release_with_its_recipe(self):
        out, manifest = self.export(self.round2)
        chain = manifest["chain"]
        self.assertEqual([link["folder"] for link in chain], ["1-warm-start", "2-round-1", "3-round-2"])
        self.assertEqual([link["trained_on"] for link in chain], [RELEASE, str(self.warm), str(self.round1)])
        self.assertEqual([link["round"] for link in chain], [None, 1, 2])
        self.assertEqual(manifest["round"], 2)
        self.assertEqual(
            manifest["dev"], {"dev-score-8f5277f.json": {"score": 0.04}, "dev-score.json": {"score": 0.03}}
        )
        self.assertEqual(manifest["harness"], HARNESS)
        self.assertEqual(manifest["release"], {"model": RELEASE, "revision": REVISION})
        for link in chain:
            want = ["adapter_config.json", "adapter_model.safetensors", "recipe.yaml", "tokenizer.json"]
            self.assertEqual(sorted(link["files"]), [*want, "trainer_state.json"])
            self.assertEqual(sorted(p.name for p in (out / link["folder"]).iterdir()), sorted(link["files"]))
            merged = Path(link["merged"]["path"])
            self.assertEqual(
                link["merged"]["shards"], {SHARD: hashlib.sha256((merged / SHARD).read_bytes()).hexdigest()}
            )
        self.assertEqual(json.loads((out / MANIFEST).read_text()), manifest)
        with self.assertRaisesRegex(FileExistsError, "export into a new folder"):
            self.export(self.round2)
        (out / MANIFEST).unlink()
        with self.assertRaisesRegex(FileExistsError, "stopped part-way: remove it"):
            self.export(self.round2)

    def test_a_fine_tune_exports_its_one_adapter_and_its_vllm_dev_score(self):
        out, manifest = self.export(self.warm)
        self.assertEqual([link["folder"] for link in manifest["chain"]], ["1-warm-start"])
        self.assertEqual((manifest["round"], manifest["dev"]), (None, {"vllm/dev-score.json": {"score": 0.02}}))
        # A refused merge of the one link leaves nothing a run could load as the import.
        folder, snapshot = self.received(out)
        (snapshot / SHARD).write_bytes(b"another release")
        with self.assertRaisesRegex(ValueError, r"link 1 \(1-warm-start\) merged to shards"):
            import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=merger(snapshot))
        self.assertFalse((folder / "merged").exists())

    def test_an_import_merges_the_chain_again_into_the_source_shards(self):
        out, manifest = self.export(self.round2)
        source = (self.round2 / SHARD).read_bytes()
        folder, snapshot = self.received(out)
        merged = import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=merger(snapshot))
        self.assertEqual(merged, folder / "merged")
        self.assertEqual((merged / SHARD).read_bytes(), source)
        self.assertEqual(
            sorted(p.name for p in folder.iterdir()),
            sorted([MANIFEST, IMPORTED, "merged", *(x["folder"] for x in manifest["chain"])]),
        )
        verify_export(folder, release=RELEASE, revision=REVISION)

        def merge_again(*_):
            raise AssertionError("an import already merged is not merged again")

        self.assertEqual(
            import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=merge_again), merged
        )

    def test_an_import_stopped_part_way_is_merged_again_from_the_release(self):
        out, _ = self.export(self.round2)
        source = (self.round2 / SHARD).read_bytes()
        folder, snapshot = self.received(out)
        merge, calls = merger(snapshot), []

        def stopped(adapter, output, revision):
            """The last merge publishes its shards, then stops before the rest of its files."""
            calls.append(Path(adapter).name)
            merge(adapter, output, revision)
            if Path(adapter).name == "3-round-2":
                raise OSError("stopped")

        with self.assertRaisesRegex(OSError, "stopped"):
            import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=stopped)
        self.assertFalse((folder / IMPORTED).exists() or (folder / "merged").exists())
        calls.clear()

        def counted(adapter, output, revision):
            calls.append(Path(adapter).name)
            merge(adapter, output, revision)

        merged = import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=counted)
        self.assertEqual(calls, ["1-warm-start", "2-round-1", "3-round-2"])
        self.assertEqual((merged / SHARD).read_bytes(), source)
        self.assertFalse((folder / "work").exists())

    def test_a_model_trained_on_an_import_exports_the_imports_adapters_first(self):
        out, first = self.export(self.round2)
        folder, snapshot = self.received(out)
        imported = import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=merger(snapshot))
        model = trained(
            self.root / "other" / "cocsim" / "expert" / "round-3", imported, b"r3", merger(snapshot), step=5
        )
        marker = (folder / IMPORTED).read_text()
        (folder / IMPORTED).unlink()
        with self.assertRaisesRegex(ValueError, "holds no finished import"):
            self.export(model, self.root / "other" / "exports" / "unfinished")
        (folder / IMPORTED).write_text(json.dumps({"shards": {SHARD: "0" * 64}}))
        with self.assertRaisesRegex(ValueError, "is an import of another manifest"):
            self.export(model, self.root / "other" / "exports" / "another")
        (folder / IMPORTED).write_text(marker)
        back, manifest = self.export(model, self.root / "other" / "exports" / "expert-round-3")
        chain = manifest["chain"]
        self.assertEqual([link["folder"] for link in chain], ["1-warm-start", "2-round-1", "3-round-2", "4-round-3"])
        self.assertEqual([link["round"] for link in chain], [None, 1, 2, 3])
        self.assertEqual(chain[-1]["trained_on"], str(imported))
        kept = ("trained_on", "files", "merged")
        self.assertEqual(
            [{k: x[k] for k in kept} for x in chain[:3]], [{k: x[k] for k in kept} for x in first["chain"]]
        )
        source = (model / SHARD).read_bytes()
        again, snapshot = self.received(back, "third")
        merged = import_chain(again, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=merger(snapshot))
        self.assertEqual((merged / SHARD).read_bytes(), source)

    def test_an_altered_file_another_release_or_other_base_weights_are_refused(self):
        out, _ = self.export(self.round2)
        folder, snapshot = self.received(out)
        with self.assertRaisesRegex(ValueError, "was trained on"):
            import_chain(folder, release=RELEASE, revision="other", snapshot=snapshot, merge=merger(snapshot))
        (snapshot / SHARD).write_bytes(b"another release")
        with self.assertRaisesRegex(ValueError, r"link 1 \(1-warm-start\) merged to shards"):
            import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=merger(snapshot))
        (folder / "2-round-1" / "adapter_model.safetensors").write_bytes(b"r1, altered")
        with self.assertRaisesRegex(ValueError, "is not the file exported"):
            verify_export(folder, release=RELEASE, revision=REVISION)

    def test_a_run_stopped_short_merges_only_as_partial_and_its_exports_say_so(self):
        merge = merger(self.snapshot)
        run = self.root / "source" / "cocsim" / "expert-c" / "round-1"
        trained(run, self.warm, b"c1", merge, step=3)
        shutil.rmtree(run / "merged")
        stopped = run / "train" / "checkpoint-3"
        (stopped / "trainer_state.json").write_text(json.dumps({"global_step": 3, "max_steps": 8}))
        (run / "dev-score.json").write_text(json.dumps({"summary": {"score": 0.05}}))
        kept = run / "adapter-step3"
        record = {"adapter": str(kept), "checkpoint": str(stopped), "step": 3, "max_steps": 8}
        # A finished run's last checkpoint, or one whose trainer state was never written, is no partial merge.
        with self.assertRaisesRegex(ValueError, "is its run's last step: merge it whole"):
            require_partial(self.warm.parent / "train" / "checkpoint-4")
        with self.assertRaisesRegex(FileNotFoundError, "it is no complete checkpoint"):
            require_partial(run / "train")
        moved = shutil.copytree(stopped, self.root / "source" / "loose" / "checkpoint-3")
        with self.assertRaisesRegex(ValueError, "is not in a run's train folder"):
            merge_partial(moved, release=RELEASE, revision=REVISION, merge=merge)
        self.assertFalse((moved.parent.parent / "merged-step3").exists())
        # A partial merge stopped part-way is removed and merged again, from a copy of the adapter kept beside the run;
        # the path is recorded as pathlib spells it, however the command gave it.
        (run / "merged-step3").mkdir()
        (run / "merged-step3" / SHARD).write_text("cut short")
        with self.assertRaisesRegex(ValueError, "its partial merge stopped part-way, so run merge again"):
            self.export(run / "merged-step3")
        merged = merge_partial(f"{stopped}/", release=RELEASE, revision=REVISION, merge=merge)
        self.assertEqual(merged, run / "merged-step3")
        self.assertEqual(json.loads((merged / PARTIAL).read_text()), record)
        weights = (self.warm / SHARD).read_bytes() + b"c1"
        self.assertEqual((merged / SHARD).read_text(), hashlib.sha256(weights).hexdigest())
        self.assertEqual(sorted(p.name for p in kept.iterdir() if p.name in RESUME_FILES), [])

        def merge_again(*_):
            raise AssertionError("a finished partial merge is not merged again")

        self.assertEqual(merge_partial(stopped, release=RELEASE, revision=REVISION, merge=merge_again), merged)
        # A resumed run's rotation removes the checkpoint; its export carries the record on its link and says the
        # model is partial, with no dev score of the run's, into a folder of its own.
        shutil.rmtree(stopped)
        out, manifest = self.export(merged)
        self.assertEqual([link["partial"] for link in manifest["chain"]], [None, record])
        self.assertEqual((manifest["partial"], manifest["round"], manifest["dev"]), (True, 1, {}))
        self.assertIn("trainer_state.json", manifest["chain"][-1]["files"])
        _, whole = self.export(self.round2, self.root / "source" / "exports" / "whole")
        self.assertFalse(whole["partial"])
        # A round trained on the partial merge exports as partial too, with its own dev score.
        after = self.root / "source" / "cocsim" / "expert-c" / "round-2"
        model = trained(after, merged, b"c2", merge, step=2)
        (after / "dev-score.json").write_text(json.dumps({"summary": {"score": 0.07}}))
        _, onward = self.export(model, self.root / "source" / "exports" / "onward")
        self.assertEqual([link["partial"] for link in onward["chain"]], [None, record, None])
        self.assertEqual((onward["partial"], onward["dev"]), (True, {"dev-score.json": {"score": 0.07}}))
        # An import keeps the record, so a model trained on the import exports it again.
        folder, snapshot = self.received(out)
        import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=merger(snapshot))
        self.assertEqual(imported_links(folder, release=RELEASE, revision=REVISION)[-1]["partial"], record)

    def test_a_partial_merge_whose_adapter_or_checkpoint_changed_is_refused(self):
        merge = merger(self.snapshot)
        run = self.root / "source" / "cocsim" / "stopped"
        trained(run, RELEASE, b"s", merge, revision=REVISION, step=2)
        shutil.rmtree(run / "merged")
        stopped = run / "train" / "checkpoint-2"
        (stopped / "trainer_state.json").write_text(json.dumps({"global_step": 2, "max_steps": 6}))
        merged = merge_partial(stopped, release=RELEASE, revision=REVISION, merge=merge)
        # The release by Hub id is merged at its revision, as a whole run's merge is.
        self.assertEqual(
            (merged / SHARD).read_text(), hashlib.sha256((self.snapshot / SHARD).read_bytes() + b"s").hexdigest()
        )
        (stopped / "trainer_state.json").write_text(json.dumps({"global_step": 2, "max_steps": 4}))
        with self.assertRaisesRegex(ValueError, "is a partial merge of another checkpoint: remove it"):
            merge_partial(stopped, release=RELEASE, revision=REVISION, merge=merge)
        (run / "adapter-step2" / "trainer_state.json").write_text(json.dumps({"global_step": 2, "max_steps": 4}))
        with self.assertRaisesRegex(ValueError, "no longer holds the adapter it merged"):
            self.export(merged)

    def test_a_round_on_the_cached_release_imports_onto_the_cache_of_the_other_workspace(self):
        merge = merger(self.snapshot)
        model = trained(self.root / "source" / "cocsim" / "expert-b" / "round-1", self.snapshot, b"b1", merge)
        self.assertTrue(is_release(str(self.snapshot), RELEASE, REVISION))
        self.assertFalse(is_release(str(self.warm), RELEASE, REVISION))
        out, manifest = self.export(model)
        self.assertEqual([link["trained_on"] for link in manifest["chain"]], [str(self.snapshot)])
        source = (model / SHARD).read_bytes()
        folder, snapshot = self.received(out)
        merged = import_chain(folder, release=RELEASE, revision=REVISION, snapshot=snapshot, merge=merger(snapshot))
        self.assertEqual((merged / SHARD).read_bytes(), source)


if __name__ == "__main__":
    unittest.main()
