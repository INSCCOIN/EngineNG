//! Puts one engine's (or gearbox's) physics into another car.
//!
//! Engine parts mix physics with nodes, beams and meshes that only make sense
//! in one car. So the recipient's own part is cloned under a new name and only
//! its physics are replaced. Sub-parts that would add the old engine's power
//! back (intakes, ECUs, turbos) are cloned too, with their physics removed.
use crate::design::{EngineDesign, Fuel, Induction, Internals, Layout, Material};
use crate::physics::{device_row, is_interface_key, referenced_vars, resolve, INDUCTION, SECTION_REFS};
use crate::scan::{powertrain, slots, Catalog, Kind, Part, Slot};
use crate::sim::Report;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// New physics ready to be placed in any compatible part.
#[derive(Debug, Clone)]
pub struct Donor {
    pub id: String,
    pub display: String,
    pub author: String,
    pub value: f64,
    pub kind: Kind,
    /// Powertrain device type, e.g. `manualGearbox`.
    pub device_type: String,
    pub props: Map<String, Value>,
    pub sections: Map<String, Value>,
    pub variables: Vec<Value>,
    pub controller: Map<String, Value>,
    /// Keep the recipient's sound and exhaust effects where the donor has none.
    pub inherit: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    Likely,
    Caution,
    Unsupported,
}

#[derive(Debug, Clone)]
pub struct Graft {
    pub part: String,
    pub slot: String,
    pub namespace: String,
    pub parts: Map<String, Value>,
    pub fit: Fit,
    pub notes: Vec<String>,
}

fn round(x: f64, places: i32) -> Value {
    let k = 10f64.powi(places);
    ((x * k).round() / k).into()
}

pub fn donor_from_part(cat: &Catalog, part: &Part) -> Result<Donor, String> {
    let kind = part.kind.ok_or("not a powertrain part")?;
    if !matches!(kind, Kind::Engine | Kind::Transmission) {
        return Err(format!("{} parts can be browsed but not transplanted yet.", kind.label()));
    }
    let p = resolve(cat, part).ok_or("could not read this part's powertrain")?;
    let key = if kind == Kind::Engine { "torque" } else { "gearRatios" };
    if !p.props.contains_key(key) {
        return Err(format!("no \"{key}\" found in this part or its default sub-parts"));
    }
    let props = p.props.into_iter().filter(|(k, _)| !is_interface_key(k)).collect();
    Ok(Donor {
        id: format!("{}_{}", part.namespace, part.name),
        display: format!("{} ({})", part.display, cat.vehicle_name(&part.namespace)),
        author: part.author.clone(),
        value: part.value,
        kind,
        device_type: p.device_type,
        props,
        sections: p.sections,
        variables: p.variables,
        controller: p.controller,
        inherit: false,
    })
}

