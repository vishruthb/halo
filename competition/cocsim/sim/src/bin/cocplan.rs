//! cocplan --data EXPORT.json --layouts DIR --loadout search|FILE [--army TROOPS] [--templates 1]
//!         [--floor 0.05] [--keep 0.3] [--split heldout] [--only SLUG[,SLUG...]] [--groups 3] [--population 48]
//!         [--elite 8] [--iterations 10] [--beliefs 4] [--donors POOL] [--suite SUITE.json] [--seed 1] [--threads N]
//!         [--out DIR]
//! cocplan --data EXPORT.json --layouts DIR --army TROOPS [...]      (troops-only placement search)
//!
//! TROOPS is "Name:count,Name:count". With `--loadout search` and no --army the camp troops are searched too, like the
//! rest of the army (plan::attack::Troops::Open: kind slots over the troops the export trains at its Town Hall, their
//! shares filling the camp housing); --army fixes them instead, the old fixed-army mode, kept for comparisons. No troop
//! is ever chosen by default.
//!
//! For each base in DIR/index.json, compares ways to attack with the same army (with searched troops, blind and
//! best-side use the troops of the searched plan; a report's "army" is the chosen plan's troops, "searched_army" the
//! searched plan's):
//!   blind      one drop of every troop at the middle of the left edge, the same on every base;
//!   best-side  the best of four single troop drops at the middle of each edge;
//!   template   (with --loadout) the best template the search scored ("-" with --templates 0);
//!   searched   the cross-entropy planner's plan;
//!   chosen     whichever of the others but blind scores highest on fresh guesses the search never saw.
//! All but blind are chosen on what the attacker can know and scored on the full base; "expected" is the chosen
//! plan's mean score on the fresh guesses, an estimate free of the search's own selection bias. With --beliefs K the
//! planner scores plans on K guesses of the full base: the scouted base plus traps and hidden buildings borrowed
//! from training bases. With 0 it plans on the scouted base alone.
//!
//! Guesses borrow only from a training-pool folder (`coceval trainpool`): --donors POOL, checked against --suite
//! (default evalsets/th18-v2.json) so a folder that is not exactly the suite's pool, such as a layouts folder (its
//! train split holds the dev bases and near-copies of eval bases), is refused. Without --donors the suite's pool is
//! written to a temporary folder from the layouts root that holds --layouts DIR. Every base of the pool lends under
//! each symmetry the pool allows, except the base being planned and its near-copy group.
//!
//! Without --loadout the search places troops only (the army in --army, required then). `--loadout search` searches
//! the whole attack: camp troops (unless --army), heroes, equipment, pets, the Warden's mode, spells, siege machine,
//! Clan Castle troops and spells, and when and where each is used. `--loadout FILE` takes a fixed loadout (a Loadout
//! object, or a plan with an "army") and searches only how it is used; its `troops`, when given, replace --army in
//! every column (without troops in the file or --army, the troops are searched). --templates 0 leaves the templates
//! (plan::attack::Space::templates) out of the first populations; --floor (0 to 1) is the share of each choice's
//! probability kept uniform, --keep (0 to 1) the weight of the old distribution in each refit. Reports (--out) list
//! each chosen plan's warnings, so mechanics the simulator leaves out ("not simulated: ...") are visible next to the
//! plan that relied on them.
//!
//! Every column proposes and scores only points at the centres of half-tile deploy cells (plan::cell_centre), and the
//! attack search lists its actions in time order, as an Inkling SFT answer writes a plan (competition/cocsim/sft.py),
//! so a report's plan written as an answer replays to the report's outcome.
//!
//! cocplan refine --data EXPORT.json --plan PLAN.json --layout BASE.json [--sym 0] [--budget 200] [--seeds 0,1,2]
//!         [--batch 8] [--seed 1] [--threads N] [--out FILE] [--report FILE]
//!
//! Refines one plan on one full base (turned by --sym, as the eval turns it) by local search from it (plan::refine):
//! the army stays; drops move between the base's 64 deploy spots, ticks, ability ticks and conditions and spell targets
//! move, and a change is kept when it raises the mean of 100 x stars + percent over the --seeds. --budget counts plans
//! scored, the given one included (each plays one battle per seed). The refined plan, in the given plan's shape (an
//! answer naming spots stays one), goes to --out or stdout; --report gets the rewards before and after, the kept
//! moves and every changed field. A summary line goes to stderr.

