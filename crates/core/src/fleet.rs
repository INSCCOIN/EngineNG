//! Turns one drivetrain into parts and a ready-made configuration for every
//! installed car.
use crate::drivetrain::{shift_points, Block, DiffKind, Drivetrain, GearKind, Plan};
use crate::scan::{powertrain, slots, Catalog, Config, Kind, Part, Slot};
use crate::transplant::{chosen_part, graft_with, strip_drivetrain, Donor, Removed};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct CarBuild {
    pub namespace: String,
    pub design: String,
    pub title: String,
    pub parts: Map<String, Value>,
    /// Slot and part to choose. The engine comes first; more than one entry
    /// means the parts menu alone is not a single pick.
    pub picks: Vec<(String, String)>,
    /// Contents of the ready-made `.pc` file.
    pub config: Value,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Skipped {
    pub namespace: String,
    pub reason: String,
}

struct Placed<'a> {
    slot: Option<Slot>,
    part: &'a Part,
    body: Value,
    in_engine: bool,
}

/// Every part the car loads in its default setup, parents before children.
fn loaded<'a>(cat: &'a Catalog, ns: &str, cfg: &Config) -> Vec<Placed<'a>> {
    let main = cfg.main_part.as_deref().and_then(|m| cat.find(ns, m)).or_else(|| {
        let is_main = |p: &&Part| p.namespace == ns && p.slot_types.iter().any(|s| s == "main");
        cat.find(ns, ns).filter(is_main).or_else(|| cat.parts.iter().find(is_main))
    });
    let Some(main) = main else { return vec![] };
    let mut out = vec![Placed { slot: None, part: main, body: main.body(), in_engine: false }];
    let mut i = 0;
    while i < out.len() && out.len() < 5000 {
        let inside = out[i].in_engine || out[i].part.kind == Some(Kind::Engine);
        for s in slots(&out[i].body) {
            let Some(p) = cat.find(ns, chosen_part(&cfg.parts, &s)) else { continue };
            out.push(Placed { slot: Some(s), part: p, body: p.body(), in_engine: inside });
        }
        i += 1;
    }
    out
}

pub fn cars(cat: &Catalog) -> Vec<&str> {
    let mut v: Vec<&str> = cat.parts.iter().filter(|p| p.namespace != "common" && p.slot_types.iter().any(|s| s == "main"))
        .map(|p| p.namespace.as_str()).collect::<HashSet<_>>().into_iter().collect();
    v.sort_by_key(|n| cat.vehicle_name(n).to_lowercase());
    v
}

fn diff_options(kind: DiffKind, torque: f64) -> Map<String, Value> {
    let t = torque.max(100.0);
    let v = match kind {
        DiffKind::Open => json!({ "diffType": "open" }),
        DiffKind::LimitedSlip => json!({ "diffType": "lsd", "lsdPreload": 80, "lsdLockCoef": 0.15, "lsdRevLockCoef": 0.08 }),
        DiffKind::Viscous => json!({ "diffType": "viscous", "viscousCoef": 25, "viscousTorque": (t * 2.0).round() }),
        DiffKind::Locked => json!({ "diffType": "locked", "lockTorque": (t * 40.0).max(10_000.0).round() }),
    };
    let Value::Object(o) = v else { unreachable!() };
    o
}

struct Emit<'a> {
    rows: Vec<Value>,
    sections: Map<String, Value>,
    removed: &'a Removed,
}
impl Emit<'_> {
    fn device(&mut self, ty: &str, name: &str, input: &str, port: usize, options: Map<String, Value>) {
        self.rows.push(json!([ty, name, input, port, options]));
    }
    /// Devices configured by a section, with the car's own node references.
    fn section(&mut self, name: &str, v: Value) {
        let Value::Object(mut o) = v else { return };
        if let Some(i) = self.removed.interface.get(name) {
            o.extend(i.clone());
        }
        self.sections.insert(name.into(), o.into());
    }
}

