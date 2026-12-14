//! coceval: attack evaluation on a versioned suite of bases.
//!
//!   coceval suite --data EXPORT.json --layouts ROOT --out evalsets/th18-v2.json [--name th18] [--version 2]
//!                 [--dev-size 15] [--main goofy_th18] [--shift goofy_th17] [--real nulls_real]
//!   coceval trainpool --suite SUITE.json --layouts ROOT --out DIR
//!               (copies the training pool's layout files into DIR under their paths relative to ROOT, with DIR/index.json
//!               listing each base's path, group and SHA-256 and the suite's name, version and checksum; nothing about
//!               eval sets. DIR must be new, empty or an earlier trainpool folder, and neither inside ROOT nor in a
//!               folder that holds ROOT (a planner may list the folder around what it is given). The PPO env and any
//!               trainer load bases only from such a folder.)
//!   coceval run --suite SUITE.json --set SET --policy POLICY --data EXPORT.json --layouts ROOT --out RESULTS.json
//!               [--army ARMY] [--beliefs 4] [--groups 3] [--population 48] [--elite 8] [--iterations 10] [--seed 1]
//!               [--threads N] [--jobs J] [--shard I/N] [--only SLUG] [--replan] [--cmd-timeout 600] [--quiet]
//!               [--trainpool DIR] [--case-key KEY]
//!               (cmd: planners are pointed at --trainpool DIR, else at a trainpool written to a temporary folder for
//!               the run. KEY, 64 hex digits or a file with a "case_key" (a cases key file or a results file), fixes
//!               the case ids of a plans: run; by default they come from a random key recorded in RESULTS.json, and
//!               cmd: runs always use one, as the planner could read a key given on the command line.)
//!   coceval cases --suite SUITE.json --set SET [--army ARMY] --data EXPORT.json --layouts ROOT --out DIR --key KEY.json
//!               [--trainpool POOL] [--case-key KEY] [--seed 1] [--only SLUG]
//!               (writes DIR/CASE.json, CASE the opaque case id: what a cmd: planner would get on stdin, for planners
//!               that run offline; they write PLANS/CASE.json, scored with run --policy plans:PLANS --case-key KEY.json.
//!               The case files point at POOL, else at a trainpool written to DIR/trainpool. DIR must be new or empty
//!               and, like POOL, neither inside ROOT nor in a folder that holds ROOT. KEY.json, the secret that maps ids
//!               to bases, is not for the planner: it must lie outside the folders holding DIR and POOL (a planner may
//!               list the folder around what it is given), e.g. --out cases/heldout_sym --key ~/coc-keys/heldout_sym.json.)
//!   coceval report RESULTS.json... [--cluster base|group] [--resamples 10000] [--out SUMMARY.json]
//!   coceval compare A.json B.json [--cluster base|group] [--resamples 10000] [--out DIFF.json]
//!   coceval symcheck --suite SUITE.json --set SET --data EXPORT.json --layouts ROOT --army TROOPS [--random 2]
//!                    [--threads N] [--out SYMCHECK.json]
//!               (TROOPS, "Troop:count,...", is required: no army is chosen by default.)
//!
//! Policies: plans:DIR (DIR/CASE.json, else DIR/SLUG.symK.json, or DIR/SLUG.json for the identity; a plan file is a
//! battle Plan or a cocplan report holding one under "plan"), blind:ARMY, best-side:ARMY, search:ARMY, cmd:COMMAND
//! (gets the case as JSON on stdin, prints a plan as JSON; runs in a fresh empty working folder, so COMMAND names its
//! files by absolute path).
//! ARMY is "Troop:count,...". With --army, plans: and cmd: plans deploy those troops (a plan's own "army" may add
//! heroes, spells, a siege machine and Clan Castle contents, its troops within ARMY). Without it, each plan brings its
//! whole army ("army" and "actions", as cocplan --loadout writes them), checked against the export's caps; plans
//! without an army then have no troops. See eval::check_plan and src/eval.rs for the protocol.

use cocsim::data::GameData;
use cocsim::eval::{self, Cluster, Policy, PoolDir, Results, Row, Suite, SuiteSpec, Sym};
use cocsim::layout::Layout;
use cocsim::plan::{self, DeployZone, Genome, Rng, SearchConfig, GENES_PER_GROUP, MAX_DROP_TICK};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