use cocsim::army::Loadout;
use cocsim::battle::{Battle, Deploy, Outcome, Plan};
use cocsim::data::GameData;
use cocsim::eval::{self, PoolDir, Suite};
use cocsim::layout::Layout;
use cocsim::plan::{self, Army, AttackConfig, DeployZone, LoadoutChoice, RefineConfig, SearchConfig, Space, Troops};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    if let Err(e) = run() {
        eprintln!("cocplan: {e}");
        std::process::exit(1);
    }
}

fn one_drop(army: &Army, zone: &DeployZone, s: f64) -> Plan {
    let (x, y) = zone.point(s);
    Plan { deploys: army.iter().map(|(t, n)| Deploy { tick: 0, troop: t.clone(), level: None, count: *n, x, y }).collect(), ..Default::default() }
}

/// A fixed loadout from a file: a Loadout object, or a plan whose "army" is one.
fn read_loadout(path: &str) -> Result<Loadout, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut v: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    if let Some(army) = v.get_mut("army") {
        v = army.take();
    }
    serde_json::from_value(v).map_err(|e| format!("{path}: not a loadout: {e}"))
}

/// The most likely options of every categorical variable that has a choice, for the report.
fn leanings(space: &Space, dist: &plan::Dist) -> Value {
    let mut out = serde_json::Map::new();
    for (k, c) in dist.cats.iter().enumerate() {
        if c.p.len() < 2 {
            continue;
        }
        let mut order: Vec<usize> = (0..c.p.len()).collect();
        order.sort_by(|&a, &b| c.p[b].total_cmp(&c.p[a]).then(a.cmp(&b)));
        let top: Vec<Value> = order.iter().take(3).map(|&o| json!([space.option_label(k, o), (c.p[o] * 1000.0).round() / 1000.0])).collect();
        out.insert(space.cat_names()[k].clone(), Value::Array(top));
    }
    Value::Object(out)
}

/// `--key value` pairs.
fn flags(mut args: impl Iterator<Item = String>) -> Result<std::collections::HashMap<String, String>, String> {
    let mut opt = std::collections::HashMap::new();
    while let Some(flag) = args.next() {
        let key = flag.strip_prefix("--").ok_or(format!("unexpected argument {flag}"))?.to_string();
        opt.insert(key, args.next().ok_or(format!("{flag} needs a value"))?);
    }
    Ok(opt)
}

