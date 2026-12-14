"""What teacher attacks make: Halo SFT rows, the example answer a menu's prompt shows, and the placeholder menu.

``rows`` writes one conversation per (training base, symmetry, teacher answer on a loadout of the menu), its label
the answer playing as written, after its tally as reasoning (what the actions spend of the army). A teacher JSONL holds
records of the menu teacher, {"base", "sym", "loadout", "actions", "menu", "menu_sha256"}, searched on one menu
(menu.menu_digest), or of the earlier army search, {"base", "sym", "plan", optional "army"}, whose plan's army must be
a loadout of the menu and whose ``deploys`` fold into its actions. Drops name deploy spots, and each answer is replayed
under every symmetry of --symmetries, its deploy spots and spell points turned with the base. ``example`` attaches to a
menu the teacher answer of the most varied actions on a menu loadout and a training base; ``placeholder`` builds a
stand-in menu from the earlier search's armies."""

import argparse
import hashlib
import json
import re
from collections import Counter
from pathlib import Path

from .menu import MENU_FORMAT, canonical_army, find_loadout, menu_digest, read_menu
from .plan import BATTLE_TICKS, DROPS, PlanError, Rules, dumps, in_time_order
from .prompt import REASONING_EFFORT, messages
from .rows import eval_bases, scouted_training_base, train_bases
from .scouting import cell_point, grid_point, point_cell
from .spots import spot_permutation
from .tables import LAYOUTS, Tables, read_suite, require_outside_repository

# The stand-in menu's name, so no result on it reads as one on the search's menu.
PLACEHOLDER_NAME = "PLACEHOLDER-teacher5-not-for-scoring"


def _set(entry):
    """``entry`` without its unset fields (None, or an empty list or map)."""
    return {k: v for k, v in entry.items() if v not in (None, {}, [])}


def cell_centre(x):
    """The centre of the half-tile deploy cell holding tile coordinate ``x``, or ``x`` off the deployable square."""
    cell = point_cell(x)
    return x if cell is None else cell_point(cell)


def answer_actions(entries):
    """Teacher actions as an answer's: a deploy's default count written out and a spell's default source left out,
    unset fields dropped, each spell's point moved to the centre of its half-tile cell (so a symmetry turns it
    exactly), a negative tick played at 0 as cocsim plays it, an action past the battle's last tick dropped as cocsim
    never plays it, in time order (plan.in_time_order). Every drop must already name a deploy spot, and no action a
    level."""
    if any(entry.get("level") is not None for entry in entries):
        raise PlanError("an action names a level; an answer plays each unit at its loadout's level")
    actions = []
    for entry in entries:
        action = {k: v for k, v in entry.items() if v is not None and k != "level"}
        if "tick" in action:
            action["tick"] = max(action["tick"], 0)
            if action["tick"] >= BATTLE_TICKS:
                continue
        if action["type"] == "deploy":
            action.setdefault("count", 1)
        if action["type"] == "cast":
            if action.get("source") == "camp":
                del action["source"]
            action["x"], action["y"] = cell_centre(action["x"]), cell_centre(action["y"])
        if action["type"] in DROPS and ("spot" not in action or {"x", "y"} & action.keys()):
            raise PlanError(f"a {action['type']} names a point, not a deploy spot")
        actions.append(action)
    return in_time_order(actions)[0]


def answer_plan(plan, army=None):
    """A plan of the earlier army search as its army and an answer's actions (answer_actions), its ``deploys`` folded
    into the actions."""
    loadout = plan.get("army")
    if loadout is None:
        if army is None:
            raise PlanError("the plan carries no army and the record names none")
        loadout = {"troops": dict(army)}
    loadout = _set(loadout)
    if "heroes" in loadout:
        loadout["heroes"] = [_set(hero) for hero in loadout["heroes"]]
    entries = [{"type": "deploy", **d} for d in plan.get("deploys", [])] + list(plan.get("actions", []))
    return {"army": loadout, "actions": answer_actions(entries)}


