"""A trained model moved between Modal workspaces as the LoRA adapters that made it. ``export_chain`` walks a merged
model back to the release and copies each adapter on the way, with its run's recipe and sha256s, into one folder;
``import_chain`` checks that folder and merges the adapters onto the release again, link by link, holding every merge's
shards to the ones the source merged. ``merge_partial`` merges a checkpoint of a run that stopped short, as partial."""

import fnmatch
import hashlib
import json
import re
import shutil
from pathlib import Path

from .rounds import latest_checkpoint

MANIFEST = "manifest.json"
# Written beside the manifest once an import's last merge matched the source's shards: the import is complete.
IMPORTED = "imported.json"
EXPORT_FORMAT = 1
ADAPTER_CONFIG = "adapter_config.json"
# A checkpoint's files that only resume its training, one process's or each rank's: the adapter, its tokenizer and its
# trainer state travel.
RESUME_ONLY = ("optimizer*.pt", "scheduler.pt", "rng_state*.pth", "prefetch_pending*")
# Written last into the merged folder of a run that stopped short: the adapter merged (a kept copy of the checkpoint),
# the checkpoint, its step and the run's max_steps. The folder's exports carry it.
PARTIAL = "partial.json"
# A partial merge's folder name, before its step.
PARTIAL_MERGED = "merged-step"


def file_sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as f:
        while chunk := f.read(1 << 24):
            digest.update(chunk)
    return digest.hexdigest()


def shard_hashes(folder):
    """The sha256 of each ``model*.safetensors`` shard of the merged model ``folder``."""
    shards = sorted(Path(folder).glob("model*.safetensors"))
    if not shards:
        raise FileNotFoundError(f"{folder} holds no model*.safetensors shard: it is no merged model")
    return {shard.name: file_sha256(shard) for shard in shards}


def is_release(base, release, revision):
    """Whether an adapter's recorded base is the release at ``revision``: its Hub id, or its snapshot in a Hub cache."""
    snapshot = (f"models--{release.replace('/', '--')}", "snapshots", revision)
    return base == release or Path(base).parts[-3:] == snapshot


def is_resume_only(name):
    return any(fnmatch.fnmatch(name, pattern) for pattern in RESUME_ONLY)


def require_partial(adapter):
    """The partial-merge record of the checkpoint ``adapter``: its path as pathlib spells it, its step and the run's
    max_steps. Raises unless it is a complete checkpoint (its ``trainer_state.json`` written) of a run that stopped
    short of its last step."""
    adapter = Path(adapter)
    state = adapter / "trainer_state.json"
    if not state.is_file():
        raise FileNotFoundError(f"{adapter} holds no trainer_state.json: it is no complete checkpoint")
    state = json.loads(state.read_text())
    if state["global_step"] >= state["max_steps"]:
        raise ValueError(f"{adapter} is its run's last step: merge it whole, as its sft step does, not as partial")
    return {"adapter": str(adapter), "step": state["global_step"], "max_steps": state["max_steps"]}


def merge_partial(adapter, *, release, revision, merge):
    """Merge the checkpoint ``adapter`` of a run that stopped short into ``merged-step<N>`` beside its ``train``
    folder, marked partial (PARTIAL); returns that folder. It merges a copy of the checkpoint's adapter kept as
    ``adapter-step<N>`` beside it, which a resumed run's checkpoint rotation never removes, through
    ``merge(adapter, output, revision)`` (``revision`` set only for the release by Hub id). A finished partial merge of
    the same checkpoint is returned as it is, and one stopped part-way is removed first."""
    record = require_partial(adapter)
    checkpoint = Path(record["adapter"])
    # The export reads the run's recipe and its train folder beside the merged one, as an sft run lays them out.
    if checkpoint.parent.name != "train":
        raise ValueError(f"{adapter} is not in a run's train folder: merge a checkpoint where its fine-tune saved it")
    run = checkpoint.parent.parent
    kept, output = run / f"adapter-step{record['step']}", run / f"{PARTIAL_MERGED}{record['step']}"
    record |= {"adapter": str(kept), "checkpoint": str(checkpoint)}
    if (output / PARTIAL).is_file():
        if json.loads((output / PARTIAL).read_text()) != record:
            raise ValueError(f"{output} is a partial merge of another checkpoint: remove it to merge {adapter}")
        return output
    for stale in (output, kept):
        shutil.rmtree(stale, ignore_errors=True)
    shutil.copytree(checkpoint, kept, ignore=lambda _, names: [n for n in names if is_resume_only(n)])
    base = json.loads((kept / ADAPTER_CONFIG).read_text())["base_model_name_or_path"]
    merge(kept, output, revision if base == release else None)
    (output / PARTIAL).write_text(json.dumps(record, indent=1) + "\n")
    return output