/// `cocplan refine` (see the header).
fn refine(opt: std::collections::HashMap<String, String>) -> Result<(), String> {
    let need = |k: &str| opt.get(k).cloned().ok_or(format!("--{k} is required"));
    let num = |k: &str, d: usize| opt.get(k).map_or(Ok(d), |v| v.parse().map_err(|_| format!("--{k} must be a number")));
    let data = GameData::load(&PathBuf::from(need("data")?))?;
    let mut layout = Layout::load(&PathBuf::from(need("layout")?))?;
    if let Some(sym) = opt.get("sym") {
        let sym = sym.parse::<u8>().map_err(|_| "--sym must be a number in 0..8".to_string())?;
        layout = layout.transformed(&data, eval::Sym::new(sym)?);
    }
    let plan_path = need("plan")?;
    let text = std::fs::read_to_string(&plan_path).map_err(|e| format!("{plan_path}: {e}"))?;
    let plan: Value = serde_json::from_str(&text).map_err(|e| format!("{plan_path}: {e}"))?;
    let seeds = match opt.get("seeds") {
        None => vec![0, 1, 2],
        Some(s) => s.split(',').map(|v| v.trim().parse::<u64>().map_err(|_| format!("--seeds: bad seed '{v}'"))).collect::<Result<_, _>>()?,
    };
    let cfg = RefineConfig {
        budget: num("budget", 200)?,
        seeds,
        batch: num("batch", 8)?,
        seed: num("seed", 1)? as u64,
        threads: num("threads", std::thread::available_parallelism().map_or(4, |n| n.get()))?,
    };
    let started = Instant::now();
    let refined = plan::refine(&data, &layout, &plan, &cfg)?;
    let secs = started.elapsed().as_secs_f64();
    let text = serde_json::to_string(&refined.plan).unwrap();
    match opt.get("out") {
        Some(out) => std::fs::write(out, text + "\n").map_err(|e| format!("{out}: {e}"))?,
        None => println!("{text}"),
    }
    if let Some(report) = opt.get("report") {
        let mut v = serde_json::to_value(&refined).unwrap();
        v["config"] = serde_json::to_value(&cfg).unwrap();
        v["secs"] = json!(secs);
        std::fs::write(report, serde_json::to_string_pretty(&v).unwrap()).map_err(|e| format!("{report}: {e}"))?;
    }
    eprintln!(
        "refined: {:.2} -> {:.2} after {} plans ({} battles) in {secs:.1} s; {} changes kept, {} fields changed",
        refined.before,
        refined.after,
        refined.evaluations,
        refined.battles,
        refined.kept.len(),
        refined.changes.len()
    );
    Ok(())
}

