//! Prints dyno sheets for a few reference designs.
use engineng_core::{design::*, physics::peaks, sim::simulate};
fn main() {
    let na = EngineDesign::default();
    let turbo = EngineDesign { name: "2.0 turbo".into(), compression: 9.3, internals: Internals::Forged, lambda: 0.85, redline_rpm: 6800.0,
        intake_duration: 232.0, exhaust_duration: 230.0,
        induction: Induction::Turbo { boost_psi: 18.0, size: 0.4, intercooler: 0.75 }, ..na.clone() };
    let v8 = EngineDesign { name: "5.7 pushrod V8".into(), layout: Layout::V, cylinders: 8, bore_mm: 101.6, stroke_mm: 88.4, rod_mm: 145.0, compression: 9.5,
        valves_per_cyl: 2, intake_valve_mm: 49.3, exhaust_valve_mm: 38.1, lift_mm: 11.0, intake_duration: 256.0, exhaust_duration: 262.0, intake_center: 110.0,
        exhaust_center: 116.0, throttle_mm: 75.0, exhaust_mm: 85.0, runner_mm: 450.0, redline_rpm: 5800.0, idle_rpm: 700.0, fuel: Fuel::Gasoline91, block: Material::Iron, ..na.clone() };
    let diesel = EngineDesign { name: "2.0 TDI".into(), fuel: Fuel::Diesel, lambda: 1.45, compression: 17.0, redline_rpm: 4600.0, internals: Internals::Forged, intake_duration: 215.0, exhaust_duration: 220.0,
        bore_mm: 81.0, stroke_mm: 95.5, intake_valve_mm: 28.0, exhaust_valve_mm: 25.0, induction: Induction::Turbo { boost_psi: 22.0, size: 0.1, intercooler: 0.75 }, ..na.clone() };
    let bike = EngineDesign { name: "1.0 superbike".into(), bore_mm: 78.0, stroke_mm: 52.2, rod_mm: 104.0, compression: 13.0, intake_valve_mm: 31.0, exhaust_valve_mm: 25.0, lift_mm: 9.5, intake_duration: 282.0, exhaust_duration: 270.0,
        intake_center: 105.0, runner_mm: 230.0, throttle_mm: 90.0, exhaust_mm: 60.0, redline_rpm: 13500.0, idle_rpm: 1200.0, internals: Internals::Forged, ..na.clone() };
    for d in [na, turbo, v8, diesel, bike] {
        let t = std::time::Instant::now();
        let r = simulate(&d).unwrap();
        let (tq, tr, kw, kr) = peaks(&r.curve(), d.redline_rpm).unwrap();
        println!("\n{}: {:.2} L, {tq:.0} Nm @ {tr:.0}, {kw:.0} kW ({:.0} hp) @ {kr:.0}  [{:?}]", d.name, d.displacement_l(), kw * 1.341, t.elapsed());
        println!("  fric {:.1} + {:.4}w, inertia {:.3}", r.static_friction, r.dynamic_friction, r.inertia);
        for p in r.points.iter().step_by(if d.redline_rpm > 9000.0 { 4 } else { 3 }) {
            println!("  {:5.0} rpm {:6.1} Nm  VE {:.2} boost {:4.1} pk {:5.1} bar ca50 {:4.1} eff {:.3} Tex {:4.0} fr {:.0} {}", p.rpm, p.torque, p.ve, p.boost_psi, p.peak_bar, p.ca50, p.efficiency, p.exhaust_k, p.friction_torque, if p.knocking { "KNOCK" } else { "" });
        }
        r.warnings.iter().for_each(|w| println!("  ! {w}"));
    }
}
