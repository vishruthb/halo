//! Rotation symmetry check: plays (base, plan) pairs under the grid's eight symmetries, the plan moved with the base
//! (Layout::transformed, Sym::plan), and reports where outcomes differ; `--diff` runs the identity and one symmetry in
//! lockstep and prints the first tick at which their states stop matching (positions mapped through the symmetry).
//!
//!   cargo run --release --example symdiff -- EXPORT.json POOL TEACHER.jsonl [--seed 0] [--only SLUG] [--out OUT.json]
//!   cargo run --release --example symdiff -- EXPORT.json POOL TEACHER.jsonl --only SLUG --diff SYM [--against SYM]
//!
//! POOL is a trainpool folder (SOURCE/SLUG.json); TEACHER.jsonl holds {"base": "SOURCE/SLUG.json", "plan": ...} lines,
//! as modal/teacher.py writes them. A plan file (a battle Plan, or a cocplan report with one under "plan") may be
//! given instead with --plan PLAN.json --base BASE.json.

use cocsim::battle::{play_plan, Battle, Event, Plan};
use cocsim::data::GameData;
use cocsim::eval::Sym;
use cocsim::geom::Pos;
use cocsim::layout::Layout;
use cocsim::rules::TILE;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn main() {
    if let Err(e) = run() {
        eprintln!("symdiff: {e}");
        std::process::exit(1);
    }
}

/// `--watch KEY --from TICK`: state lines whose key starts with KEY, printed every tick from TICK on (lockstep).
static WATCH: std::sync::OnceLock<(String, i64)> = std::sync::OnceLock::new();

struct Case {
    base: String,
    layout: Layout,
    plan: Plan,
}

fn run() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.iter().position(|a| a == "--first").map(|i| args.remove(i)).is_some();
    let mut opt = |name: &str| -> Option<String> {
        let i = args.iter().position(|a| a == name)?;
        let v = args.get(i + 1).cloned();
        args.drain(i..(i + 2).min(args.len()));
        v
    };
    let seed: u64 = opt("--seed").map_or(Ok(0), |s| s.parse().map_err(|e| format!("--seed: {e}")))?;
    let only = opt("--only");
    let out = opt("--out");
    let diff: Option<u8> = opt("--diff").map(|s| s.parse().map_err(|e| format!("--diff: {e}"))).transpose()?;
    let against: u8 = opt("--against").map_or(Ok(0), |s| s.parse().map_err(|e| format!("--against: {e}")))?;
    let plan_file = opt("--plan");
    let base_file = opt("--base");
    let limit: usize = opt("--limit").map_or(Ok(12), |s| s.parse().map_err(|e| format!("--limit: {e}")))?;
    let watch = opt("--watch");
    let from: i64 = opt("--from").map_or(Ok(0), |s| s.parse().map_err(|e| format!("--from: {e}")))?;
    let threads: usize = opt("--threads").map_or(Ok(8), |s| s.parse().map_err(|e| format!("--threads: {e}")))?;
    let data = GameData::load(Path::new(args.first().ok_or("usage: symdiff EXPORT POOL TEACHER.jsonl ...")?))?;
    let mut cases = Vec::new();
    if let (Some(p), Some(b)) = (&plan_file, &base_file) {
        cases.push(Case { base: b.clone(), layout: Layout::load(Path::new(b))?, plan: read_plan(Path::new(p))? });
    } else {
        let pool = PathBuf::from(args.get(1).ok_or("POOL missing")?);
        let teacher = std::fs::read_to_string(args.get(2).ok_or("TEACHER.jsonl missing")?).map_err(|e| e.to_string())?;
        for line in teacher.lines().filter(|l| !l.trim().is_empty()) {
            let rec: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
            let base = rec["base"].as_str().ok_or("record without base")?.to_string();
            if only.as_deref().is_some_and(|o| !base.contains(o)) {
                continue;
            }
            let layout = Layout::load(&pool.join(&base))?;
            let plan: Plan = serde_json::from_value(rec["plan"].clone()).map_err(|e| format!("{base}: {e}"))?;
            cases.push(Case { base, layout, plan });
        }
    }
    if let Some(k) = diff {
        let case = cases.first().ok_or("no case")?;
        if let Some(w) = &watch {
            WATCH.set((w.clone(), from)).unwrap();
        }
        print!("{}", lockstep(&data, case, Sym::new(against)?, Sym::new(k)?, seed, limit, false)?);
        return Ok(());
    }
    if first {
        // One line per (case, symmetry): where the symmetry first departs from the identity.
        let jobs: Vec<(usize, u8)> = (0..cases.len()).flat_map(|c| (1..8).map(move |k| (c, k))).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let lines = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..threads.max(1) {
                s.spawn(|| loop {
                    let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(c, k)) = jobs.get(j) else { break };
                    let line = lockstep(&data, &cases[c], Sym::IDENTITY, Sym::new(k).unwrap(), seed, 1, true).unwrap_or_else(|e| e);
                    lines.lock().unwrap().push((j, line));
                });
            }
        });
        let mut lines = lines.into_inner().unwrap();
        lines.sort();
        for (_, l) in lines {
            println!("{l}");
        }
        return Ok(());
    }
    summary(&data, &cases, seed, threads, out.as_deref())
}

