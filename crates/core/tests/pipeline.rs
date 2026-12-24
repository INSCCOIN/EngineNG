use engineng_core::{design::*, jbeam, physics, scan::*, sim, transplant::*, writer};
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;

const COMPACT: &str = r#"{
"compact_engine_16": {
  "information":{"authors":"t","name":"1.6L I4","value":900}
  "slotType":"compact_engine",
  "slots":[["type","default","description"]
    ["compact_intake","compact_intake_turbo","Intake",{"coreSlot":true}],
    ["compact_transmission","compact_transmission_5M","Transmission"],
    ["compact_radiator","compact_radiator","Radiator"]],
  "powertrain":[["type","name","inputName","inputIndex"],["combustionEngine","mainEngine","dummy",0]],
  "mainEngine":{"torque":[["rpm","torque"],[0,0],[3000,140],[6000,120]], "inertia":0.1, "friction":10,
    "torqueReactionNodes:":["e1","e2","e3"], "radiator":{"[engineGroup]:":["radiator"]},
    "energyStorage":"mainTank","requiredEnergyType":"gasoline","soundConfig":"soundConfig"},
  "soundConfig":{"sampleName":"I4"},
  "vehicleController":{"highShiftDownRPM":[0,0,0,3000],"clutchLaunchStartRPM":1500,"keepMe":1},
  "nodes":[["id","posX","posY","posZ"],{"nodeWeight":17},["e1",0,0,0],["e2",0,1,0],["e3",1,0,0]],
},
"compact_intake_turbo":{"slotType":"compact_intake","information":{"name":"Turbo"},
  "variables":[["name","type","unit","category","default","min","max","title","description"],["$wg","range","psi","Engine",9,1,20,"Boost","b"]],
  "turbocharger":{"wastegateStart":"$wg","pressurePSI":[[0,-3],[90000,9]]},
  "mainEngine":{"turbocharger":"turbocharger","breakTriggerBeam":"engine"},
  "nodes":[["id","posX","posY","posZ"],["turbo",0,0,1]]},
"compact_transmission_5M":{"slotType":"compact_transmission","information":{"name":"5-speed"},
  "powertrain":[["type","name","inputName","inputIndex"],["frictionClutch","clutch","mainEngine",1],["manualGearbox","gearbox","clutch",1]],
  "gearbox":{"gearRatios":[-3,0,3.5,2,1.4,1,0.8],"gearboxNode:":"tra1"}, "mainEngine":{"$+inertia":0.02}},
"compact_radiator":{"slotType":"compact_radiator","information":{"name":"Radiator"},"mainEngine":{"radiator":{"x":1}}}
}"#;

const COUPE: &str = r#"{
"coupe_engine_v8": {
  "information":{"authors":"Someone","name":"5.0L V8","value":4000},
  "slotType":["coupe_engine","coupe_engine_b"],
  "slots2":[["name","allowTypes","denyTypes","default","description"],
    ["coupe_ecu",["coupe_ecu"],[],"coupe_ecu_std","ECU",{"coreSlot":true}],
    ["coupe_gearbox",["coupe_gearbox"],[],"coupe_gearbox_6","Gearbox"]],
  "powertrain":[["type","name","inputName","inputIndex"],["combustionEngine","mainEngine","dummy",0]],
  "mainEngine":{"torque":[["rpm","torque"],[0,0],[4000,480],[6500,400]],"torqueReactionNodes:":["v1","v2","v3"],
    "requiredEnergyType":"gasoline","soundConfig":"soundConfig"},
  "soundConfig":{"sampleName":"V8"}
},
"coupe_ecu_std":{"slotType":"coupe_ecu","mainEngine":{"revLimiterRPM":6800,"$*idleRPM":2}},
"coupe_gearbox_6":{"slotType":"coupe_gearbox","information":{"name":"6-speed"},
  "variables":[["name","type","unit","category","default","min","max","title","description"],["$g1","range",":1","T",3.1,1,5,"1st","x"]],
  "powertrain":[["type","name","inputName","inputIndex"],["manualGearbox","gearbox","clutch",1]],
  "gearbox":{"gearRatios":[-3,0,"$g1",2,1.5,1.2,1,0.7]}}
}"#;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("engineng_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn zip_of(path: &std::path::Path, files: &[(&str, &str)]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (n, t) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(t.as_bytes()).unwrap();
    }
    z.finish().unwrap();
}

