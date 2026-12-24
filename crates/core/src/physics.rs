//! Works out what an engine or gearbox really does once its default sub-parts
//! (intake, ECU, internals, turbo...) are merged in, ignoring geometry.
use crate::scan::{classify, powertrain, slots, Catalog, Kind, Part};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub const INDUCTION: [&str; 2] = ["turbocharger", "supercharger"];
/// Engine keys whose value names another top-level section.
pub const SECTION_REFS: [&str; 4] = ["turbocharger", "supercharger", "soundConfig", "soundConfigExhaust"];

/// Keys that tie a device to one car's nodes, beams or tank.
pub fn is_interface_key(k: &str) -> bool {
    k.ends_with(':')
        || k.starts_with("deformGroup")
        || matches!(
            k,
            "waterDamage" | "radiator" | "engineBlock" | "breakTriggerBeam" | "uiName" | "energyStorage" | "gearboxNode"
        )
}

#[derive(Debug, Clone, Default)]
pub struct Physics {
    pub device: String,
    pub device_type: String,
    pub props: Map<String, Value>,
    pub sections: Map<String, Value>,
    /// Rows of the variables table, without its header.
    pub variables: Vec<Value>,
    pub controller: Map<String, Value>,
}

/// Merge with JBeam's modifier prefixes (`$+` add, `$*` multiply, `$<` `$>`).
fn merge(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (k, v) in from {
        let op = ["$+", "$*", "$<", "$>"].into_iter().find(|p| k.starts_with(p));
        if let (Some(op), Some(b)) = (op, v.as_f64()) {
            let key = &k[2..];
            if let Some(a) = into.get(key).and_then(Value::as_f64) {
                let r = match op {
                    "$+" => a + b,
                    "$*" => a * b,
                    "$<" => a.min(b),
                    _ => a.max(b),
                };
                into.insert(key.into(), r.into());
                continue;
            }
        }
        match (into.get_mut(k), v) {
            (Some(Value::Object(a)), Value::Object(b)) => merge(a, b),
            _ => {
                into.insert(k.clone(), v.clone());
            }
        }
    }
}

pub fn device_row(body: &Value, kind: Kind) -> Option<(String, String, Option<&Value>)> {
    powertrain(body)
        .into_iter()
        .find(|(t, ..)| match kind {
            Kind::Engine => t == "combustionEngine",
            Kind::ElectricMotor => t == "electricMotor",
            Kind::Transmission => t.ends_with("Gearbox"),
            Kind::Differential => t == "differential",
            Kind::TransferCase => true,
        })
        .map(|(t, n, _, o)| (t, n, o))
}

pub fn resolve(cat: &Catalog, part: &Part) -> Option<Physics> {
    let body = part.body();
    let kind = classify(&body)?;
    let (device_type, device, inline) = device_row(&body, kind)?;
    let mut p = Physics { device, device_type, ..Default::default() };
    if let Some(Value::Object(o)) = inline {
        merge(&mut p.props, o);
    }
    absorb(cat, &part.namespace, &body, &mut p, kind, 0);
    Some(p)
}

fn absorb(cat: &Catalog, ns: &str, body: &Value, p: &mut Physics, kind: Kind, depth: usize) {
    if let Some(Value::Object(o)) = body.get(&p.device) {
        merge(&mut p.props, o);
    }
    if let Some(Value::Object(o)) = body.get("vehicleController") {
        merge(&mut p.controller, o);
    }
    if let Some(Value::Array(rows)) = body.get("variables") {
        p.variables.extend(rows.iter().skip(1).filter(|r| r.is_array()).cloned());
    }
    if kind == Kind::Engine {
        let mut names: Vec<String> = SECTION_REFS.iter().map(|s| s.to_string()).collect();
        names.extend(SECTION_REFS.iter().filter_map(|k| p.props.get(*k)?.as_str().map(String::from)));
        for n in names {
            if let Some(Value::Object(o)) = body.get(&n) {
                let slot = p.sections.entry(n).or_insert_with(|| Value::Object(Map::new()));
                if let Value::Object(s) = slot {
                    merge(s, o);
                }
            }
        }
    }
    if depth > 6 {
        return;
    }
    for s in slots(body) {
        let Some(child) = cat.find(ns, &s.default) else { continue };
        // Stop at the next drivetrain component; it is a separate thing.
        if child.kind.is_none() {
            absorb(cat, ns, &child.body(), p, kind, depth + 1);
        }
    }
}