def imported_links(folder, *, release, revision):
    """The links of the import ``folder``, as its manifest records them: each adapter as the folder holds it, its
    merged model by the source's path and shards; raises unless an import of this manifest finished."""
    manifest = verify_export(folder, release=release, revision=revision)
    if not (done := folder / IMPORTED).is_file():
        raise ValueError(f"{folder} holds no finished import: run import_adapter on it first")
    if json.loads(done.read_text())["shards"] != manifest["chain"][-1]["merged"]["shards"]:
        raise ValueError(f"{folder}'s merged model is an import of another manifest: run import_adapter on it again")
    return [
        {
            "merged": Path(link["merged"]["path"]),
            "adapter": folder / link["folder"],
            "recipe": folder / link["folder"] / "recipe.yaml",
            "base": link["trained_on"],
            "round": link["round"],
            "shards": link["merged"]["shards"],
            "partial": link.get("partial"),
        }
        for link in manifest["chain"]
    ]


def adapter_chain(model, *, release, revision):
    """The links that made the merged ``model``, the release's first: each a merged folder, the adapter it folds in (the
    newest complete checkpoint of the ``train`` run beside it, or the one a partial merge records), that run's
    ``recipe.yaml``, the base the adapter recorded, which is the release or the merged folder of the link before, and
    the partial-merge record (None for a whole run). A merged folder that ``import_chain`` made gives the links of its
    import's manifest."""
    links, merged = [], Path(model)
    while True:
        if merged in (link["merged"] for link in links):
            raise ValueError(f"{model}'s adapters lead back to {merged} twice")
        if merged.name == "merged" and (merged.parent / MANIFEST).is_file():
            return [*imported_links(merged.parent, release=release, revision=revision), *links[::-1]]
        if (marker := merged / PARTIAL).is_file():
            partial = json.loads(marker.read_text())
            adapter = Path(partial["adapter"])
            if require_partial(adapter) | {"checkpoint": partial["checkpoint"]} != partial:
                raise ValueError(f"{marker} names {adapter}, which no longer holds the adapter it merged")
        elif merged.name.startswith(PARTIAL_MERGED):
            raise ValueError(f"{merged} holds no {PARTIAL}: its partial merge stopped part-way, so run merge again")
        else:
            partial, adapter = None, latest_checkpoint(merged.parent / "train")
        config = json.loads((adapter / ADAPTER_CONFIG).read_text())
        base = config["base_model_name_or_path"]
        link = {"merged": merged, "adapter": adapter, "recipe": merged.parent / "recipe.yaml", "base": base}
        links.append(link | {"partial": partial})
        if is_release(base, release, revision):
            if base == release and config.get("revision") != revision:
                raise ValueError(f"{adapter} trained on {release} at {config.get('revision')}, not at {revision}")
            return links[::-1]
        merged = Path(base)


def round_of(merged):
    """The expert or GRPO round whose merged folder ``merged`` is, None for a single fine-tune's."""
    found = re.fullmatch(r"round-(\d+)", Path(merged).parent.name)
    return int(found.group(1)) if found else None


def dev_scores(merged):
    """The summary of each dev score beside the merged folder (a round's, or a fine-tune's ``vllm`` one), rescores under
    other cocsim builds included, by file."""
    run = Path(merged).parent
    found = sorted([*run.glob("dev*-score*.json"), *(run / "vllm").glob("dev*-score*.json")])
    return {path.relative_to(run).as_posix(): json.loads(path.read_text())["summary"] for path in found}


