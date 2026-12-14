//! cocbench --data EXPORT.json --layouts DIR --army TROOPS [--battles N] [--threads T] [--split all]
//! TROOPS ("Troop:count,...") is required: no army is chosen by default.
//! Throughput check: runs N battles with random plans on the bases in DIR/index.json and prints battles per second,
//! per core and overall, so compute for training can be sized.

use cocsim::layout::Layout;
use cocsim::plan::{self, DeployZone, Genome, Rng, GENES_PER_GROUP, MAX_DROP_TICK};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    if let Err(e) = run() {
        eprintln!("cocbench: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut opt = HashMap::new();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let key = flag.strip_prefix("--").ok_or(format!("unexpected argument {flag}"))?.to_string();
        opt.insert(key, args.next().ok_or(format!("{flag} needs a value"))?);
    }
    let need = |k: &str| opt.get(k).cloned().ok_or(format!("--{k} is required"));
    let num = |k: &str, d: usize| opt.get(k).map_or(Ok(d), |v| v.parse::<usize>().map_err(|_| format!("--{k} must be a number")));
    let data = cocsim::data::GameData::load(&PathBuf::from(need("data")?))?;
    let dir = PathBuf::from(need("layouts")?);
    // The troops to play: required, no army is chosen by default.
    let army = plan::parse_army(&need("army")?)?;
    let battles = num("battles", 2000)?;
    let threads = num("threads", std::thread::available_parallelism().map_or(4, |n| n.get()))?;
    let split = opt.get("split").cloned().unwrap_or_else(|| "all".into());
    let index: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("index.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let layouts: Vec<Layout> = index
        .iter()
        .filter(|b| split == "all" || b["split"] == split.as_str())
        .filter_map(|b| b["slug"].as_str())
        .map(|slug| Layout::load(&dir.join(format!("{slug}.json"))))
        .collect::<Result<_, _>>()?;
    if layouts.is_empty() {
        return Err(format!("no bases in {} for split {split}", dir.display()));
    }
    // One random three-group plan per battle, each on the next base in turn.
    let groups = 3;
    let mut rng = Rng::new(7);
    let jobs: Vec<(usize, cocsim::battle::Plan)> = (0..battles)
        .map(|i| {
            let l = i % layouts.len();
            let zone = DeployZone::new(&data, &plan::scouted(&data, &layouts[l]));
            let genes = (0..army.len() * groups * GENES_PER_GROUP)
                .map(|k| match k % GENES_PER_GROUP {
                    0 => rng.normal() * 2.0 + 2.0,
                    1 => rng.normal().abs() * MAX_DROP_TICK / 4.0,
                    _ => rng.normal(),
                })
                .collect();
            (l, plan::decode(&Genome(genes), &army, groups, &zone))
        })
        .collect();
    let started = Instant::now();
    let chunk = jobs.len().div_ceil(threads.max(1)).max(1);
    let results: Vec<(u32, u32, i64)> = std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .chunks(chunk)
            .map(|part| {
                let (data, layouts) = (&data, &layouts);
                s.spawn(move || {
                    part.iter()
                        .filter_map(|(l, p)| plan::simulate(data, &layouts[*l], p).ok())
                        .map(|o| (o.stars, o.percent, o.ticks))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let secs = started.elapsed().as_secs_f64();
    let n = results.len() as f64;
    let mean = |f: &dyn Fn(&(u32, u32, i64)) -> f64| results.iter().map(f).sum::<f64>() / n.max(1.0);
    let report = serde_json::json!({
        "bases": layouts.len(), "battles": results.len(), "threads": threads, "seconds": secs,
        "battles_per_second": n / secs, "battles_per_thread_second": n / secs / threads as f64,
        "mean_stars": mean(&|r| r.0 as f64), "mean_percent": mean(&|r| r.1 as f64),
        "mean_battle_seconds": mean(&|r| r.2 as f64) * cocsim::rules::TICK_MS as f64 / cocsim::rules::MS_PER_SECOND as f64,
    });
    println!("{}", serde_json::to_string(&report).map_err(|e| e.to_string())?);
    Ok(())
}