fn main() {
    if let Err(e) = run() {
        eprintln!("coceval: {e}");
        std::process::exit(1);
    }
}

const SWITCHES: [&str; 2] = ["replan", "quiet"];

struct Args {
    positional: Vec<String>,
    opt: HashMap<String, String>,
}

impl Args {
    fn parse(raw: impl Iterator<Item = String>) -> Result<Self, String> {
        let (mut positional, mut opt) = (Vec::new(), HashMap::new());
        let mut raw = raw.peekable();
        while let Some(a) = raw.next() {
            match a.strip_prefix("--") {
                Some(k) if SWITCHES.contains(&k) => {
                    opt.insert(k.to_string(), "true".into());
                }
                Some(k) => {
                    opt.insert(k.to_string(), raw.next().ok_or(format!("--{k} needs a value"))?);
                }
                None => positional.push(a),
            }
        }
        Ok(Args { positional, opt })
    }

    fn need(&self, k: &str) -> Result<String, String> {
        self.opt.get(k).cloned().ok_or(format!("--{k} is required"))
    }

    fn num<T: std::str::FromStr>(&self, k: &str, default: T) -> Result<T, String> {
        self.opt.get(k).map_or(Ok(default), |v| v.parse().map_err(|_| format!("--{k} must be a number")))
    }

    fn flag(&self, k: &str) -> bool {
        self.opt.contains_key(k)
    }

    fn cluster(&self) -> Result<Cluster, String> {
        match self.opt.get("cluster").map(String::as_str) {
            None | Some("base") => Ok(Cluster::Base),
            Some("group") => Ok(Cluster::Group),
            Some(other) => Err(format!("--cluster must be base or group, not {other}")),
        }
    }
}

fn threads_default() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

/// The export and its SHA-256.
fn load_data(path: &Path) -> Result<(GameData, String), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sha = eval::sha256(&bytes);
    let value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((GameData::from_value(value)?, sha))
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())? + "\n";
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn run() -> Result<(), String> {
    let mut raw = std::env::args().skip(1);
    let command = raw.next().ok_or("usage: coceval suite|trainpool|run|cases|report|compare|symcheck ... (see the source header)")?;
    let args = Args::parse(raw)?;
    match command.as_str() {
        "suite" => suite(&args),
        "run" => run_policy(&args),
        "report" => report(&args),
        "compare" => compare(&args),
        "symcheck" => symcheck(&args),
        "cases" => write_cases(&args),
        "trainpool" => trainpool(&args),
        other => Err(format!("unknown command '{other}' (suite, trainpool, run, cases, report, compare, symcheck)")),
    }
}

fn suite(args: &Args) -> Result<(), String> {
    let (data, sha) = load_data(&PathBuf::from(args.need("data")?))?;
    let root = PathBuf::from(args.need("layouts")?);
    let spec = SuiteSpec {
        name: args.opt.get("name").cloned().unwrap_or_else(|| "th18".into()),
        version: args.num("version", 2)?,
        main: args.opt.get("main").cloned().unwrap_or_else(|| "goofy_th18".into()),
        shift: args.opt.get("shift").cloned().unwrap_or_else(|| "goofy_th17".into()),
        real: args.opt.get("real").cloned().unwrap_or_else(|| "nulls_real".into()),
        dev_size: args.num("dev-size", 15)?,
        seeds: (0..args.num("seeds", 3u64)?).collect(),
    };
    let suite = eval::build_suite(&data, &sha, &root, &spec)?;
    let out = PathBuf::from(args.need("out")?);
    write_json(&out, &suite)?;
    for (name, set) in &suite.sets {
        println!("{name:12} {:3} bases x {} symmetries  {}", set.bases.len(), set.symmetries.len(), set.description);
    }
    println!(
        "train        {:3} bases x {} symmetries  ({} candidates, {} dropped as near-copies of eval bases)",
        suite.train.bases.len(),
        suite.train.symmetries.len(),
        suite.train.candidates,
        suite.train.dropped.len()
    );
    for d in &suite.train.dropped {
        println!(
            "  dropped {} ~ {} {} under {} moved {:?} (Jaccard {:.3}, building overlap {:.3})",
            d.base.key(),
            d.other_set,
            d.other.key(),
            Sym::new(d.sym)?.name(),
            d.shift,
            d.jaccard,
            d.overlap
        );
    }
    for b in &suite.train.dropped_group_mates {
        println!("  dropped {} with its near-copy group {}", b.key(), b.group);
    }
    println!(
        "dev skipped {} groups with near-copies in heldout/shift/real; {} cross-set eval overlaps",
        suite.dev_skipped_groups.len(),
        suite.eval_overlaps.len()
    );
    for d in &suite.eval_overlaps {
        println!(
            "  overlap {} ~ {} {} under {} moved {:?} (Jaccard {:.3}, building overlap {:.3})",
            d.base.key(),
            d.other_set,
            d.other.key(),
            Sym::new(d.sym)?.name(),
            d.shift,
            d.jaccard,
            d.overlap
        );
    }
    println!("{} files pinned; checksum {}; written to {}", suite.files.len(), suite.checksum, out.display());
    Ok(())
}