def turned_point(sym, x, y):
    """Where symmetry ``sym`` moves a point, kept inside the image of its deploy cell. A reflection maps a point on a
    cell's lower edge onto the image cell's upper edge, which belongs to the next cell; such a coordinate takes the
    image cell's centre instead, so a drop is legal on the turned base exactly where it was legal on the base."""
    tx, ty = grid_point(sym, x, y)
    cells = point_cell(x), point_cell(y)
    if None in cells:
        return tx, ty
    cx, cy = grid_point(sym, cell_point(cells[0]), cell_point(cells[1]))
    return (tx if point_cell(tx) == point_cell(cx) else cx, ty if point_cell(ty) == point_cell(cy) else cy)


def turned(plan, sym):
    """The answer (or plan) as symmetry ``sym`` moves the base from its stored orientation: each drop at the spot its
    spot goes to, each spell's point moved."""
    permutation = spot_permutation(sym)
    actions = []
    for action in plan["actions"]:
        if action["type"] in DROPS:
            action = {**action, "spot": permutation[action["spot"]]}
        elif action["type"] == "cast":
            x, y = turned_point(sym, action["x"], action["y"])
            action = {**action, "x": x, "y": y}
        actions.append(action)
    return {**plan, "actions": actions}


def reason(exc):
    """A refusal with its numbers blanked, so like refusals count together."""
    return re.sub(r"-?\d+(\.\d+)?", "N", str(exc))


def teacher_records(teacher):
    """(where, record) of every line of a teacher JSONL file."""
    teacher = Path(teacher)
    for line_no, line in enumerate(teacher.read_text().splitlines(), 1):
        yield f"{teacher}, line {line_no}", json.loads(line)


def record_answer(record, loadouts, digest):
    """(answer or None, why) of one teacher record on the menu of ``loadouts`` and ``digest``: a menu teacher's record
    names its loadout and must carry the menu's digest as menu_sha256, an earlier search's plan names the loadout whose
    army is its own."""
    if "loadout" in record:
        if record.get("menu_sha256") != digest:
            return None, "searched on another menu"
        if record["loadout"] not in loadouts:
            return None, "loadout not on the menu"
        return {"loadout": record["loadout"], "actions": answer_actions(record["actions"])}, None
    plan = answer_plan(record["plan"], record.get("army"))
    key = find_loadout(loadouts, plan["army"])
    if key is None:
        return None, "army not on the menu"
    return {"loadout": key, "actions": plan["actions"]}, None


def menu_answers(teacher, loadouts, digest, tables, suite, layouts=LAYOUTS):
    """(where, record, answer or None, why) of every teacher record: its answer on the menu of ``loadouts`` and
    ``digest`` (record_answer), when the record is on a training base of no eval set and the answer plays as written
    there, else why not."""
    held_out, training = eval_bases(suite), train_bases(suite)
    for where, record in teacher_records(teacher):
        if record["base"] in held_out:
            yield where, record, None, "an eval base"
            continue
        if record["base"] not in training:
            yield where, record, None, "not a training base"
            continue
        try:
            answer, why = record_answer(record, loadouts, digest)
        except PlanError as exc:
            answer, why = None, reason(exc)
        if answer is None:
            yield where, record, None, why
            continue
        rules = Rules(tables, scouted_training_base(tables, suite, record["base"], record.get("sym", 0), layouts))
        try:
            rules.require_legal(answer, loadouts)
        except PlanError as exc:
            yield where, record, None, reason(exc)
            continue
        yield where, record, answer, None


def rows_report(rows):
    """Where ``sft rows`` writes its report, beside the rows at ``rows``."""
    return Path(rows).with_suffix(".report.json")


def verify_rows(rows, menu, recipe):
    """Raise unless the rows at ``rows`` are the ones their report describes, were built on the menu file at ``menu``
    (by sha256: the prompt shows its example too) and each fits the SFT ``recipe``'s max_length: a fine-tune on them is
    scored with that menu's prompt, and Halo drops a longer row."""
    from ruamel.yaml import YAML  # noqa: PLC0415 - only recipe validation needs YAML

    path = rows_report(rows)
    if not path.is_file():
        raise FileNotFoundError(f"{path} is missing: build the rows with `sft rows`, which writes it, and copy both")
    report = json.loads(path.read_text())
    if hashlib.sha256(Path(rows).read_bytes()).hexdigest() != report["sha256"]:
        raise ValueError(f"{rows} are not the rows {path} describes: build both again with `sft rows` and copy both")
    if report["menu"]["sha256"] != hashlib.sha256(Path(menu).read_bytes()).hexdigest():
        raise ValueError(f"{rows} were built on the menu {report['menu']['name']}, not on the file {menu}")
    if "tokens" not in report:
        raise ValueError(f"{path} holds no token lengths: build the rows with `sft rows --tokenizer`")
    if (longest := report["tokens"][1]) > (cap := YAML(typ="safe").load(Path(recipe))["max_length"]):
        raise ValueError(f"{rows} hold a row of {longest} tokens, past the recipe's max_length of {cap}: raise it")