pub fn donor_from_design(d: &EngineDesign, r: &Report) -> Donor {
    let mut props = Map::new();
    let mut torque = vec![json!(["rpm", "torque"]), json!([0, 0])];
    for p in &r.points {
        // The game subtracts friction from the table, so the table is gross.
        let omega = p.rpm * std::f64::consts::PI / 30.0;
        let gross = (p.torque + r.static_friction + r.dynamic_friction * omega).max(0.0);
        torque.push(json!([p.rpm, round(gross, 1)]));
    }
    // Fall away past the last simulated point instead of holding flat.
    if let Some(p) = r.points.last() {
        torque.push(json!([p.rpm + 1000.0, round(p.torque.max(0.0) * 0.6, 1)]));
    }
    let used = r.points.iter().filter(|p| p.rpm >= d.idle_rpm && p.rpm <= d.redline_rpm);
    let peak = used.clone().map(|p| p.torque).fold(0.0, f64::max);
    let eff = used.map(|p| p.efficiency).fold(0.0, f64::max).clamp(0.15, 0.5);
    let (margin, damage, over) = match d.internals {
        Internals::Cast => (1.25, 1.0, 1.05),
        Internals::Forged => (1.7, 2.0, 1.12),
        Internals::Billet => (2.4, 4.0, 1.2),
    };
    let mut set = |k: &str, v: Value| {
        props.insert(k.into(), v);
    };
    set("torque", torque.into());
    set("idleRPM", d.idle_rpm.into());
    set("maxRPM", round(d.redline_rpm * over, 0));
    set("hasRevLimiter", true.into());
    set("revLimiterRPM", d.redline_rpm.into());
    set("revLimiterType", if d.fuel == Fuel::Diesel { "soft" } else { "timeBased" }.into());
    set("revLimiterCutTime", 0.08.into());
    set("inertia", round(r.inertia, 4));
    set("friction", round(r.static_friction, 2));
    set("dynamicFriction", round(r.dynamic_friction, 4));
    set(
        "burnEfficiency",
        json!([[0, round(eff * 0.3, 3)], [0.05, round(eff * 0.6, 3)], [0.4, round(eff, 3)], [0.7, round(eff, 3)], [1, round(eff * 0.93, 3)]]),
    );
    set("requiredEnergyType", d.fuel.energy_type().into());
    set("engineBlockMaterial", if d.block == Material::Iron { "iron" } else { "aluminum" }.into());
    set("oilVolume", round(1.5 + 1.4 * d.displacement_l(), 1));
    set("headGasketDamageThreshold", (1_500_000.0 * damage).into());
    set("pistonRingDamageThreshold", (1_500_000.0 * damage).into());
    set("connectingRodDamageThreshold", (2_000_000.0 * damage).into());
    set("maxTorqueRating", round(peak * margin, 0));
    set("maxOverTorqueDamage", round(peak * margin * 1.5, 0));

    let mut sections = Map::new();
    if !d.sound.is_empty() {
        props.insert("soundConfig".into(), "soundConfig".into());
        sections.insert(
            "soundConfig".into(),
            json!({
                "sampleName": d.sound, "mainGain": 0, "maxLoadMix": 0.75, "minLoadMix": 0.0,
                "onLoadGain": 1, "offLoadGain": 0.45, "fundamentalFrequencyCylinderCount": d.cylinders
            }),
        );
    }
    let l = d.displacement_l();
    let code = match d.layout { Layout::Inline => "I", Layout::V => "V", Layout::Flat => "F" };
    let boost = match d.induction { Induction::Natural => "", Induction::Turbo { .. } => " Turbo", Induction::Blower { .. } => " Supercharged" };
    let mut controller = Map::new();
    controller.insert("highShiftUpRPM".into(), round(d.redline_rpm * 0.97, 0));
    controller.insert("clutchLaunchStartRPM".into(), round(d.idle_rpm + 0.15 * (d.redline_rpm - d.idle_rpm), 0));
    controller.insert("clutchLaunchTargetRPM".into(), round(d.idle_rpm + 0.25 * (d.redline_rpm - d.idle_rpm), 0));
    Donor {
        id: d.id.clone(),
        display: format!("{} ({l:.1}L {code}{}{boost})", d.name, d.cylinders),
        author: "EngineNG".into(),
        value: (1500.0 + 25.0 * peak * margin).round(),
        kind: Kind::Engine,
        device_type: "combustionEngine".into(),
        props,
        sections,
        variables: vec![],
        controller,
        inherit: true,
    }
}

/// One suitable shell per slot type, cheapest first.
pub fn hosts(cat: &Catalog, kind: Kind) -> Vec<&Part> {
    let mut v: Vec<&Part> = cat.parts.iter().filter(|p| p.kind == Some(kind)).collect();
    v.sort_by(|a, b| (&a.namespace, &a.slot_types, a.value).partial_cmp(&(&b.namespace, &b.slot_types, b.value)).unwrap());
    v
}

const MAX_SLOT_DEPTH: usize = 6;

/// Power-related keys a design replaces even when inheriting the rest.
fn is_power_key(k: &str) -> bool {
    let k = k.trim_start_matches(['$', '+', '*', '<', '>']);
    k.starts_with("torque") && !k.starts_with("torqueReaction") || INDUCTION.contains(&k) || k == "antiLag" || k.starts_with("revLimiter")
}