fn emit(plan: &Plan, engine: &str, torque: f64, removed: &Removed, wheels_kept: &HashSet<String>) -> (Vec<Value>, Map<String, Value>) {
    let mut e = Emit { rows: vec![json!(["type", "name", "inputName", "inputIndex"]), json!(["combustionEngine", engine, "dummy", 0])], sections: Map::new(), removed };
    let mut input = engine.to_string();
    match &plan.coupling {
        Some(Block::Converter { stall_ratio, diameter_m }) => {
            e.device("torqueConverter", "torqueConverter", &input, 1, Map::new());
            e.section("torqueConverter", json!({ "uiName": "Torque Converter", "converterDiameter": diameter_m, "converterStiffness": 10,
                "couplingAVRatio": 0.9, "stallTorqueRatio": stall_ratio, "additionalEngineInertia": 0.15 }));
            input = "torqueConverter".into();
        }
        Some(_) => {
            e.device("frictionClutch", "clutch", &input, 1, Map::new());
            e.section("clutch", json!({ "uiName": "Clutch" }));
            input = "clutch".into();
        }
        None => {}
    }
    let Block::Gearbox { kind, ratios, reverse, .. } = &plan.gearbox else { unreachable!("plans always hold a gearbox") };
    e.device(kind.device(), "gearbox", &input, 1, Map::new());
    let mut g = json!({ "uiName": "Gearbox", "friction": 1.5 });
    if *kind == GearKind::Cvt {
        g["minGearRatio"] = ratios.iter().copied().fold(f64::MAX, f64::min).into();
        g["maxGearRatio"] = ratios.iter().copied().fold(0.0, f64::max).into();
    } else {
        let mut all = vec![-*reverse, 0.0];
        all.extend(ratios);
        g["gearRatios"] = json!(all);
    }
    if matches!(kind, GearKind::Automatic | GearKind::Cvt | GearKind::DualClutch) {
        g["parkLockTorque"] = 2500.into();
    }
    if matches!(kind, GearKind::Automatic | GearKind::Cvt) {
        g["oneWayViscousCoef"] = 15.into();
    }
    e.section("gearbox", g);

    let shaft = |e: &mut Emit, name: &str, input: &str, port: usize| {
        let mut o = Map::new();
        o.insert("friction".into(), 1.into());
        if name == "driveshaft" {
            o.insert("electricsName".into(), "driveshaft".into());
        }
        if let Some(b) = e.removed.breaks.get(name) {
            o.insert("breakTriggerBeam".into(), b.clone());
        }
        e.device("shaft", name, input, port, o);
    };
    let (rear_in, front_in) = if let Some((kind, rear)) = plan.transfer {
        let mut o = diff_options(kind, torque * 3.0);
        o.insert("diffTorqueSplit".into(), rear.clamp(0.0, 1.0).into());
        o.insert("friction".into(), 3.into());
        o.insert("uiName".into(), "Transfer Case".into());
        o.insert("defaultVirtualInertia".into(), 0.1.into());
        e.device("differential", "transfercase", "gearbox", 1, o);
        // Output 1 is the rear, 2 the front, as in the game's own cars.
        (("transfercase", 1), ("transfercase", 2))
    } else {
        (("gearbox", 1), ("gearbox", 1))
    };
    for (diff, name, axle, input, long_shaft) in [
        (plan.rear, "differential_R", "R", rear_in, Some("driveshaft")),
        (plan.front, "differential_F", "F", front_in, plan.transfer.map(|_| "driveshaft_F")),
    ] {
        let Some((kind, ratio)) = diff else { continue };
        let (mut src, mut port) = input;
        if let Some(s) = long_shaft {
            shaft(&mut e, s, src, port);
            (src, port) = (s, 1);
        }
        let mut o = diff_options(kind, torque * ratio);
        o.insert("gearRatio".into(), ratio.into());
        o.insert("friction".into(), 4.into());
        o.insert("uiName".into(), if axle == "R" { "Rear Differential" } else { "Front Differential" }.into());
        o.insert("defaultVirtualInertia".into(), 0.25.into());
        e.device("differential", name, src, port, o);
        for (i, side) in ["L", "R"].iter().enumerate() {
            let wheel = format!("{axle}{side}");
            if wheels_kept.contains(&wheel) {
                continue;
            }
            let mut o = Map::new();
            o.insert("connectedWheel".into(), wheel.clone().into());
            o.insert("friction".into(), 2.into());
            if let Some(b) = e.removed.breaks.get(&wheel) {
                o.insert("breakTriggerBeam".into(), b.clone());
            }
            e.device("shaft", &format!("wheelaxle{wheel}"), name, i + 1, o);
        }
    }
    (e.rows, e.sections)
}