/// Writes the suite's training pool as a folder that planners and trainers read instead of the layouts root.
fn trainpool(args: &Args) -> Result<(), String> {
    let suite = Suite::load(&PathBuf::from(args.need("suite")?))?;
    let root = PathBuf::from(args.need("layouts")?);
    let out = PathBuf::from(args.need("out")?);
    let index = eval::write_trainpool(&suite, &root, &out)?;
    PoolDir::open(&suite, &out)?;
    println!(
        "{} training bases of suite {} (checksum {}) written to {}; symmetries {:?}",
        index.bases.len(),
        suite.label(),
        suite.checksum,
        out.display(),
        index.symmetries
    );
    Ok(())
}

fn run_policy(args: &Args) -> Result<(), String> {
    let suite = Suite::load(&PathBuf::from(args.need("suite")?))?;
    let (data, data_sha) = load_data(&PathBuf::from(args.need("data")?))?;
    if data_sha != suite.data_sha256 {
        eprintln!("coceval: warning: the export differs from the one suite {} was built with", suite.label());
    }
    let root = PathBuf::from(args.need("layouts")?);
    let set = args.need("set")?;
    let policy_text = args.need("policy")?;
    let (policy, army_in_spec) = Policy::parse(&policy_text)?;
    // Without --army, plans: and cmd: plans bring their own army (Runner::new refuses that for built-in policies).
    let army_text = army_in_spec.or_else(|| args.opt.get("army").cloned()).unwrap_or_default();
    let threads = args.num("threads", threads_default())?;
    let default_jobs = match policy {
        Policy::Search | Policy::Cmd(_) => 1,
        _ => threads,
    };
    let jobs = args.num("jobs", default_jobs)?;
    let shard = match args.opt.get("shard") {
        Some(s) => {
            let (i, n) = s.split_once('/').ok_or("--shard should be I/N")?;
            let (i, n): (usize, usize) = (i.parse().map_err(|_| "bad shard")?, n.parse().map_err(|_| "bad shard")?);
            if i >= n {
                return Err(format!("--shard {s}: I must be below N"));
            }
            Some((i, n))
        }
        None => None,
    };
    let cases = eval::cases(&suite, &set, shard, args.opt.get("only").map(String::as_str))?;
    let mut runner = eval::Runner::new(&data, &suite, &root, policy, &army_text)?;
    runner.beliefs = args.num("beliefs", 4)?;
    runner.search = SearchConfig {
        groups: args.num("groups", 3)?,
        population: args.num("population", 48)?,
        elite: args.num("elite", 8)?,
        iterations: args.num("iterations", 10)?,
        seed: 0,
        threads: 1,
    };
    runner.seed = args.num("seed", 1)?;
    runner.replan = args.flag("replan");
    runner.cmd_timeout = args.num("cmd-timeout", 600.0)?;
    if let Some(key) = args.opt.get("case-key") {
        if matches!(runner.policy, Policy::Cmd(_)) {
            return Err("--case-key is for plans: policies; a cmd: planner could read it from coceval's command line, so \
                        its runs always use a fresh key"
                .into());
        }
        runner.case_key = eval::read_case_key(key)?;
    } else if matches!(runner.policy, Policy::Plans(_)) {
        eprintln!(
            "coceval: note: without --case-key, plans are found only as SLUG.symK.json or SLUG.json (CASE.json names \
                   need the key file coceval cases wrote)"
        );
    }
    if let Some(dir) = args.opt.get("trainpool") {
        runner.trainpool = Some(PoolDir::open(&suite, Path::new(dir))?);
    }
    let config = json!({
        "beliefs": runner.beliefs, "search": { "groups": runner.search.groups, "population": runner.search.population,
        "elite": runner.search.elite, "iterations": runner.search.iterations }, "seed": runner.seed, "seeds": runner.seeds,
        "replan": runner.replan, "cmd_timeout": runner.cmd_timeout, "donors": runner.donors.len(),
        "only": args.opt.get("only"), "trainpool": args.opt.get("trainpool"),
    });
    let started = std::time::Instant::now();
    let rows = runner.run(&cases, jobs, threads, !args.flag("quiet"))?;
    let results = Results {
        suite: suite.label(),
        suite_checksum: suite.checksum.clone(),
        set: set.clone(),
        policy: policy_text,
        army: army_text,
        data_sha256: data_sha,
        config,
        shard: args.opt.get("shard").cloned(),
        case_key: Some(runner.case_key.clone()),
        rows,
    };
    let out = PathBuf::from(args.need("out")?);
    write_json(&out, &results)?;
    eprintln!("{} rows in {:.1}s -> {}", results.rows.len(), started.elapsed().as_secs_f64(), out.display());
    print_report(&[(out.display().to_string(), results)], Cluster::Base, eval::RESAMPLES)?;
    Ok(())
}

