//! cargo run --release --example bench -- EXPORT.json BASE.json PLAN.json [BATTLES]
//! Battles per second on one core, with the data loaded once.

use cocsim::battle::{Battle, Plan};
use cocsim::data::GameData;
use cocsim::layout::Layout;
use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::load(Path::new(&args[0])).unwrap();
    let layout = Layout::load(Path::new(&args[1])).unwrap();
    let plan: Plan = serde_json::from_str(&std::fs::read_to_string(&args[2]).unwrap()).unwrap();
    let n: usize = args.get(3).map_or(200, |s| s.parse().unwrap());
    let start = Instant::now();
    let mut ticks = 0;
    for _ in 0..n {
        let mut battle = Battle::new(&data, &layout).unwrap();
        battle.schedule(&data, &plan).unwrap();
        ticks += battle.run().ticks;
    }
    let secs = start.elapsed().as_secs_f64();
    println!("{n} battles in {secs:.2}s: {:.0} battles/s, {:.1} ms each, {} ticks each", n as f64 / secs, secs * 1000.0 / n as f64, ticks / n as i64);
}