def assistant_label(answer, reading):
    """Render the action tally and final answer as an Inkling SFT completion."""
    return {"role": "assistant", "reasoning_content": Rules.tally(reading), "content": dumps(answer)}


def build(teacher, out, menu, *, symmetries=None, layouts=LAYOUTS):
    """Write the SFT rows of a teacher file on the menu at ``menu`` and return counts: rows, skipped records by reason
    (a record that plays as written on its stored orientation and not after a turn counts once per refused turn, as
    "turned: ..."), bases. The records on the base of the prompt's example are left out, so no label is the
    example."""
    tables = Tables()
    suite = read_suite(tables)
    chosen = read_menu(menu, tables, suite, layouts)
    rows, skipped, bases = [], Counter(), Counter()
    for where, record, answer, why in menu_answers(teacher, chosen.loadouts, chosen.digest, tables, suite, layouts):
        sym0 = record.get("sym", 0)
        turns = symmetries or [sym0]
        if sym0 != 0 and turns != [sym0]:
            raise ValueError(f"{where}: only a plan on the stored orientation (sym 0) is turned")
        if answer is None:
            skipped[why] += 1
            continue
        if record["base"] == chosen.example["base"]:
            skipped["the base of the prompt's example"] += 1
            continue
        for sym in turns:
            scouted = scouted_training_base(tables, suite, record["base"], sym, layouts)
            moved = answer if sym == sym0 else turned(answer, sym)
            try:
                reading = Rules(tables, scouted).require_legal(moved, chosen.loadouts)
            except PlanError as exc:
                skipped[f"turned: {reason(exc)}"] += 1
                continue
            label = assistant_label(moved, reading)
            conversation = [*messages(tables, chosen, scouted), label]
            rows.append(json.dumps({"messages": conversation, "reasoning_effort": REASONING_EFFORT}))
            bases[record["base"]] += 1
    if not rows:
        raise ValueError(f"{teacher} gave no row on menu {chosen.name}; skipped: {dict(skipped)}")
    Path(out).parent.mkdir(parents=True, exist_ok=True)
    Path(out).write_text("\n".join(rows) + "\n")
    return {
        "rows": len(rows),
        "bases": len(bases),
        "skipped": dict(skipped),
        "menu": chosen.pin(),
        "export_sha256": tables.sha256,
        "suite_checksum": suite["checksum"],
    }


def variety(answer):
    """How much of the answer format an answer shows: its action types, its deploy spots, its heroes, its casts."""
    actions = answer["actions"]
    return (
        len({a["type"] for a in actions}),
        len({a["spot"] for a in actions if "spot" in a}),
        sum(a["type"] == "deploy_hero" for a in actions),
        sum(a["type"] == "cast" for a in actions),
    )


def pick_example(teacher, loadouts, digest, tables, suite, layouts=LAYOUTS):
    """The example a menu's prompt shows: of the teacher answers on the menu of ``loadouts`` and ``digest`` that play
    as written on their training base (menu_answers), the one of most variety (the first in the file among equals),
    with where it comes from."""
    best = None
    for where, record, answer, _ in menu_answers(teacher, loadouts, digest, tables, suite, layouts):
        if answer is not None and (best is None or variety(answer) > variety(best[2])):
            best = (where, record, answer)
    if best is None:
        raise ValueError(f"{teacher} holds no answer on a loadout of the menu that plays as written")
    where, record, answer = best
    source = {"teacher": Path(teacher).name, "sha256": hashlib.sha256(Path(teacher).read_bytes()).hexdigest()}
    source["line"] = int(where.rsplit(" ", 1)[1])
    return {"base": record["base"], "sym": record.get("sym", 0), "answer": answer, "source": source}