/// Writes every case of a set as the planner input `run` would send a cmd: planner, one CASE.json per base and
/// symmetry, named by the opaque case id, and the key that maps ids back to bases to a file outside the case folder.
/// Plans written back as PLANS/CASE.json are scored with --policy plans:PLANS --case-key KEY.json.
fn write_cases(args: &Args) -> Result<(), String> {
    let suite = Suite::load(&PathBuf::from(args.need("suite")?))?;
    let (data, _) = load_data(&PathBuf::from(args.need("data")?))?;
    let root = PathBuf::from(args.need("layouts")?);
    let set = args.need("set")?;
    let out = PathBuf::from(args.need("out")?);
    let key_path = PathBuf::from(args.need("key")?);
    if out.exists() && std::fs::read_dir(&out).map_err(|e| format!("{}: {e}", out.display()))?.next().is_some() {
        return Err(format!("{} is not empty; case files go into a new or empty folder", out.display()));
    }
    if key_path.exists() {
        return Err(format!("{} exists; the key file of earlier cases is not overwritten", key_path.display()));
    }
    // The folders the planner is given must keep away from the layouts root, and the key away from them: not in the
    // case folder or the training pool, nor in the folders holding them, which a planner can list.
    eval::check_planner_folder(&out, &root)?;
    if let Some(pool) = args.opt.get("trainpool") {
        eval::check_planner_folder(Path::new(pool), &root)?;
    }
    let key_at = eval::resolved(&key_path)?;
    let given = [Some(eval::resolved(&out)?), args.opt.get("trainpool").map(|p| eval::resolved(Path::new(p))).transpose()?];
    if given.iter().flatten().any(|d| key_at.starts_with(d.parent().unwrap_or(d))) {
        return Err(format!(
            "{} would put the case key where the planner reads; write it outside the folders that hold the \
                            case folder and the training pool",
            key_path.display()
        ));
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let army_text = args.opt.get("army").cloned().unwrap_or_default();
    let mut runner = eval::Runner::new(&data, &suite, &root, Policy::Plans(out.clone()), &army_text)?;
    runner.seed = args.num("seed", 1)?;
    if let Some(key) = args.opt.get("case-key") {
        runner.case_key = eval::read_case_key(key)?;
    }
    let pool = match args.opt.get("trainpool") {
        Some(pool) => PoolDir::open(&suite, Path::new(pool))?,
        None => {
            eval::write_trainpool(&suite, &root, &out.join("trainpool"))?;
            PoolDir::open(&suite, &out.join("trainpool"))?
        }
    };
    let pool_dir = pool.path.clone();
    runner.trainpool = Some(pool);
    let cases = eval::cases(&suite, &set, None, args.opt.get("only").map(String::as_str))?;
    // Files are written in the run's shuffled order, so their timestamps do not follow the suite's base order.
    for i in eval::visit_order(cases.len(), &runner.case_key) {
        let case = &cases[i];
        let full = suite.load_base(&root, &case.base)?;
        write_json(&out.join(format!("{}.json", runner.case_id(case))), &runner.case_input_for(case, &full)?)?;
    }
    write_json(
        &key_path,
        &json!({ "case_key": runner.case_key, "suite": suite.label(), "suite_checksum": suite.checksum,
                                   "set": set, "seed": runner.seed, "cases": cases.len() }),
    )?;
    println!(
        "{} cases of {} written to {} (training pool {}); case key in {} (keep it from the planner); write plans as \
              PLANS/CASE.json (same names) and run --policy plans:PLANS --case-key {}",
        cases.len(),
        set,
        out.display(),
        pool_dir.display(),
        key_path.display(),
        key_path.display()
    );
    Ok(())
}

fn ci(e: &Value, scale: f64, prec: usize) -> String {
    let f = |k: &str| e[k].as_f64().unwrap_or(f64::NAN) * scale;
    format!("{:.p$} [{:.p$},{:.p$}]", f("mean"), f("lo"), f("hi"), p = prec)
}

fn signed_ci(e: &Value, scale: f64, prec: usize) -> String {
    let f = |k: &str| e[k].as_f64().unwrap_or(f64::NAN) * scale;
    format!("{:+.p$} [{:+.p$},{:+.p$}]", f("mean"), f("lo"), f("hi"), p = prec)
}

/// Metrics shown in tables: name, label, scale and decimals.
const SHOWN: [(&str, &str, f64, usize); 6] = [
    ("stars", "stars", 1.0, 2),
    ("three_star", "3-star %", 100.0, 1),
    ("two_star_plus", ">=2-star %", 100.0, 1),
    ("zero_star", "0-star %", 100.0, 1),
    ("percent", "destruction %", 1.0, 1),
    ("score", "score", 1.0, 1),
];

/// One table line per results file and set (two runs of one policy stay apart), from (label, results) pairs.
fn print_report(files: &[(String, Results)], by: Cluster, resamples: usize) -> Result<Value, String> {
    let mut groups: BTreeMap<(usize, String), (&str, &str, Vec<&Row>)> = BTreeMap::new();
    let mut suites: BTreeMap<String, String> = BTreeMap::new();
    for (i, (label, f)) in files.iter().enumerate() {
        suites.insert(f.suite_checksum.clone(), f.suite.clone());
        for r in &f.rows {
            groups.entry((i, r.set.clone())).or_insert_with(|| (label.as_str(), f.policy.as_str(), Vec::new())).2.push(r);
        }
    }
    if suites.len() > 1 {
        eprintln!("coceval: warning: results come from {} different suites", suites.len());
    }
    println!(
        "{:28} {:12} {:>5} {:>5} {:>4} {}  file",
        "policy",
        "set",
        "bases",
        "rows",
        "inv",
        SHOWN.iter().map(|(_, l, _, _)| format!("{l:>22}")).collect::<String>()
    );
    let mut out = Vec::new();
    for ((_, set), (label, policy, rows)) in &groups {
        let s = eval::summarize(rows, by, resamples);
        let cells: String = SHOWN.iter().map(|(k, _, scale, p)| format!("{:>22}", ci(&s["metrics"][*k], *scale, *p))).collect();
        let count = |k: &str| s[k].as_u64().unwrap_or(0);
        let shown = if policy.chars().count() > 28 { format!("{}...", policy.chars().take(25).collect::<String>()) } else { policy.to_string() };
        println!("{shown:28} {:12} {:>5} {:>5} {:>4} {cells}  {label}", set, count("bases"), count("rows"), count("invalid_rows"));
        out.push(json!({ "file": label, "policy": policy, "set": set, "summary": s }));
    }
    let timing: Vec<String> = out
        .iter()
        .map(|o| {
            let s = &o["summary"];
            format!(
                "{} {}: {:.2} s and {} battles per plan",
                o["policy"].as_str().unwrap_or(""),
                o["set"].as_str().unwrap_or(""),
                s["mean_policy_seconds"].as_f64().unwrap_or(f64::NAN),
                s["mean_policy_battles"].as_f64().map_or("?".into(), |b| format!("{b:.0}"))
            )
        })
        .collect();
    println!("policy cost: {}", timing.join("; "));
    println!(
        "means over bases (rows averaged within a base); [95% CI] from {resamples} bootstrap resamples of {}",
        if by == Cluster::Base { "bases" } else { "near-copy groups" }
    );
    Ok(json!({ "cluster": if by == Cluster::Base { "base" } else { "group" }, "resamples": resamples, "suites": suites, "groups": out }))
}

fn report(args: &Args) -> Result<(), String> {
    if args.positional.is_empty() {
        return Err("usage: coceval report RESULTS.json... [--out SUMMARY.json]".into());
    }
    let files: Vec<(String, Results)> =
        args.positional.iter().map(|p| Ok((p.clone(), Results::load(Path::new(p))?))).collect::<Result<_, String>>()?;
    let summary = print_report(&files, args.cluster()?, args.num("resamples", eval::RESAMPLES)?)?;
    if let Some(out) = args.opt.get("out") {
        write_json(Path::new(out), &summary)?;
    }
    Ok(())
}

fn compare(args: &Args) -> Result<(), String> {
    let [a, b] = args.positional.as_slice() else { return Err("usage: coceval compare A.json B.json [--out DIFF.json]".into()) };
    let (ra, rb) = (Results::load(Path::new(a))?, Results::load(Path::new(b))?);
    if ra.suite_checksum != rb.suite_checksum {
        eprintln!("coceval: warning: A and B come from different suites ({} vs {})", ra.suite, rb.suite);
    }
    if ra.data_sha256 != rb.data_sha256 {
        eprintln!("coceval: warning: A and B were played with different exports");
    }
    if ra.army != rb.army {
        eprintln!("coceval: warning: A and B were checked against different loadouts ({} vs {})", ra.army, rb.army);
    }
    let by = args.cluster()?;
    let resamples = args.num("resamples", eval::RESAMPLES)?;
    let d = eval::compare(&ra.rows, &rb.rows, by, resamples)?;
    println!("A = {} ({}, {})\nB = {} ({}, {})", ra.policy, ra.set, a, rb.policy, rb.set, b);
    if d["only_a"] != json!(0) || d["only_b"] != json!(0) {
        eprintln!("coceval: warning: {} rows only in A and {} only in B are left out of the paired comparison", d["only_a"], d["only_b"]);
    }
    println!(
        "{} common rows (only in A {}, only in B {}) over {} bases in {} {}",
        d["common_rows"],
        d["only_a"],
        d["only_b"],
        d["bases"],
        d["clusters"],
        if by == Cluster::Base { "clusters of one base" } else { "near-copy groups" }
    );
    println!("{:16} {:>9} {:>9} {:>26}", "metric", "A", "B", "B - A [95% CI]");
    for (k, label, scale, p) in SHOWN.iter().chain([("invalid", "invalid %", 100.0, 1)].iter()) {
        let m = &d["metrics"][*k];
        let v = |s: &str| m[s].as_f64().unwrap_or(f64::NAN) * scale;
        println!("{label:16} {:>9.p$} {:>9.p$} {:>26}", v("a"), v("b"), signed_ci(&m["b_minus_a"], *scale, *p), p = *p);
    }
    println!(
        "B better on {} {}, A better on {}, tied on {} (mean 100 x stars + percent over common rows)",
        d["b_better"],
        if by == Cluster::Base { "bases" } else { "groups" },
        d["a_better"],
        d["tied"]
    );
    if let Some(out) = args.opt.get("out") {
        write_json(
            Path::new(out),
            &json!({ "a": { "file": a, "policy": ra.policy, "set": ra.set }, "b": { "file": b, "policy": rb.policy, "set": rb.set },
                                           "cluster": if by == Cluster::Base { "base" } else { "group" }, "resamples": resamples, "diff": d }),
        )?;
    }
    Ok(())
}

/// Plays fixed plans on every symmetry of each base, moving the plan with the base, and reports how far outcomes
/// spread. A perfectly symmetric simulator would give identical outcomes; tie-breaking by order does not.
fn symcheck(args: &Args) -> Result<(), String> {
    let suite = Suite::load(&PathBuf::from(args.need("suite")?))?;
    let (data, _) = load_data(&PathBuf::from(args.need("data")?))?;
    let root = PathBuf::from(args.need("layouts")?);
    let set = suite.set(&args.need("set")?)?.clone();
    // The troops to play: required, no army is chosen by default.
    let army = plan::parse_army(&args.need("army")?)?;
    let random = args.num("random", 2usize)?;
    let threads = args.num("threads", threads_default())?;
    // Jobs: (base, plan) pairs; each plays the plan on all 8 symmetries.
    let mut jobs = Vec::new();
    for base in &set.bases {
        let full = suite.load_base(&root, base)?;
        let zone = DeployZone::new(&data, &plan::scouted(&data, &full));
        let mut plans: Vec<(String, cocsim::battle::Plan)> =
            [0.5, 1.5, 2.5, 3.5].iter().map(|&s| (format!("side {s}"), eval::one_drop(&army, &zone, s))).collect();
        let mut rng = Rng::new(eval::case_seed(7, &base.key(), Sym::IDENTITY, None));
        for k in 0..random {
            let genes = (0..army.len() * 3 * GENES_PER_GROUP)
                .map(|g| match g % GENES_PER_GROUP {
                    0 => rng.uniform() * 4.0,
                    1 => rng.uniform() * MAX_DROP_TICK / 3.0,
                    _ => rng.normal(),
                })
                .collect();
            plans.push((format!("random {k}"), plan::decode(&Genome(genes), &army, 3, &zone)));
        }
        for (name, p) in plans {
            jobs.push((base.clone(), full.clone(), name, p));
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((base, full, name, p)) = jobs.get(i) else { break };
                let mut outcomes = Vec::new();
                for sym in Sym::all() {
                    let layout: Layout = full.transformed(&data, sym);
                    let moved = sym.plan(p);
                    let legal = eval::check_plan(&data, &moved, Some(&army), &DeployZone::new(&data, &plan::scouted(&data, &layout))).is_ok();
                    let o = eval::play(&data, &layout, &moved, 0).and_then(|r| r.map_err(|e| e.to_string()));
                    outcomes.push((sym, legal, o.map(|(o, _)| (o.stars, o.percent))));
                }
                results.lock().unwrap().push((i, base.key(), name.clone(), outcomes));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);
    let (mut identical, mut same_stars, mut illegal, mut ranges, mut deltas) = (0, 0, 0, Vec::new(), Vec::new());
    let mut rows = Vec::new();
    println!("{:24} {:10} {}", "base", "plan", Sym::all().map(|s| format!("{:>10}", s.name())).collect::<String>());
    for (_, key, name, outcomes) in &results {
        let mut cells = String::new();
        let mut got = Vec::new();
        for (sym, legal, o) in outcomes {
            let (stars, percent) = o.clone()?;
            illegal += !legal as usize;
            got.push((stars, percent));
            cells += &format!("{:>10}", format!("{stars}* {percent}%{}", if *legal { "" } else { "!" }));
            rows.push(json!({ "base": key, "plan": name, "sym": sym.index(), "stars": stars, "percent": percent, "legal": legal }));
        }
        let (lo, hi) = (got.iter().map(|g| g.1).min().unwrap(), got.iter().map(|g| g.1).max().unwrap());
        identical += got.iter().all(|g| *g == got[0]) as usize;
        same_stars += got.iter().all(|g| g.0 == got[0].0) as usize;
        ranges.push((hi - lo) as f64);
        deltas.extend(got[1..].iter().map(|g| (g.1 as f64 - got[0].1 as f64).abs()));
        println!("{key:24} {name:10} {cells}");
    }
    let n = results.len().max(1) as f64;
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let max = |v: &[f64]| v.iter().cloned().fold(0.0, f64::max);
    let summary = json!({
        "pairs": results.len(), "identical_all_8": identical, "same_stars_all_8": same_stars,
        "mean_percent_range": mean(&ranges), "max_percent_range": max(&ranges),
        "mean_abs_percent_change_vs_identity": mean(&deltas), "illegal_moved_plans": illegal,
    });
    println!(
        "{} base-plan pairs x 8 symmetries: identical outcome on all 8 in {:.0}%, same stars in {:.0}%; destruction range \
              mean {:.1} max {:.0} points; mean |change| vs identity {:.1} points; {} moved plans illegal (marked !)",
        results.len(),
        identical as f64 / n * 100.0,
        same_stars as f64 / n * 100.0,
        mean(&ranges),
        max(&ranges),
        mean(&deltas),
        illegal
    );
    if let Some(out) = args.opt.get("out") {
        write_json(Path::new(out), &json!({ "suite": suite.label(), "army": args.opt.get("army"), "summary": summary, "rows": rows }))?;
    }
    Ok(())
}