fn install(name: &str) -> (engineng_core::install::Paths, Catalog) {
    let d = tmp(name);
    let v = d.join("game/content/vehicles");
    zip_of(&v.join("compact.zip"), &[
        ("vehicles/compact/engine.jbeam", COMPACT),
        ("vehicles/compact/info.json", r#"{"Name":"Compact","Brand":"Test"}"#),
        ("vehicles/../evil/x.jbeam", COMPACT),
        ("vehicles/compact/broken.jbeam", "{\"a\": ?"),
    ]);
    zip_of(&d.join("user/mods/coupe.zip"), &[("vehicles/coupe/engine.jbeam", COUPE)]);
    let p = engineng_core::install::Paths { game: Some(d.join("game")), user: Some(d.join("user")) };
    let c = scan(&p, |_, _| {});
    (p, c)
}

#[test]
fn scans_and_resolves() {
    let (_, c) = install("scan");
    assert_eq!(c.problems.len(), 1, "{:?}", c.problems);
    assert!(c.parts.iter().all(|p| p.namespace == "compact" || p.namespace == "coupe"));
    assert_eq!(c.vehicle_name("compact"), "Test Compact");
    let e = c.find("compact", "compact_engine_16").unwrap();
    assert_eq!(e.kind, Some(Kind::Engine));
    assert!(e.spec.contains("140 Nm") && e.spec.contains("turbocharger"), "{}", e.spec);
    let g = c.find("coupe", "coupe_gearbox_6").unwrap();
    assert!(g.spec.starts_with("6-speed manual: 3.10"), "{}", g.spec);
    let v8 = physics::resolve(&c, c.find("coupe", "coupe_engine_v8").unwrap()).unwrap();
    assert_eq!(v8.max_rpm(), Some(6800.0));
}

#[test]
fn swap_keeps_mounts_and_removes_old_power() {
    let (_, c) = install("swap");
    let host = c.find("compact", "compact_engine_16").unwrap();
    let donor = donor_from_part(&c, c.find("coupe", "coupe_engine_v8").unwrap()).unwrap();
    let g = graft(&c, host, &donor).unwrap();
    assert_eq!((g.fit, g.slot.as_str()), (Fit::Likely, "compact_engine"));
    let m = &g.parts[&g.part];
    let e = &m["mainEngine"];
    assert_eq!(e["torque"][2][1], 480);
    assert_eq!(e["revLimiterRPM"], 6800);
    assert_eq!(e["torqueReactionNodes:"][0], "e1");
    assert_eq!(m["nodes"], host.body()["nodes"]);
    assert_eq!(m["soundConfig"]["sampleName"], "V8");
    // Turbo intake became a private copy that keeps nodes but not boost.
    let intake = m["slots"][1][1].as_str().unwrap();
    assert_ne!(intake, "compact_intake_turbo");
    let i = &g.parts[intake];
    assert_eq!(i["slotType"], m["slots"][1][0]);
    assert!(i.get("turbocharger").is_none() && i.get("variables").is_none());
    assert!(i["mainEngine"].get("turbocharger").is_none());
    assert_eq!(i["mainEngine"]["breakTriggerBeam"], "engine");
    assert_eq!(i["nodes"][1][0], "turbo");
    // Gearbox and radiator slots are untouched.
    assert_eq!(m["slots"][2][1], "compact_transmission_5M");
    assert_eq!(m["slots"][3][1], "compact_radiator");
}

#[test]
fn slots2_and_turbo_donor() {
    let (_, c) = install("slots2");
    let host = c.find("coupe", "coupe_engine_v8").unwrap();
    let donor = donor_from_part(&c, c.find("compact", "compact_engine_16").unwrap()).unwrap();
    let g = graft(&c, host, &donor).unwrap();
    let m = &g.parts[&g.part];
    assert_eq!(m["turbocharger"]["wastegateStart"], "$wg");
    assert_eq!(m["variables"][1][0], "$wg");
    let row = &m["slots2"][1];
    assert_eq!(row[0], "coupe_ecu");
    assert_eq!(row[1][0], g.parts[row[3].as_str().unwrap()]["slotType"]);
    assert_eq!(m["slots2"][2][3], "coupe_gearbox_6");
}

#[test]
fn gearbox_swap_carries_sliders() {
    let (_, c) = install("gear");
    let host = c.find("compact", "compact_transmission_5M").unwrap();
    let donor = donor_from_part(&c, c.find("coupe", "coupe_gearbox_6").unwrap()).unwrap();
    let g = graft(&c, host, &donor).unwrap();
    assert_eq!(g.fit, Fit::Caution);
    let m = &g.parts[&g.part];
    assert_eq!(m["gearbox"]["gearRatios"].as_array().unwrap().len(), 8);
    assert_eq!(m["gearbox"]["gearboxNode:"], "tra1");
    assert_eq!(m["variables"][1][0], "$g1");
}

#[test]
fn design_builds_and_rebuild_cleans_up() {
    let (p, c) = install("build");
    let user = p.user.unwrap();
    let d = EngineDesign::default();
    let r = sim::simulate(&d).unwrap();
    let donor = donor_from_design(&d, &r);
    let hosts = ["compact_engine_16"].map(|n| c.find("compact", n).unwrap());
    let g = graft(&c, hosts[0], &donor).unwrap();
    let m = &g.parts[&g.part];
    assert_eq!(m["vehicleController"]["keepMe"], 1);
    assert!(m["vehicleController"].get("highShiftDownRPM").is_none());
    assert_eq!(m["soundConfig"]["sampleName"], "I4");
    assert!(m["mainEngine"].get("turbocharger").is_none());

    assert_eq!(writer::build(&user, &[g.clone()]).unwrap(), 1);
    let root = writer::mod_path(&user);
    let f = root.join("vehicles/compact/engineng/engineng_parts.jbeam");
    let back = jbeam::parse(&std::fs::read_to_string(&f).unwrap()).unwrap();
    assert_eq!(back, Value::Object(g.parts.clone()));
    // A file of the user's own in the folder survives; ours does not.
    std::fs::write(root.join("mine.txt"), "x").unwrap();
    writer::build(&user, &[]).unwrap();
    assert!(!f.exists() && root.join("mine.txt").exists());

    writer::request_apply(&user, 7, &g).unwrap();
    assert_eq!(writer::apply_status(&user, 7), None);
    std::fs::write(user.join("engineng/status.json"), r#"{"id":7,"ok":true,"message":"hi"}"#).unwrap();
    assert_eq!(writer::apply_status(&user, 7), Some((true, "hi".into())));
}

/// Broad sanity bands against well-known production engines.
#[test]
fn simulator_is_plausible() {
    let na = EngineDesign::default();
    let peak = |d: &EngineDesign| {
        let r = sim::simulate(d).unwrap();
        let p = physics::peaks(&r.curve(), d.redline_rpm).unwrap();
        (p.0, p.2, r)
    };
    let (t, kw, _) = peak(&na);
    assert!((170.0..230.0).contains(&t) && (105.0..155.0).contains(&kw), "{t} {kw}");
    let turbo = EngineDesign {
        compression: 9.3,
        induction: Induction::Turbo { boost_psi: 18.0, size: 0.4, intercooler: 0.75 },
        ..na.clone()
    };
    let (tt, tkw, r) = peak(&turbo);
    assert!((330.0..480.0).contains(&tt) && (170.0..270.0).contains(&tkw), "{tt} {tkw}");
    assert!(r.points[0].boost_psi < 3.0, "boost must need exhaust flow");
    // Directional checks.
    let big = EngineDesign { induction: Induction::Turbo { boost_psi: 18.0, size: 0.9, intercooler: 0.75 }, ..turbo.clone() };
    let at = |r: &sim::Report, rpm: f64| physics::lerp(&r.curve(), rpm).unwrap();
    let rb = sim::simulate(&big).unwrap();
    assert!(at(&rb, 1750.0) < at(&r, 1750.0) && at(&rb, 7000.0) > at(&r, 7000.0));
    let cheap = EngineDesign { compression: 13.5, fuel: Fuel::Gasoline91, ..na.clone() };
    let rc = sim::simulate(&cheap).unwrap();
    assert!(rc.points.iter().any(|p| p.knock_limited));
    // Extreme but legal inputs must stay finite.
    for d in [
        EngineDesign { cylinders: 1, redline_rpm: 19000.0, ..na.clone() },
        EngineDesign { compression: 25.0, fuel: Fuel::Diesel, induction: Induction::Turbo { boost_psi: 80.0, size: 0.0, intercooler: 1.0 }, ..na.clone() },
        EngineDesign { intake_duration: 360.0, exhaust_duration: 360.0, throttle_mm: 5.0, exhaust_mm: 5.0, ..na.clone() },
    ] {
        assert!(sim::simulate(&d).unwrap().points.iter().all(|p| p.torque.is_finite() && p.peak_bar.is_finite()));
    }
    assert!(sim::simulate(&EngineDesign { bore_mm: 0.0, ..na.clone() }).is_err());
    assert!(sim::simulate(&EngineDesign { cylinders: 5, layout: Layout::V, ..na }).is_err());
}