def placeholder_menu(teacher, tables, suite, layouts=LAYOUTS):
    """A stand-in menu, marked a placeholder: for each troop list of the teacher's records, the full army the most
    records with it carry, with an example from the same records."""
    armies = {}
    for _, record in teacher_records(teacher):
        try:
            army = canonical_army(answer_plan(record["plan"], record.get("army"))["army"])
        except PlanError:
            continue
        troops = json.dumps(army["troops"], sort_keys=True)
        armies.setdefault(troops, Counter())[json.dumps(army, sort_keys=True)] += 1
    loadouts = [
        {"id": f"T{i}", "army": json.loads(counted.most_common(1)[0][0])}
        for i, (_, counted) in enumerate(sorted(armies.items()), 1)
    ]
    menu = {
        "format": MENU_FORMAT,
        "name": PLACEHOLDER_NAME,
        "placeholder": True,
        "export_sha256": tables.sha256,
        "searched_on": [],
        "loadouts": loadouts,
    }
    by_id = {entry["id"]: entry["army"] for entry in loadouts}
    return {**menu, "example": pick_example(teacher, by_id, menu_digest(menu), tables, suite, layouts)}


def token_lengths(rows_path, tokenizer):
    """(shortest, longest) row in tokens as the chat template renders it, for the recipe's max_length."""
    lengths = []
    for line in Path(rows_path).read_text().splitlines():
        row = json.loads(line)
        rendered = tokenizer.apply_chat_template(
            row["messages"], reasoning_effort=row["reasoning_effort"], tokenize=True, return_dict=True
        )
        lengths.append(len(rendered["input_ids"]))
    return min(lengths), max(lengths)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    steps = p.add_subparsers(dest="step", required=True)
    rows = steps.add_parser("rows", help="the SFT rows of a teacher file on a menu")
    rows.add_argument("teacher", type=Path, help="teacher records, one JSON line each")
    rows.add_argument("--menu", type=Path, required=True, help="the loadout menu, its example attached")
    rows.add_argument("--out", type=Path, required=True, help="the SFT rows (JSONL) to write, their report beside")
    rows.add_argument("--symmetries", type=int, nargs="+", help="replay each sym-0 plan under these symmetries")
    rows.add_argument("--tokenizer", help="also report row lengths in this tokenizer's tokens")
    example = steps.add_parser("example", help="a menu with its prompt's example picked from a teacher file")
    example.add_argument("menu", type=Path, help="the loadout menu")
    example.add_argument("teacher", type=Path, help="teacher records, one JSON line each")
    example.add_argument("--out", type=Path, required=True, help="the menu with the example (JSON) to write")
    placeholder = steps.add_parser("placeholder", help="a stand-in menu from a teacher file, refused by scored runs")
    placeholder.add_argument("teacher", type=Path, help="teacher records, one JSON line each")
    placeholder.add_argument("--out", type=Path, required=True, help="the placeholder menu (JSON) to write")
    args = p.parse_args()
    out = require_outside_repository(args.out, "--out")
    if args.step == "rows":
        report = build(args.teacher, out, args.menu, symmetries=args.symmetries)
        if args.tokenizer:
            from transformers import AutoTokenizer  # noqa: PLC0415 - only token counting needs Transformers

            report["tokens"] = token_lengths(out, AutoTokenizer.from_pretrained(args.tokenizer))
        report["sha256"] = hashlib.sha256(out.read_bytes()).hexdigest()
        rows_report(out).write_text(json.dumps(report, indent=1) + "\n")
        print(json.dumps(report))  # noqa: T201 - CLI output
        return
    tables = Tables()
    suite = read_suite(tables)
    if args.step == "example":
        chosen = read_menu(args.menu, tables, suite, example=False)
        example = pick_example(args.teacher, chosen.loadouts, chosen.digest, tables, suite)
        menu = {**json.loads(args.menu.read_text()), "example": example}
    else:
        menu = placeholder_menu(args.teacher, tables, suite)
    out.write_text(json.dumps(menu, indent=1) + "\n")
    print(json.dumps(read_menu(out, tables, suite).pin()))  # noqa: T201 - CLI output


if __name__ == "__main__":
    main()