def export_chain(model, out, *, release, revision, harness):
    """Copy the adapters that made the merged ``model`` into the new folder ``out``, one subfolder per link with its
    run's recipe, and write the manifest, last: the release, ``harness`` (the checkout's git state), the model's round
    and dev scores (none for a partial merge), whether any link is partial, and per link the sha256 of every copied
    file, of each shard of the model its merge made, and its partial-merge record. Returns the manifest."""
    out = Path(out)
    if out.exists():
        raise FileExistsError(
            f"{out} exists: export into a new folder (one without {MANIFEST} is an export stopped part-way: remove it)"
        )
    chain = []
    for i, link in enumerate(adapter_chain(model, release=release, revision=revision), 1):
        folder = out / f"{i}-{link['merged'].parent.name}"
        shutil.copytree(link["adapter"], folder, ignore=lambda _, names: [n for n in names if is_resume_only(n)])
        if link["recipe"] != link["adapter"] / "recipe.yaml":
            shutil.copy2(link["recipe"], folder / "recipe.yaml")
        files = {p.relative_to(folder).as_posix(): file_sha256(p) for p in sorted(folder.rglob("*")) if p.is_file()}
        chain.append(
            {
                "folder": folder.name,
                "adapter": str(link["adapter"]),
                "trained_on": link["base"],
                "round": link["round"] if "round" in link else round_of(link["merged"]),
                "files": files,
                "merged": {"path": str(link["merged"]), "shards": link.get("shards") or shard_hashes(link["merged"])},
                "partial": link["partial"],
            }
        )
    partial = chain[-1]["partial"]
    manifest = {
        "format": EXPORT_FORMAT,
        "release": {"model": release, "revision": revision},
        "harness": harness,
        "model": str(model),
        "round": chain[-1]["round"],
        # A run's dev scores are its finished model's, never a partial merge's.
        "dev": {} if partial else dev_scores(model),
        "partial": any(link["partial"] for link in chain),
        "chain": chain,
    }
    (out / MANIFEST).write_text(json.dumps(manifest, indent=1) + "\n")
    return manifest


def verify_export(folder, *, release, revision):
    """The manifest of the export ``folder``; raises when its format or release is not this harness's, or a file's
    sha256 is not the one the export recorded."""
    folder = Path(folder)
    manifest = json.loads((folder / MANIFEST).read_text())
    if manifest["format"] != EXPORT_FORMAT:
        raise ValueError(f"{folder} is an export of format {manifest['format']}; this harness reads {EXPORT_FORMAT}")
    if manifest["release"] != {"model": release, "revision": revision}:
        raise ValueError(f"{folder} was trained on {manifest['release']}, not {release} at {revision}")
    for link in manifest["chain"]:
        for name, digest in link["files"].items():
            if file_sha256(folder / link["folder"] / name) != digest:
                raise ValueError(f"{folder / link['folder'] / name} is not the file exported: copy the folder again")
    return manifest


def import_chain(folder, *, release, revision, snapshot, merge):
    """Merge the export ``folder``'s adapters onto the release into ``folder``/merged and return that path, marking the
    import finished (IMPORTED) once the last merge's shards are the source's; a finished import is returned as it is,
    and anything an unfinished one left is removed first. Each link merges a copy of its adapter pointed at the model
    before it (the release as the source named it, by Hub id or by ``snapshot``, its cached folder), through
    ``merge(adapter, output, revision)`` (``revision`` set only for a Hub id), and its shards must equal the ones the
    source merged. Every link merges under ``folder``/work, so a refused one leaves no ``merged``, and a link's model
    is removed once the next one has merged onto it."""
    folder = Path(folder)
    manifest = verify_export(folder, release=release, revision=revision)
    chain, merged, work, done = manifest["chain"], folder / "merged", folder / "work", folder / IMPORTED
    if done.is_file() and merged.is_dir() and json.loads(done.read_text())["shards"] == chain[-1]["merged"]["shards"]:
        return merged
    done.unlink(missing_ok=True)
    for stale in (merged, work):
        shutil.rmtree(stale, ignore_errors=True)
    previous = None
    for i, link in enumerate(chain, 1):
        adapter = work / link["folder"]
        shutil.copytree(folder / link["folder"], adapter)
        config = json.loads((adapter / ADAPTER_CONFIG).read_text())
        if previous is None:
            if not is_release(link["trained_on"], release, revision):
                raise ValueError(f"{folder}'s first adapter trained on {link['trained_on']}, not on the release")
            base = release if link["trained_on"] == release else str(snapshot)
        else:
            base = str(previous)
        config["base_model_name_or_path"] = base
        (adapter / ADAPTER_CONFIG).write_text(json.dumps(config, indent=2) + "\n")
        output = work / f"merged-{i}"
        merge(adapter, output, revision if base == release else None)
        if (shards := shard_hashes(output)) != link["merged"]["shards"]:
            raise ValueError(
                f"link {i} ({link['folder']}) merged to shards {shards}, not the source's: {link['merged']}"
            )
        if previous is not None:
            shutil.rmtree(previous)
        previous = output
    previous.rename(merged)
    shutil.rmtree(work)
    done.write_text(json.dumps({"shards": chain[-1]["merged"]["shards"]}, indent=1) + "\n")
    return merged
