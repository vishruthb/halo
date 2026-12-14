//! cocsim --data EXPORT.json --layout BASE.json --plan ATTACK.json [--seed N] [--out RESULT.json]
//! Runs one scripted attack and prints (or writes) the outcome with its event timeline.
//!
//! --seed sets the battle seed (Battle::seed: a Super Wizard Tower's random target) and takes the place of a `seed` the
//! plan carries; without it the plan's seed, else 0, is used. The C ABI's cocsim_play gives the same outcome and
//! warnings for the same base, plan and seed (both call battle::play_plan).

use cocsim::battle::{play_plan, Plan};
use cocsim::data::GameData;
use cocsim::layout::Layout;
use std::path::PathBuf;

fn main() {
    if let Err(e) = run() {
        eprintln!("cocsim: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut data, mut layout, mut plan, mut out, mut seed) = (None, None, None, None, None);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--data" => data = Some(PathBuf::from(value)),
            "--layout" => layout = Some(PathBuf::from(value)),
            "--plan" => plan = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--seed" => seed = Some(value.parse::<u64>().map_err(|_| format!("--seed must be a whole number from 0 to {}, not {value}", u64::MAX))?),
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    let usage = "usage: cocsim --data EXPORT.json --layout BASE.json --plan ATTACK.json [--seed N] [--out RESULT.json]";
    let data = GameData::load(&data.ok_or(usage)?)?;
    let layout = Layout::load(&layout.ok_or(usage)?)?;
    let plan_path = plan.ok_or(usage)?;
    let plan: Plan = serde_json::from_str(&std::fs::read_to_string(&plan_path).map_err(|e| format!("{}: {e}", plan_path.display()))?)
        .map_err(|e| format!("{}: {e}", plan_path.display()))?;
    // Warnings from setup and from the battle itself (gaps met while it ran).
    let (outcome, warnings) = play_plan(&data, &layout, &plan, seed)?;
    let report = serde_json::json!({ "layout": layout.name, "warnings": warnings, "outcome": outcome });
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    match out {
        Some(path) => std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display())),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}
