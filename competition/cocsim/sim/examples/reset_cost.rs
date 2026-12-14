//! cargo run --release --example reset_cost -- EXPORT.json BASE.json PLAN.json [N]
//! Cost of a fresh battle (Battle::new + schedule) against cloning a set-up template, and that both run the same.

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
    let n: usize = args.get(3).map_or(2000, |s| s.parse().unwrap());
    let fresh = || {
        let mut b = Battle::new(&data, &layout).unwrap();
        b.schedule(&data, &plan).unwrap();
        b
    };
    let start = Instant::now();
    let mut keep = 0;
    for _ in 0..n {
        keep += fresh().troops.len();
    }
    let new_us = start.elapsed().as_secs_f64() * 1e6 / n as f64;
    let template = fresh();
    let start = Instant::now();
    for _ in 0..n {
        keep += template.clone().troops.len();
    }
    let clone_us = start.elapsed().as_secs_f64() * 1e6 / n as f64;
    let mut warm = template.clone();
    for _ in 0..600 {
        warm.step();
    }
    let start = Instant::now();
    for _ in 0..n {
        keep += warm.clone().troops.len();
    }
    let warm_us = start.elapsed().as_secs_f64() * 1e6 / n as f64;
    let same = fresh().run().events == template.clone().run().events;
    println!("new+schedule {new_us:.1} us, clone of template {clone_us:.1} us, clone at tick 600 {warm_us:.1} us; same outcome: {same} ({keep})");
}