fn run() -> Result<(), String> {
    if std::env::args().nth(1).as_deref() == Some("refine") {
        return refine(flags(std::env::args().skip(2))?);
    }
    let opt = flags(std::env::args().skip(1))?;
    let need = |k: &str| opt.get(k).cloned().ok_or(format!("--{k} is required"));
    let num = |k: &str, d: usize| opt.get(k).map_or(Ok(d), |v| v.parse().map_err(|_| format!("--{k} must be a number")));
    let real = |k: &str, d: f64| opt.get(k).map_or(Ok(d), |v| v.parse().map_err(|_| format!("--{k} must be a number")));
    let data = GameData::load(&PathBuf::from(need("data")?))?;
    let dir = PathBuf::from(need("layouts")?);
    let loadout = match opt.get("loadout").map(String::as_str) {
        None => None,
        Some("search") => Some(LoadoutChoice::Search),
        Some(file) => Some(LoadoutChoice::Fixed(read_loadout(file)?)),
    };
    // A fixed loadout's troops, as Loadout::check keeps them, are the army of every column (the search's Space uses
    // them too); --army is then ignored.
    let fixed_troops = match &loadout {
        Some(LoadoutChoice::Fixed(l)) => Some(l.check(&data).0.troops).filter(|t| !t.is_empty()).map(|t| t.into_iter().collect::<Army>()),
        _ => None,
    };
    // None: the troops are searched (only with --loadout).
    let army: Option<Army> = match (fixed_troops, opt.get("army")) {
        (Some(troops), _) => Some(troops),
        (None, Some(text)) => Some(plan::parse_army(text)?),
        (None, None) if loadout.is_some() => None,
        (None, None) => return Err("a troops-only search (no --loadout) needs --army; with --loadout search the troops are searched".into()),
    };
    let split = opt.get("split").cloned().unwrap_or_else(|| "heldout".into());
    let threads = num("threads", std::thread::available_parallelism().map_or(4, |n| n.get()))?;
    let cfg = SearchConfig {
        groups: num("groups", 3)?,
        population: num("population", 48)?,
        elite: num("elite", 8)?,
        iterations: num("iterations", 10)?,
        seed: num("seed", 1)? as u64,
        threads,
    };
    let attack_cfg = AttackConfig {
        population: cfg.population,
        elite: cfg.elite,
        iterations: cfg.iterations,
        seed: cfg.seed,
        threads,
        keep: real("keep", 0.3)?,
        floor: real("floor", 0.05)?,
        templates: num("templates", 1)? != 0,
    };
    for (name, v) in [("keep", attack_cfg.keep), ("floor", attack_cfg.floor)] {
        if !(0.0..=1.0).contains(&v) {
            return Err(format!("--{name} must be between 0 and 1"));
        }
    }
    let index: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("index.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let slugs: Vec<String> = index
        .iter()
        .filter(|b| split == "all" || b["split"] == split.as_str())
        .filter_map(|b| b["slug"].as_str().map(str::to_string))
        .filter(|s| opt.get("only").is_none_or(|o| o.split(',').any(|o| o.trim() == s)))
        .collect();
    let beliefs = num("beliefs", 4)?;
    // Traps and hidden buildings are borrowed from the suite's training pool only (see the header).
    let donors = if beliefs == 0 {
        Vec::new()
    } else {
        let suite_path = PathBuf::from(opt.get("suite").map_or("evalsets/th18-v2.json", String::as_str));
        let suite = Suite::load(&suite_path).map_err(|e| format!("{e} (--suite: the eval suite whose training pool lends traps; or --beliefs 0)"))?;
        let pool = match opt.get("donors") {
            Some(d) => PoolDir::open(&suite, &PathBuf::from(d))?,
            None => {
                let root =
                    std::path::absolute(&dir).map_err(|e| e.to_string())?.parent().map(PathBuf::from).ok_or("--layouts has no parent folder")?;
                PoolDir::temp(&suite, &root)
                    .map_err(|e| format!("writing the training pool of {} from {}: {e}; pass --donors POOL", suite.label(), root.display()))?
            }
        };
        pool.donors(&data)?
    };
    if beliefs > 0 && donors.is_empty() {
        return Err("the training pool has no bases to borrow traps from; pass --beliefs 0".into());
    }
    let source = std::path::absolute(&dir).map_err(|e| e.to_string())?.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let groups: std::collections::HashMap<String, String> =
        index.iter().filter_map(|b| Some((b["slug"].as_str()?.to_string(), b["group"].as_str().or(b["slug"].as_str())?.to_string()))).collect();
    let mut rng = plan::Rng::new(cfg.seed ^ 0x5EED);
    let out = opt.get("out").map(PathBuf::from);
    if let Some(o) = &out {
        std::fs::create_dir_all(o).map_err(|e| e.to_string())?;
    }
    let attack = loadout.is_some();
    if attack {
        println!(
            "{:12} {:>12} {:>12} {:>12} {:>12} {:>12} {:>10} {:>14} {:>6}",
            "base", "blind", "best-side", "template", "searched", "chosen", "from", "expected", "secs"
        );
    } else {
        println!("{:12} {:>12} {:>12} {:>12} {:>12} {:>14} {:>6}", "base", "blind", "best-side", "searched", "chosen", "expected", "secs");
    }
    let columns = if attack { 5 } else { 4 };
    let mut totals = vec![[0.0f64; 3]; columns];
    let mut rows = Vec::new();
    for slug in &slugs {
        let started = Instant::now();
        let full = Layout::load(&dir.join(format!("{slug}.json")))?;
        let full_base = Battle::new(&data, &full);
        // A base planned from the training pool must not lend its own secrets to the guesses at it, nor its near-copies.
        let (own, group, sha) = (
            format!("{source}/{slug}.json"),
            groups.get(slug).cloned().unwrap_or_else(|| slug.clone()),
            eval::sha256_file(&dir.join(format!("{slug}.json")))?,
        );
        let donors: Vec<plan::Donor> = donors
            .iter()
            .filter(|(b, _)| !(b.sha256 == sha || b.path == own || (b.path.starts_with(&format!("{source}/")) && b.group == group)))
            .map(|(_, d)| d.clone())
            .collect();
        let scout = plan::scouted(&data, &full);
        let zone = DeployZone::new(&data, &scout).centred();
        let guesses = if beliefs == 0 || donors.is_empty() { vec![scout.clone()] } else { plan::imagine(&data, &scout, &donors, beliefs, &mut rng) };
        let guess_bases = plan::prepare(&data, &guesses);
        // Candidates for "chosen": (name, plan), judged on fresh guesses; the first of equal scores wins.
        let mut candidates: Vec<(&str, Plan)> = Vec::new();
        let mut search_report = Value::Null;
        // The army of the blind and best-side columns: the fixed one, or the troops the search chose here.
        let mut troops_here: Army = army.clone().unwrap_or_default();
        if let Some(choice) = &loadout {
            let troops = army.clone().map_or(Troops::Open, Troops::Fixed);
            let space = Space::new(&data, &scout, troops, cfg.groups, choice)?;
            let found = plan::search_attack(&data, &guess_bases, &space, &attack_cfg);
            if army.is_none() {
                troops_here = found.best.plan.army.as_ref().map(|a| a.troops.iter().map(|(t, n)| (t.clone(), *n)).collect()).unwrap_or_default();
            }
            candidates.push(("searched", found.best.plan.clone()));
            if let Some(t) = &found.best_template {
                candidates.push(("template", t.plan.clone()));
            }
            search_report = json!({
                "battles": found.battles,
                "history": found.history,
                "best_source": found.best.source,
                "best_template": found.best_template.as_ref().map(|t| json!({ "source": t.source, "score": t.score })),
                "troops": if army.is_some() { "fixed" } else { "searched" },
                "loadout_problems": space.problems,
                "leanings": leanings(&space, &found.dist),
            });
        } else {
            let (best, _) = plan::search(&data, &guesses, &zone, &troops_here, &cfg);
            candidates.push(("searched", best));
        }
        let blind = plan::simulate_on(&data, &full_base, &one_drop(&troops_here, &zone, 3.5))?;
        let sides: Vec<Plan> = [0.5, 1.5, 2.5, 3.5].iter().map(|&s| one_drop(&troops_here, &zone, s)).collect();
        let side_scores = plan::evaluate_on(&data, &guess_bases, &sides, threads);
        let pick = (0..4).max_by(|&a, &b| side_scores[a].total_cmp(&side_scores[b])).unwrap();
        candidates.push(("best-side", sides[pick].clone()));
        let fresh =
            if beliefs == 0 || donors.is_empty() { vec![scout.clone()] } else { plan::imagine(&data, &scout, &donors, 2 * beliefs, &mut rng) };
        let plans: Vec<Plan> = candidates.iter().map(|c| c.1.clone()).collect();
        let check = plan::evaluate_on(&data, &plan::prepare(&data, &fresh), &plans, threads);
        let chosen_k = (0..candidates.len()).fold(0, |best, k| if check[k] > check[best] { k } else { best });
        let (source, chosen_plan, expected) = (candidates[chosen_k].0, &candidates[chosen_k].1, check[chosen_k]);
        let outcomes: Vec<Outcome> = plans.iter().map(|p| plan::simulate_on(&data, &full_base, p)).collect::<Result<_, _>>()?;
        let (chosen, warnings) = plan::replay_on(&data, &full_base, chosen_plan)?;
        let secs = started.elapsed().as_secs_f64();
        // A column without a plan (no template with --templates 0) shows "-" and is left out of its mean.
        let cell = |o: Option<&Outcome>| o.map_or_else(|| "-".to_string(), |o| format!("{}* {:>3}%", o.stars, o.percent));
        let by_name = |name: &str| candidates.iter().position(|c| c.0 == name).map(|k| &outcomes[k]);
        let (side, searched) = (by_name("best-side"), by_name("searched"));
        let mut shown: Vec<Option<&Outcome>> = vec![Some(&blind), side];
        if attack {
            let template = by_name("template");
            shown.extend([template, searched, Some(&chosen)]);
            println!(
                "{slug:12} {:>12} {:>12} {:>12} {:>12} {:>12} {source:>10} {:>14} {secs:>6.1}",
                cell(Some(&blind)),
                cell(side),
                cell(template),
                cell(searched),
                cell(Some(&chosen)),
                format!("{expected:.1} pts")
            );
        } else {
            shown.extend([searched, Some(&chosen)]);
            println!(
                "{slug:12} {:>12} {:>12} {:>12} {:>12} {:>14} {secs:>6.1}",
                cell(Some(&blind)),
                cell(side),
                cell(searched),
                cell(Some(&chosen)),
                format!("{expected:.1} pts")
            );
        }
        for (k, o) in shown.iter().enumerate() {
            if let Some(o) = o {
                totals[k][0] += o.stars as f64;
                totals[k][1] += o.percent as f64;
                totals[k][2] += 1.0;
            }
        }
        let not_simulated: Vec<&String> = warnings.iter().filter(|w| w.starts_with("not simulated")).collect();
        // The troops the chosen plan brings: the fixed army as given, or with searched troops the chosen plan's own (a
        // template's may differ from the searched plan's, which the blind and best-side columns use).
        let army_chosen: Army = match (&army, &chosen_plan.army) {
            (None, Some(a)) => a.troops.iter().map(|(t, n)| (t.clone(), *n)).collect(),
            _ => troops_here.clone(),
        };
        let results: serde_json::Map<String, Value> =
            candidates.iter().zip(&outcomes).map(|(c, o)| (c.0.to_string(), json!([o.stars, o.percent]))).collect();
        rows.push(json!({ "base": slug, "army": army_chosen, "blind": [blind.stars, blind.percent], "results": results, "chosen": source, "expected": expected,
                          "outcome": [chosen.stars, chosen.percent], "not_simulated": not_simulated.len(), "plan": chosen_plan }));
        if let Some(o) = &out {
            let report = json!({ "base": slug, "army": army_chosen, "searched_army": troops_here, "chosen": source, "expected": expected, "plan": chosen_plan,
                                 "outcome": { "stars": chosen.stars, "percent": chosen.percent, "ticks": chosen.ticks,
                                              "town_hall_destroyed": chosen.town_hall_destroyed },
                                 "results": results, "warnings": warnings, "search": search_report });
            std::fs::write(o.join(format!("{slug}.json")), serde_json::to_string_pretty(&report).unwrap()).map_err(|e| e.to_string())?;
        }
    }
    let mean = |k: usize| {
        let n = totals[k][2];
        if n == 0.0 && !slugs.is_empty() {
            "-".to_string()
        } else {
            format!("{:.2}* {:.1}%", totals[k][0] / n.max(1.0), totals[k][1] / n.max(1.0))
        }
    };
    let label = format!("mean of {}", slugs.len());
    if attack {
        println!("{label:12} {:>12} {:>12} {:>12} {:>12} {:>12}", mean(0), mean(1), mean(2), mean(3), mean(4));
    } else {
        println!("{label:12} {:>12} {:>12} {:>12} {:>12}", mean(0), mean(1), mean(2), mean(3));
    }
    if let Some(o) = &out {
        let loadout_mode = match &loadout {
            None => json!("troops only"),
            Some(LoadoutChoice::Search) => json!("search"),
            Some(LoadoutChoice::Fixed(l)) => json!({ "fixed": l }),
        };
        let troops = if army.is_some() { "fixed" } else { "searched" };
        let summary =
            json!({ "army": army, "troops": troops, "split": split, "config": cfg, "attack": attack_cfg, "loadout": loadout_mode, "bases": rows });
        std::fs::write(o.join("summary.json"), serde_json::to_string_pretty(&summary).unwrap()).map_err(|e| e.to_string())?;
    }
    Ok(())
}