impl Physics {
    pub fn var_defaults(&self) -> HashMap<String, f64> {
        // Column order of the variables table is fixed in practice:
        // name, type, unit, category, default, min, max, title, description.
        self.variables
            .iter()
            .filter_map(|r| Some((r.get(0)?.as_str()?.to_string(), r.get(4)?.as_f64()?)))
            .collect()
    }
    fn num(&self, v: &Value, vars: &HashMap<String, f64>) -> Option<f64> {
        v.as_f64().or_else(|| vars.get(v.as_str()?).copied())
    }
    fn curve(&self, key: &str) -> Vec<(f64, f64)> {
        let mut c: Vec<(f64, f64)> = self.props.get(key).and_then(Value::as_array).into_iter().flatten()
            .filter_map(|r| Some((r.get(0)?.as_f64()?, r.get(1)?.as_f64()?)))
            .collect();
        c.sort_by(|a, b| a.0.total_cmp(&b.0));
        c
    }
    /// Table torque with intake/exhaust/multiplier tables applied, before
    /// boost and friction.
    pub fn torque(&self) -> Vec<(f64, f64)> {
        let (int, exh, mul) = (self.curve("torqueModIntake"), self.curve("torqueModExhaust"), self.curve("torqueModMult"));
        self.curve("torque")
            .into_iter()
            .map(|(r, t)| {
                let add = lerp(&int, r).unwrap_or(0.0) + lerp(&exh, r).unwrap_or(0.0);
                (r, (t + add) * lerp(&mul, r).unwrap_or(1.0))
            })
            .collect()
    }
    pub fn gear_ratios(&self) -> Vec<f64> {
        let vars = self.var_defaults();
        self.props.get("gearRatios").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|v| self.num(v, &vars))
            .collect()
    }
    pub fn max_rpm(&self) -> Option<f64> {
        let vars = self.var_defaults();
        ["revLimiterRPM", "maxRPM"].iter().find_map(|k| self.num(self.props.get(*k)?, &vars))
    }
    pub fn induction(&self) -> Option<&'static str> {
        INDUCTION.into_iter().find(|k| self.props.contains_key(*k))
    }
}

pub fn lerp(c: &[(f64, f64)], x: f64) -> Option<f64> {
    let (first, last) = (c.first()?, c.last()?);
    if x <= first.0 {
        return Some(first.1);
    }
    if x >= last.0 {
        return Some(last.1);
    }
    let i = c.partition_point(|p| p.0 <= x);
    let (a, b) = (c[i - 1], c[i]);
    Some(a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0))
}

/// (peak torque Nm, at rpm, peak power kW, at rpm), up to `limit` rpm.
pub fn peaks(curve: &[(f64, f64)], limit: f64) -> Option<(f64, f64, f64, f64)> {
    let pts: Vec<(f64, f64)> = curve.iter().copied().filter(|p| p.0 <= limit).collect();
    let t = pts.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let p = pts.iter().map(|&(r, t)| (r, kw(t, r))).max_by(|a, b| a.1.total_cmp(&b.1))?;
    Some((t.1, t.0, p.1, p.0))
}

pub fn kw(torque: f64, rpm: f64) -> f64 {
    torque * rpm * std::f64::consts::PI / 30_000.0
}

/// Catalog line in (metric, US) units.
pub fn spec(cat: &Catalog, part: &Part) -> (String, String) {
    let Some(kind) = part.kind else { return Default::default() };
    let Some(p) = resolve(cat, part) else { return Default::default() };
    let same = |s: String| (s.clone(), s);
    match kind {
        Kind::Engine => {
            let Some((t, tr, pw, pr)) = peaks(&p.torque(), p.max_rpm().unwrap_or(f64::MAX)) else {
                return same("torque set by a sub-part".into());
            };
            let boost = p.induction().map_or(String::new(), |b| format!(", + {b}"));
            let line = |t: f64, tu: &str, p: f64, pu: &str| format!("{t:.0} {tu} @ {tr:.0}, {p:.0} {pu} @ {pr:.0} (table{boost})");
            (line(t, "Nm", pw, "kW"), line(t * 0.737562, "lb-ft", pw * 1.341022, "hp"))
        }
        Kind::Transmission => {
            let g = p.gear_ratios();
            let fwd = g.iter().filter(|r| **r > 0.0).map(|r| format!("{r:.2}")).collect::<Vec<_>>();
            let ty = p.device_type.trim_end_matches("Gearbox");
            same(if fwd.is_empty() { ty.to_string() } else { format!("{}-speed {ty}: {}", fwd.len(), fwd.join(" / ")) })
        }
        Kind::Differential => {
            let vars = p.var_defaults();
            let ratio = p.props.get("gearRatio").and_then(|v| p.num(v, &vars));
            let ty = match p.props.get("diffType") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("/"),
                _ => String::new(),
            };
            same(format!("{} {ty}", ratio.map_or(String::new(), |r| format!("{r:.2}:1"))).trim().to_string())
        }
        _ => same(p.device_type),
    }
}

/// Names of `$variables` mentioned anywhere in a value.
pub fn referenced_vars(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            let mut rest = s.as_str();
            while let Some(i) = rest.find('$') {
                rest = &rest[i + 1..];
                let n: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if !n.is_empty() {
                    out.push(format!("${n}"));
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| referenced_vars(x, out)),
        Value::Object(o) => o.values().for_each(|x| referenced_vars(x, out)),
        _ => {}
    }
}