/// If a part outside the engine only holds wheel shafts that the new
/// differentials can feed as they are, name those wheels.
fn reusable_shafts(body: &Value, plan: &Plan) -> Option<Vec<String>> {
    let table = body.get("powertrain")?.as_array()?;
    table.iter().skip(1).filter_map(Value::as_array).map(|r| {
        let opts = r.iter().find_map(Value::as_object)?;
        let wheel = opts.get("connectedWheel")?.as_str()?;
        let (axle, port) = match wheel { "FL" => ("F", 1), "FR" => ("F", 2), "RL" => ("R", 1), "RR" => ("R", 2), _ => return None };
        let driven = if axle == "F" { plan.front.is_some() } else { plan.rear.is_some() };
        let fits = r.first()? == "shaft" && *r.get(2)? == *format!("differential_{axle}") && r.get(3)?.as_i64()? == port;
        (driven && fits).then(|| wheel.to_string())
    }).collect()
}

pub fn fit_car(cat: &Catalog, ns: &str, d: &Drivetrain, plan: &Plan, donor: &Donor) -> Result<CarBuild, String> {
    let empty = Config::default();
    let cfg = cat.configs.get(ns).unwrap_or(&empty);
    let tree = loaded(cat, ns, cfg);
    let engine = tree.iter().find(|p| p.part.kind == Some(Kind::Engine) && p.slot.is_some()).ok_or(if tree.iter().any(|p| p.part.kind == Some(Kind::ElectricMotor)) {
        "electric; there is no combustion engine part to build on"
    } else {
        "has no engine part in its default setup"
    })?;
    if tree.iter().any(|p| p.part.kind == Some(Kind::ElectricMotor)) {
        return Err("hybrid drivetrains are not supported yet".into());
    }
    let mut donor = donor.clone();
    donor.id = d.id.clone();
    donor.display = d.name.clone();
    let (g, mut removed) = graft_with(cat, engine.part, &donor, true, &cfg.parts)?;
    let engine_slot = engine.slot.clone().unwrap();
    let title = format!("[NG] {}", d.name);
    let mut parts = g.parts;
    let mut picks = vec![(engine_slot.name.clone(), g.part.clone())];
    let mut notes = Vec::new();
    let mut kept = HashSet::new();

    let engine_device = powertrain(&engine.body).iter().find(|r| r.0 == "combustionEngine").map(|r| r.1.clone()).unwrap();
    let fuel = donor.props.get("requiredEnergyType").and_then(Value::as_str).unwrap_or("gasoline");
    let tank = parts[&g.part][&engine_device]["energyStorage"].as_str().unwrap_or("mainTank").to_string();
    for p in tree.iter().filter(|p| !p.in_engine && !std::ptr::eq(*p, engine)) {
        let Some(slot) = &p.slot else {
            if !powertrain(&p.body).is_empty() {
                return Err("its drivetrain is built into the body".into());
            }
            continue;
        };
        let has_drivetrain = !powertrain(&p.body).is_empty();
        let wrong_fuel = p.body.get(&tank).and_then(|t| t.get("energyType")).and_then(Value::as_str).is_some_and(|t| t != fuel);
        if has_drivetrain {
            if let Some(w) = reusable_shafts(&p.body, plan) {
                kept.extend(w);
                if !wrong_fuel {
                    continue;
                }
            }
        }
        if !has_drivetrain && !wrong_fuel {
            continue;
        }
        let mut b = p.part.body();
        if has_drivetrain && reusable_shafts(&p.body, plan).is_none() {
            strip_drivetrain(&mut b, "", &mut removed);
        }
        if wrong_fuel {
            b[&tank]["energyType"] = fuel.into();
        }
        b["information"] = json!({ "authors": p.part.author, "name": format!("{title}: {}", p.part.display), "value": p.part.value });
        let name = format!("engineng_{}__{}", d.id, p.part.name);
        parts.insert(name.clone(), b);
        picks.push((slot.name.clone(), name));
    }

    // Our copies must load each other by default, so that choosing a parent
    // never brings back an original child.
    for (_, name) in &picks[1..] {
        let b = parts.get_mut(name).unwrap();
        for s in slots(b) {
            if let Some((_, new)) = picks.iter().find(|p| p.0 == s.name) {
                let col = if s.table == "slots" { 1 } else { 3 };
                b[s.table][s.row][col] = new.clone().into();
            }
        }
    }

    let peak = donor.props.get("torque").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|r| r.get(1)?.as_f64()).fold(0.0, f64::max);
    let (rows, sections) = emit(plan, &engine_device, peak, &removed, &kept);
    let main = parts.get_mut(&g.part).unwrap().as_object_mut().unwrap();
    main.insert("powertrain".into(), rows.into());
    main.extend(sections);
    if let Block::Gearbox { kind, ratios, .. } = &plan.gearbox {
        let n = |k: &str, or: f64| donor.props.get(k).and_then(Value::as_f64).unwrap_or(or);
        let (idle, red) = (n("idleRPM", 800.0), n("revLimiterRPM", n("maxRPM", 6000.0)));
        if let Value::Object(vc) = main.entry("vehicleController").or_insert_with(|| json!({})) {
            vc.retain(|k, _| !k.contains("Shift") && k != "automaticModes" && k != "defaultAutomaticMode");
            vc.insert("calculateOptimalLoadShiftPoints".into(), (*kind != GearKind::Cvt).into());
            vc.insert("highShiftUpRPM".into(), (red * 0.97).round().into());
            if *kind != GearKind::Cvt {
                let (lu, ld, hd) = shift_points(ratios, idle, red);
                vc.insert("lowShiftUpRPM".into(), json!(lu));
                vc.insert("lowShiftDownRPM".into(), json!(ld));
                vc.insert("highShiftDownRPM".into(), json!(hd));
            }
            if matches!(kind, GearKind::Automatic | GearKind::Cvt | GearKind::DualClutch) {
                vc.insert("automaticModes".into(), if *kind == GearKind::Cvt { "PRNDS" } else { "PRNDSM" }.into());
            }
        }
    }
    if picks.len() > 1 {
        notes.push("Choose it from the vehicle selector or with Apply; the parts menu alone needs several picks.".into());
    }

    // The ready-made configuration: the car's own, with our parts in place.
    let mut config = if cfg.raw.is_object() { cfg.raw.clone() } else { json!({ "format": 2, "model": ns, "vars": {} }) };
    let mut chosen = cfg.parts.clone();
    for p in tree.iter().filter(|p| p.in_engine) {
        chosen.remove(&p.slot.as_ref().unwrap().name);
    }
    for (s, p) in &picks {
        chosen.insert(s.clone(), p.clone().into());
    }
    config["parts"] = chosen.into();
    config["model"] = ns.into();
    Ok(CarBuild { namespace: ns.into(), design: d.id.clone(), title, parts, picks, config, notes })
}

/// Fit a drivetrain to every installed car.
pub fn fit_all(cat: &Catalog, d: &Drivetrain, donor: &Donor, progress: impl Fn(usize, usize)) -> Result<(Vec<CarBuild>, Vec<Skipped>), String> {
    let plan = d.plan().map_err(|p| p.into_iter().map(|x| x.text).collect::<Vec<_>>().join(" "))?;
    let list = cars(cat);
    let (mut ok, mut skipped) = (Vec::new(), Vec::new());
    for (i, ns) in list.iter().enumerate() {
        match fit_car(cat, ns, d, &plan, donor) {
            Ok(c) => ok.push(c),
            Err(reason) => skipped.push(Skipped { namespace: ns.to_string(), reason }),
        }
        progress(i + 1, list.len());
    }
    Ok((ok, skipped))
}