fn read_plan(path: &Path) -> Result<Plan, String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let v = if v.get("plan").is_some() { v["plan"].clone() } else { v };
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// Stars and percent of every case under every symmetry, and how many cases agree on all eight.
fn summary(data: &GameData, cases: &[Case], seed: u64, threads: usize, out: Option<&str>) -> Result<(), String> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(case) = cases.get(i) else { break };
                let got: Vec<Result<(u32, u32), String>> = Sym::all()
                    .map(|sym| {
                        let layout = case.layout.transformed(data, sym);
                        play_plan(data, &layout, &sym.plan(&case.plan), Some(seed)).map(|(o, _)| (o.stars, o.percent))
                    })
                    .collect();
                results.lock().unwrap().push((i, got));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);
    let (mut same_both, mut same_stars, mut spreads) = (0usize, 0usize, Vec::new());
    let mut rows = Vec::new();
    for (i, got) in &results {
        let got: Vec<(u32, u32)> = got.iter().cloned().collect::<Result<_, _>>()?;
        let (lo, hi) = (got.iter().map(|g| g.1).min().unwrap(), got.iter().map(|g| g.1).max().unwrap());
        same_both += got.iter().all(|g| *g == got[0]) as usize;
        same_stars += got.iter().all(|g| g.0 == got[0].0) as usize;
        spreads.push((hi - lo) as f64);
        println!("{:32} {}", cases[*i].base, got.iter().map(|(s, p)| format!("{s}*{p:>4}%")).collect::<Vec<_>>().join("  "));
        rows.push(json!({ "base": cases[*i].base, "syms": got }));
    }
    let n = results.len();
    let mean = spreads.iter().sum::<f64>() / n.max(1) as f64;
    let summary = json!({ "cases": n, "same_stars_and_percent_all_8": same_both, "same_stars_all_8": same_stars,
                          "stars_differ": n - same_stars, "mean_percent_spread": mean });
    println!("{summary}");
    if let Some(out) = out {
        std::fs::write(out, serde_json::to_string_pretty(&json!({ "summary": summary, "rows": rows })).unwrap()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A position under the symmetry, in position units (exact: TILE is a power of two).
fn map(sym: Sym, p: Pos) -> Pos {
    let t = TILE as f64;
    let (x, y) = sym.point(p.x as f64 / t, p.y as f64 / t);
    Pos { x: (x * t).round() as i64, y: (y * t).round() as i64 }
}

fn fmt(p: Pos) -> String {
    format!("({:.3},{:.3})", p.x as f64 / TILE as f64, p.y as f64 / TILE as f64)
}

/// The battle's state as identity-frame text lines, keyed so two battles can be compared line by line.
fn state(b: &Battle, back: Sym) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    for (i, t) in b.troops.iter().enumerate() {
        lines.push((
            format!("troop {i} {}", t.spec.name),
            format!("alive {} hp {} pos {} target {:?} wall {:?} foe {:?}", t.alive, t.hp, fmt(map(back, t.pos)), t.target, t.wall, t.foe),
        ));
    }
    for (i, d) in b.defenders.iter().enumerate() {
        lines.push((
            format!("defender {i} {}", d.spec.name),
            format!("alive {} hp {} pos {} appears {:?}", d.alive, d.hp, fmt(map(back, d.pos)), d.appears),
        ));
    }
    for (i, x) in b.buildings.iter().enumerate() {
        lines.push((format!("building {i} {}", x.spec.name), format!("alive {} hp {}", x.alive, x.hp)));
    }
    for (i, x) in b.traps.iter().enumerate() {
        lines.push((format!("trap {i} {}", x.spec.name), format!("armed {}", x.armed)));
    }
    for (i, e) in b.events.iter().enumerate() {
        let e = match e {
            Event::SpellCast { tick, spell, x, y, source } => {
                let (x, y) = back.point(*x, *y);
                format!("SpellCast {tick} {spell} ({x:.3},{y:.3}) {source:?}")
            }
            other => format!("{other:?}"),
        };
        lines.push((format!("event {i}"), e));
    }
    lines
}

/// Runs the plan on the base under `a` and under `b` side by side and prints the first tick their states differ.
fn lockstep(data: &GameData, case: &Case, a: Sym, b: Sym, seed: u64, limit: usize, brief: bool) -> Result<String, String> {
    use std::fmt::Write;
    let mut o = String::new();
    let make = |sym: Sym| -> Result<Battle, String> {
        let layout = case.layout.transformed(data, sym);
        let mut battle = Battle::new(data, &layout)?;
        battle.seed(seed);
        battle.schedule(data, &Plan { seed: Some(seed), ..sym.plan(&case.plan) })?;
        Ok(battle)
    };
    let (mut x, mut y) = (make(a)?, make(b)?);
    let finish = |mut z: Battle| {
        while !z.finished() {
            z.step();
        }
        let r = z.outcome();
        (r.stars, r.percent)
    };
    let (ia, ib) = (a.inverse(), b.inverse());
    let mut before: Vec<(String, String)> = Vec::new();
    while !x.finished() && !y.finished() {
        let (sx, sy) = (state(&x, ia), state(&y, ib));
        if let Some((w, _)) = WATCH.get().filter(|(_, f)| x.tick >= *f) {
            for (l, r) in sx.iter().zip(&sy).filter(|(l, _)| l.0.starts_with(w.as_str())) {
                writeln!(o, "  t{} {}: {} | {}", x.tick, l.0, l.1, r.1).unwrap();
            }
        }
        if sx != sy && brief {
            let k = (0..sx.len().max(sy.len())).find(|&k| sx.get(k) != sy.get(k)).unwrap();
            let (l, r) = (sx.get(k), sy.get(k));
            let prev = l.and_then(|l| before.iter().find(|p| p.0 == l.0)).map_or("-", |p| p.1.as_str());
            let line = format!("{}\t{}\t{}\t{}\t{}\t{}\t{}", case.base, b.name(), x.tick, l.or(r).map_or("", |v| v.0.as_str()), prev,
                     l.map_or("-", |v| v.1.as_str()), r.map_or("-", |v| v.1.as_str()));
            let (fx, fy) = (finish(x), finish(y));
            writeln!(o, "{line}\t{}\t{fx:?}\t{fy:?}", if fx == fy { "same-outcome" } else { "outcome-differs" }).unwrap();
            return Ok(o);
        }
        if sx != sy {
            writeln!(o, "{}: {} and {} first differ at tick {} (state after tick {})", case.base, a.name(), b.name(), x.tick, x.tick - 1).unwrap();
            let mut shown = 0;
            let len = sx.len().max(sy.len());
            for k in 0..len {
                let (l, r) = (sx.get(k), sy.get(k));
                if l != r {
                    let prev = l.and_then(|l| before.iter().find(|p| p.0 == l.0));
                    writeln!(o, "  {}", l.or(r).map_or("", |v| v.0.as_str())).unwrap();
                    if let Some(p) = prev {
                        writeln!(o, "    before    {}", p.1).unwrap();
                    }
                    writeln!(o, "    {:9} {}", a.name(), l.map_or("-", |v| v.1.as_str())).unwrap();
                    writeln!(o, "    {:9} {}", b.name(), r.map_or("-", |v| v.1.as_str())).unwrap();
                    shown += 1;
                    if shown >= limit {
                        break;
                    }
                }
            }
            let (ox, oy) = (x.outcome(), y.outcome());
            writeln!(o, "  outcomes: {} {:?}, {} {:?} (percent at divergence {} / {})", a.name(), finish(x), b.name(), finish(y), ox.percent, oy.percent).unwrap();
            return Ok(o);
        }
        before = sx;
        x.step();
        y.step();
    }
    let r = (x.outcome(), y.outcome());
    if brief {
        writeln!(o, "{}\t{}\tsame", case.base, b.name()).unwrap();
        return Ok(o);
    }
    writeln!(o, "{}: {} and {} never differ ({}* {}%)", case.base, a.name(), b.name(), r.0.stars, r.0.percent).unwrap();
    Ok(o)
}