/// What was taken out of a car's own drivetrain, for reuse on the new one.
#[derive(Debug, Clone, Default)]
pub struct Removed {
    /// Car-specific keys per device name, e.g. `gearboxNode:`.
    pub interface: HashMap<String, Map<String, Value>>,
    /// Break trigger per connected wheel or shaft name.
    pub breaks: HashMap<String, Value>,
    pub devices: Vec<String>,
}

/// Take every powertrain device out of a part, leaving its structure.
/// `keep` names one device (the engine) that stays.
pub fn strip_drivetrain(body: &mut Value, keep: &str, out: &mut Removed) {
    let rows: Vec<(String, Option<Value>)> =
        powertrain(body).into_iter().map(|r| (r.1, r.3.cloned())).filter(|r| r.0 != keep).collect();
    let Some(o) = body.as_object_mut() else { return };
    if !rows.is_empty() {
        o.remove("powertrain");
    }
    for (name, opts) in rows {
        let section = o.remove(&name);
        for v in [&opts, &section].into_iter().flatten().filter_map(Value::as_object) {
            if let Some(b) = v.get("breakTriggerBeam") {
                let key = v.get("connectedWheel").and_then(Value::as_str).unwrap_or(&name);
                out.breaks.insert(key.to_string(), b.clone());
            }
            let i = out.interface.entry(name.clone()).or_default();
            i.extend(v.iter().filter(|(k, _)| is_interface_key(k) && *k != "uiName" && *k != "breakTriggerBeam").map(|(k, v)| (k.clone(), v.clone())));
        }
        out.devices.push(name);
    }
    // Controllers wired to a device that is gone (transfer case modes etc.).
    if let Some(Value::Array(rows)) = o.get_mut("controller") {
        let gone = |v: &Value| v.as_str().is_some_and(|s| s != keep && out.devices.iter().any(|d| d == s));
        rows.retain(|r| {
            let opts = r.as_array().into_iter().flatten().filter_map(Value::as_object);
            !opts.flat_map(|o| o.values()).any(|v| gone(v) || v.as_array().is_some_and(|a| a.iter().any(gone)))
        });
    }
}

struct Ctx<'a> {
    /// Replace the whole drivetrain, not only the engine.
    whole: bool,
    /// Parts this car actually uses per slot; falls back to slot defaults.
    chosen: &'a Map<String, Value>,
    removed: Removed,
    cat: &'a Catalog,
    ns: &'a str,
    device: &'a str,
    main: &'a str,
    parts: Map<String, Value>,
}

impl<'a> Ctx<'a> {
    fn pick(&self, s: &Slot) -> Option<&'a Part> {
        self.cat.find(self.ns, chosen_part(self.chosen, s))
    }

    /// Does this sub-part, or anything it loads by default, change the engine?
    fn affects(&self, part: &Part, depth: usize) -> bool {
        if depth > MAX_SLOT_DEPTH || part.kind.is_some() && !self.whole {
            return false;
        }
        let b = part.body();
        if self.whole && !powertrain(&b).is_empty() {
            return true;
        }
        let engine = b.get(self.device).and_then(Value::as_object);
        engine.is_some_and(|o| o.keys().any(|k| !is_interface_key(k)))
            || SECTION_REFS.iter().any(|k| b.get(*k).is_some())
            || slots(&b).iter().any(|s| self.pick(s).is_some_and(|c| self.affects(c, depth + 1)))
    }

    /// Point affected slots at private, physics-free copies of their defaults.
    fn neutralise(&mut self, body: &mut Value, depth: usize) {
        for s in slots(body) {
            let Some(child) = self.pick(&s) else { continue };
            if !self.affects(child, depth) {
                continue;
            }
            let private = format!("{}__{}", self.main, s.name);
            let name = format!("{}__{}", self.main, child.name);
            let row = body[s.table][s.row].as_array_mut().unwrap();
            if s.table == "slots" {
                row[0] = private.clone().into();
                row[1] = name.clone().into();
            } else {
                // Columns were validated by slots(); rewrite by documented order.
                row[1] = json!([private]);
                row[2] = json!([]);
                row[3] = name.clone().into();
            }
            if self.parts.contains_key(&name) {
                continue;
            }
            self.parts.insert(name.clone(), Value::Null); // guards against cycles
            let mut b = child.body();
            b["slotType"] = private.into();
            let o = b.as_object_mut().unwrap();
            if let Some(Value::Object(e)) = o.get_mut(self.device) {
                e.retain(|k, _| is_interface_key(k));
                if e.is_empty() {
                    o.remove(self.device);
                }
            }
            for k in SECTION_REFS.iter().chain(&["vehicleController"]) {
                o.remove(*k);
            }
            if self.whole {
                strip_drivetrain(&mut b, self.device, &mut self.removed);
            }
            self.neutralise(&mut b, depth + 1);
            prune_variables(&mut b);
            self.parts.insert(name, b);
        }
    }
}

