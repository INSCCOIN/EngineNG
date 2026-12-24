//! Stress test: `corpus DIR...` scans unpacked mods, then transplants every
//! engine and gearbox into every host and checks the generated parts.
use engineng_core::{jbeam, scan::*, transplant::*};
use serde_json::Value;
use std::collections::BTreeMap;

fn main() {
    let sources = std::env::args().skip(1)
        .map(|p| Source { label: p.rsplit('/').next().unwrap().into(), path: p.into(), is_mod: true }).collect();
    let t = std::time::Instant::now();
    let c = scan_sources(sources, |_, _| {});
    println!("{} parts, {} problems, {:?}", c.parts.len(), c.problems.len(), t.elapsed());
    c.problems.iter().for_each(|p| println!("  problem: {p}"));
    let mut kinds = BTreeMap::new();
    c.parts.iter().filter_map(|p| p.kind).for_each(|k| *kinds.entry(k).or_insert(0) += 1);
    println!("{kinds:?}");
    let (mut fits, mut errs, mut bad) = (BTreeMap::new(), BTreeMap::new(), 0);
    for k in [Kind::Engine, Kind::Transmission] {
        let hs = hosts(&c, k);
        for p in &hs {
            println!("  {:<11} {:<34} {}", p.namespace, p.name, p.spec);
            let d = match donor_from_part(&c, p) {
                Ok(d) => d,
                Err(e) => { *errs.entry(e).or_insert(0) += 1; continue }
            };
            for h in &hs {
                let g = graft(&c, h, &d).unwrap();
                *fits.entry(format!("{k:?} {:?}", g.fit)).or_insert(0) += 1;
                if g.fit == Fit::Unsupported { continue }
                let all = Value::Object(g.parts.clone());
                let mut fail = |m: String| { bad += 1; if bad < 10 { println!("BAD {} <- {}: {m}", h.name, p.name) } };
                if jbeam::parse(&jbeam::to_string(&all)).ok() != Some(all) { fail("round trip".into()) }
                for (n, b) in &g.parts {
                    if b.is_null() { fail(format!("{n} is null")); continue }
                    for s in slots(b) {
                        if s.default.starts_with("engineng_") {
                            match g.parts.get(&s.default) {
                                Some(x) if s.allow.iter().any(|a| x["slotType"] == **a) => {}
                                _ => fail(format!("{n}: slot {} default {} does not fit", s.name, s.default)),
                            }
                        }
                    }
                }
                let m = &g.parts[&g.part];
                if m.get("nodes") != h.body().get("nodes") || m.get("beams") != h.body().get("beams") { fail("structure changed".into()) }
            }
        }
    }
    println!("{fits:?}\ndonor errors: {errs:?}\nbad: {bad}");
    std::process::exit((bad > 0) as i32);
}
