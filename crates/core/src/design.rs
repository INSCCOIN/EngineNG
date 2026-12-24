//! What the user designs, and the library it is saved in.
use serde::{Deserialize, Serialize};
use std::path::Path;

macro_rules! choices {
    ($(#[$m:meta])* $n:ident { $($v:ident = $l:expr),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $n { $($v),+ }
        impl $n {
            pub const ALL: &'static [$n] = &[$($n::$v),+];
            pub fn label(self) -> &'static str { match self { $($n::$v => $l),+ } }
        }
    };
}
choices!(Layout { Inline = "Inline", V = "V", Flat = "Flat / boxer" });
choices!(Fuel { Gasoline91 = "Gasoline 91 RON", Gasoline98 = "Gasoline 98 RON", RaceGas = "Race gas 110", E85 = "E85", Diesel = "Diesel" });
choices!(Material { Iron = "Cast iron", Aluminum = "Aluminum" });
choices!(Internals { Cast = "Cast", Forged = "Forged", Billet = "Billet" });
choices!(BlowerKind { Roots = "Positive displacement", Centrifugal = "Centrifugal" });

impl Fuel {
    /// (stoichiometric AFR, lower heating value J/kg, RON)
    pub fn props(self) -> (f64, f64, f64) {
        match self {
            Fuel::Gasoline91 => (14.7, 43.5e6, 91.0),
            Fuel::Gasoline98 => (14.7, 43.5e6, 98.0),
            Fuel::RaceGas => (14.6, 43.5e6, 110.0),
            Fuel::E85 => (9.8, 29.2e6, 106.0),
            Fuel::Diesel => (14.5, 42.8e6, 0.0),
        }
    }
    pub fn energy_type(self) -> &'static str {
        if self == Fuel::Diesel { "diesel" } else { "gasoline" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Induction {
    Natural,
    /// `size` 0 (spools early, chokes early) to 1 (the reverse).
    Turbo { boost_psi: f64, size: f64, intercooler: f64 },
    Blower { boost_psi: f64, kind: BlowerKind, intercooler: f64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineDesign {
    pub id: String,
    pub name: String,
    pub layout: Layout,
    pub cylinders: u32,
    pub bore_mm: f64,
    pub stroke_mm: f64,
    pub rod_mm: f64,
    pub compression: f64,
    pub valves_per_cyl: u32,
    pub intake_valve_mm: f64,
    pub exhaust_valve_mm: f64,
    pub lift_mm: f64,
    /// Seat-to-seat cam durations, crank degrees.
    pub intake_duration: f64,
    pub exhaust_duration: f64,
    /// Lobe centres, degrees after / before overlap TDC.
    pub intake_center: f64,
    pub exhaust_center: f64,
    pub runner_mm: f64,
    pub throttle_mm: f64,
    pub exhaust_mm: f64,
    pub fuel: Fuel,
    pub lambda: f64,
    pub block: Material,
    pub internals: Internals,
    pub idle_rpm: f64,
    pub redline_rpm: f64,
    pub induction: Induction,
    /// Game sound sample; empty keeps the recipient car's sound.
    pub sound: String,
}

impl Default for EngineDesign {
    fn default() -> Self {
        EngineDesign {
            id: "new_engine".into(),
            name: "2.0L I4 DOHC".into(),
            layout: Layout::Inline,
            cylinders: 4,
            bore_mm: 86.0,
            stroke_mm: 86.0,
            rod_mm: 143.0,
            compression: 10.5,
            valves_per_cyl: 4,
            intake_valve_mm: 33.0,
            exhaust_valve_mm: 28.5,
            lift_mm: 9.8,
            intake_duration: 248.0,
            exhaust_duration: 244.0,
            intake_center: 108.0,
            exhaust_center: 110.0,
            runner_mm: 380.0,
            throttle_mm: 60.0,
            exhaust_mm: 60.0,
            fuel: Fuel::Gasoline98,
            lambda: 0.90,
            block: Material::Aluminum,
            internals: Internals::Cast,
            idle_rpm: 850.0,
            redline_rpm: 7000.0,
            induction: Induction::Natural,
            sound: String::new(),
        }
    }
}

impl EngineDesign {
    pub fn displacement_l(&self) -> f64 {
        std::f64::consts::PI / 4.0 * self.bore_mm.powi(2) * self.stroke_mm * self.cylinders as f64 / 1e6
    }
    pub fn piston_speed(&self, rpm: f64) -> f64 {
        2.0 * self.stroke_mm / 1000.0 * rpm / 60.0
    }
    /// Hard errors that make the geometry impossible.
    pub fn check(&self) -> Result<(), String> {
        let e = |m: &str| Err(m.to_string());
        let nums = [
            self.bore_mm, self.stroke_mm, self.rod_mm, self.compression, self.intake_valve_mm, self.exhaust_valve_mm,
            self.lift_mm, self.runner_mm, self.throttle_mm, self.exhaust_mm, self.lambda, self.idle_rpm, self.redline_rpm,
        ];
        if nums.iter().any(|n| !n.is_finite() || *n <= 0.0) {
            return e("Every dimension must be greater than zero.");
        }
        if !(1..=16).contains(&self.cylinders) || !(2..=6).contains(&self.valves_per_cyl) {
            return e("Use 1 to 16 cylinders and 2 to 6 valves per cylinder.");
        }
        if self.layout != Layout::Inline && self.cylinders % 2 == 1 {
            return e("V and flat engines need an even number of cylinders.");
        }
        if self.rod_mm < self.stroke_mm * 1.1 {
            return e("The connecting rod is too short for this stroke.");
        }
        if !(5.0..=25.0).contains(&self.compression) {
            return e("Compression ratio must be between 5 and 25.");
        }
        let (ni, ne) = self.valve_counts();
        // Valves side by side have to fit across the bore.
        let area = ni * self.intake_valve_mm.powi(2) + ne * self.exhaust_valve_mm.powi(2);
        if area > 0.72 * self.bore_mm.powi(2) || self.intake_valve_mm + self.exhaust_valve_mm > self.bore_mm {
            return e("These valves do not fit in the bore.");
        }
        if !(150.0..=360.0).contains(&self.intake_duration) || !(150.0..=360.0).contains(&self.exhaust_duration) {
            return e("Cam duration must be between 150 and 360 degrees.");
        }
        if self.redline_rpm < self.idle_rpm + 1000.0 || self.redline_rpm > 20000.0 {
            return e("Redline must be at least 1000 rpm above idle and no more than 20000.");
        }
        Ok(())
    }
    /// (intake, exhaust) valves per cylinder; odd counts favour intake.
    pub fn valve_counts(&self) -> (f64, f64) {
        let e = self.valves_per_cyl / 2;
        ((self.valves_per_cyl - e) as f64, e as f64)
    }
}

/// A design or an existing part, aimed at one recipient part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub namespace: String,
    pub host_part: String,
    pub item: Item,
    /// Set by the user after driving it.
    #[serde(default)]
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Item {
    Design(String),
    Existing { namespace: String, part: String },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub engines: Vec<EngineDesign>,
    pub targets: Vec<Target>,
}

impl Library {
    pub fn load(path: &Path) -> Result<Library, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Library::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::writer::write_atomic(path, serde_json::to_string_pretty(self)?.as_bytes())
    }
    /// A free id derived from a name.
    pub fn new_id(&self, name: &str) -> String {
        let base = slug(name);
        let mut id = base.clone();
        let mut n = 2;
        while self.engines.iter().any(|e| e.id == id) {
            id = format!("{base}_{n}");
            n += 1;
        }
        id
    }
}

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_').to_string();
    if out.is_empty() { "part".into() } else { out }
}