/// Drop tuning sliders that no longer control anything.
fn prune_variables(body: &mut Value) {
    let Some(vars) = body.as_object_mut().and_then(|o| o.remove("variables")) else { return };
    let Value::Array(rows) = vars else { return };
    let mut used = Vec::new();
    referenced_vars(body, &mut used);
    let kept: Vec<Value> = rows
        .into_iter()
        .enumerate()
        .filter(|(i, r)| *i == 0 || r.get(0).and_then(Value::as_str).is_none_or(|n| used.iter().any(|u| u == n)))
        .map(|x| x.1)
        .collect();
    if kept.len() > 1 {
        body["variables"] = kept.into();
    }
}

fn add_variables(body: &mut Value, donor: &Donor) {
    let mut used = Vec::new();
    for v in [&donor.props, &donor.sections, &donor.controller] {
        referenced_vars(&Value::Object(v.clone()), &mut used);
    }
    let mut rows: Vec<Value> = Vec::new();
    for r in &donor.variables {
        let Some(n) = r.get(0).and_then(Value::as_str) else { continue };
        if used.iter().any(|u| u == n) {
            rows.retain(|x| x.get(0).and_then(Value::as_str) != Some(n));
            rows.push(r.clone());
        }
    }
    if rows.is_empty() {
        return;
    }
    let mut table = match body.get("variables") {
        Some(Value::Array(a)) if !a.is_empty() => a.clone(),
        _ => vec![json!(["name", "type", "unit", "category", "default", "min", "max", "title", "description"])],
    };
    table.retain(|x| rows.iter().all(|r| r.get(0) != x.get(0) || x.get(0).is_none()));
    table.extend(rows);
    body["variables"] = table.into();
}

pub fn part_name(donor: &Donor, host: &Part) -> String {
    format!("engineng_{}__{}", crate::design::slug(&donor.id), host.name)
}

/// The part a configuration puts in a slot. An explicit "" means empty.
pub fn chosen_part<'a>(chosen: &'a Map<String, Value>, s: &'a Slot) -> &'a str {
    chosen.get(&s.name).and_then(Value::as_str).unwrap_or(&s.default)
}

/// Swap one component, leaving the rest of the drivetrain alone.
pub fn graft(cat: &Catalog, host: &Part, donor: &Donor) -> Result<Graft, String> {
    graft_with(cat, host, donor, false, &Map::new()).map(|g| g.0)
}

/// `whole` also removes every other powertrain device below the host part.
pub fn graft_with(cat: &Catalog, host: &Part, donor: &Donor, whole: bool, chosen: &Map<String, Value>) -> Result<(Graft, Removed), String> {
    if host.kind != Some(donor.kind) {
        return Err(format!("{} is not a {} part.", host.display, donor.kind.label().to_lowercase()));
    }
    let mut body = host.body();
    let (host_type, device, inline) = device_row(&body, donor.kind).ok_or("recipient has no matching powertrain device")?;
    let main = part_name(donor, host);
    let mut notes = Vec::new();
    let mut fit = Fit::Likely;
    let mut caution = |n: String| {
        fit = fit.max(Fit::Caution);
        notes.push(n);
    };
    if host_type != donor.device_type {
        return Ok((Graft {
            part: main, slot: String::new(), namespace: host.namespace.clone(), parts: Map::new(), fit: Fit::Unsupported,
            notes: vec![format!("Recipient is a {host_type}, donor is a {}. They need different shift logic and couplings.", donor.device_type)],
        }, Removed::default()));
    }
    if inline.is_some_and(|o| o.as_object().is_some_and(|o| o.keys().any(|k| donor.props.contains_key(k)))) {
        caution("The recipient sets some values in its powertrain row, which may override the donor's.".into());
    }
    let old = resolve(cat, host).ok_or("could not read the recipient part")?;
    if donor.kind == Kind::Engine {
        let fuel = |p: &Map<String, Value>| p.get("requiredEnergyType").and_then(Value::as_str).unwrap_or("gasoline").to_string();
        let (a, b) = (fuel(&old.props), fuel(&donor.props));
        if a != b {
            caution(format!("Needs a {b} fuel tank; this car's default is {a}. Change the tank in the parts menu."));
        }
        if old.device != "mainEngine" {
            caution(format!("This car names its engine \"{}\"; its gauges and controllers may expect that.", old.device));
        }
    } else if old.gear_ratios().len() != donor.props.get("gearRatios").and_then(Value::as_array).map_or(0, |a| a.len()) {
        caution("Gear count differs, so the shifter animation may not match.".into());
    }

    let mut ctx = Ctx { whole, chosen, removed: Removed::default(), cat, ns: &host.namespace, device: &device, main: &main, parts: Map::new() };
    if donor.kind == Kind::Engine {
        if whole {
            strip_drivetrain(&mut body, &device, &mut ctx.removed);
        }
        ctx.neutralise(&mut body, 0);
    }
    let (mut parts, removed) = (ctx.parts, ctx.removed);

    // Build the new device section: car-specific keys stay, physics change.
    let base = if donor.inherit { &old.props } else { body.get(&device).and_then(Value::as_object).unwrap_or(&old.props) };
    let mut props: Map<String, Value> = base
        .iter()
        .filter(|(k, _)| is_interface_key(k) || donor.inherit && !is_power_key(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    props.extend(donor.props.clone());
    let o = body.as_object_mut().unwrap();
    o.insert(device.clone(), props.into());

    if donor.kind == Kind::Engine {
        for k in INDUCTION {
            o.remove(k);
        }
        // Sound may live in a sub-part we just neutralised, so restate it.
        if donor.inherit {
            for (k, v) in old.sections.iter().filter(|(k, _)| k.starts_with("soundConfig")) {
                o.insert(k.clone(), v.clone());
            }
        } else {
            o.retain(|k, _| !k.starts_with("soundConfig"));
        }
        o.extend(donor.sections.clone());
    }
    if !donor.controller.is_empty() {
        let vc = o.entry("vehicleController").or_insert_with(|| json!({}));
        if let Value::Object(vc) = vc {
            // Per-gear shift tables were written for the old rev range.
            vc.retain(|k, _| !k.contains("Shift") || !k.ends_with("RPM"));
            vc.extend(donor.controller.clone());
        }
    }
    let mut info = json!({ "authors": if donor.author.is_empty() { "EngineNG".to_string() } else { donor.author.clone() } });
    info["name"] = format!("[NG] {}", donor.display).into();
    info["value"] = donor.value.into();
    o.insert("information".into(), info);
    if donor.inherit {
        // Old sliders may still drive inherited keys; keep their definitions.
        let carry = Donor { props: body[&device].as_object().unwrap().clone(), variables: old.variables.clone(), ..donor.clone() };
        add_variables(&mut body, &carry);
    }
    add_variables(&mut body, donor);
    prune_variables(&mut body);

    parts.insert(main.clone(), body);
    Ok((Graft { part: main, slot: host.slot_types[0].clone(), namespace: host.namespace.clone(), parts, fit, notes }, removed))
}
