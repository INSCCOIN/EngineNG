//! The node graph a drivetrain is drawn as, and what makes one valid.
use crate::design::Item;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GearKind {
    Manual,
    Sequential,
    Automatic,
    DualClutch,
    Cvt,
}
impl GearKind {
    pub const ALL: [GearKind; 5] = [GearKind::Manual, GearKind::Sequential, GearKind::Automatic, GearKind::DualClutch, GearKind::Cvt];
    pub fn label(self) -> &'static str {
        match self {
            GearKind::Manual => "Manual",
            GearKind::Sequential => "Sequential",
            GearKind::Automatic => "Automatic",
            GearKind::DualClutch => "Dual clutch",
            GearKind::Cvt => "CVT",
        }
    }
    pub fn device(self) -> &'static str {
        match self {
            GearKind::Manual => "manualGearbox",
            GearKind::Sequential => "sequentialGearbox",
            GearKind::Automatic => "automaticGearbox",
            GearKind::DualClutch => "dctGearbox",
            GearKind::Cvt => "cvtGearbox",
        }
    }
    pub fn from_device(d: &str) -> Option<GearKind> {
        GearKind::ALL.into_iter().find(|k| k.device() == d)
    }
    /// What has to sit between the engine and this gearbox.
    pub fn coupling(self) -> Option<Block> {
        match self {
            GearKind::Manual | GearKind::Sequential => Some(Block::Clutch),
            GearKind::Automatic | GearKind::Cvt => Some(Block::converter()),
            GearKind::DualClutch => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffKind {
    Open,
    LimitedSlip,
    Viscous,
    Locked,
}
impl DiffKind {
    pub const ALL: [DiffKind; 4] = [DiffKind::Open, DiffKind::LimitedSlip, DiffKind::Viscous, DiffKind::Locked];
    pub fn label(self) -> &'static str {
        match self {
            DiffKind::Open => "Open",
            DiffKind::LimitedSlip => "Limited slip",
            DiffKind::Viscous => "Viscous",
            DiffKind::Locked => "Locked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Block {
    Engine(Item),
    Clutch,
    Converter { stall_ratio: f64, diameter_m: f64 },
    Gearbox { kind: GearKind, name: String, reverse: f64, ratios: Vec<f64> },
    /// `rear` is the share of torque sent to the rear by an unlocked centre.
    Transfer { kind: DiffKind, rear: f64 },
    Diff { kind: DiffKind, ratio: f64 },
    FrontWheels,
    RearWheels,
}
impl Block {
    pub fn converter() -> Block {
        Block::Converter { stall_ratio: 1.9, diameter_m: 0.30 }
    }
    pub fn gearbox(kind: GearKind) -> Block {
        let ratios: &[f64] = match kind {
            GearKind::Manual | GearKind::Sequential => &[3.59, 2.19, 1.54, 1.16, 0.93, 0.76],
            GearKind::Automatic => &[4.71, 3.14, 2.11, 1.67, 1.29, 1.0, 0.84, 0.67],
            GearKind::DualClutch => &[3.92, 2.43, 1.70, 1.27, 1.0, 0.81, 0.65],
            GearKind::Cvt => &[2.65, 0.42],
        };
        Block::Gearbox { kind, name: String::new(), reverse: 3.4, ratios: ratios.to_vec() }
    }
    pub fn title(&self) -> &'static str {
        match self {
            Block::Engine(_) => "Engine",
            Block::Clutch => "Clutch",
            Block::Converter { .. } => "Torque converter",
            Block::Gearbox { .. } => "Gearbox",
            Block::Transfer { .. } => "Transfer case",
            Block::Diff { .. } => "Differential",
            Block::FrontWheels => "Front wheels",
            Block::RearWheels => "Rear wheels",
        }
    }
    pub fn is_wheels(&self) -> bool {
        matches!(self, Block::FrontWheels | Block::RearWheels)
    }
    pub fn outputs(&self) -> usize {
        match self {
            Block::Transfer { .. } => 2,
            b if b.is_wheels() => 0,
            _ => 1,
        }
    }
    /// Blocks that fill the same role, of which a drivetrain has one.
    pub fn role(&self) -> u8 {
        match self {
            Block::Engine(_) => 0,
            Block::Clutch | Block::Converter { .. } => 1,
            Block::Gearbox { .. } => 2,
            Block::Transfer { .. } => 3,
            Block::Diff { .. } => 4,
            Block::FrontWheels => 5,
            Block::RearWheels => 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub block: Block,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub from: u32,
    pub port: usize,
    pub to: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drivetrain {
    pub id: String,
    pub name: String,
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Fwd,
    Rwd,
    Awd,
    FourWheel,
    MidRwd,
    RearRwd,
}
impl Preset {
    pub const ALL: [(Preset, &'static str); 6] = [
        (Preset::Rwd, "Front engine, rear drive"),
        (Preset::Fwd, "Front engine, front drive"),
        (Preset::Awd, "All-wheel drive"),
        (Preset::FourWheel, "Locked 4x4"),
        (Preset::MidRwd, "Mid engine, rear drive"),
        (Preset::RearRwd, "Rear engine, rear drive"),
    ];
}

pub const FRONT_X: f32 = -400.0;
pub const REAR_X: f32 = 400.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub node: Option<u32>,
    pub text: String,
}

/// A checked drivetrain, in the order power flows.
#[derive(Debug, Clone)]
pub struct Plan {
    pub engine: Item,
    pub coupling: Option<Block>,
    pub gearbox: Block,
    /// Kind and rear share; absent for two-wheel drive.
    pub transfer: Option<(DiffKind, f64)>,
    pub front: Option<(DiffKind, f64)>,
    pub rear: Option<(DiffKind, f64)>,
}

pub fn can_link(from: &Block, to: &Block) -> Result<(), &'static str> {
    use Block::*;
    match (from, to) {
        (Engine(_), Clutch | Converter { .. }) => Ok(()),
        (Engine(_), Gearbox { kind: GearKind::DualClutch, .. }) => Ok(()),
        (Engine(_), Gearbox { .. }) => Err("This gearbox needs a clutch or torque converter before it."),
        (Clutch, Gearbox { kind: GearKind::Manual | GearKind::Sequential, .. }) => Ok(()),
        (Clutch, Gearbox { kind: GearKind::DualClutch, .. }) => Err("A dual clutch gearbox has its own clutches. Connect the engine straight to it."),
        (Clutch, Gearbox { .. }) => Err("Automatics and CVTs need a torque converter, not a clutch."),
        (Converter { .. }, Gearbox { kind: GearKind::Automatic | GearKind::Cvt, .. }) => Ok(()),
        (Converter { .. }, Gearbox { .. }) => Err("Only automatics and CVTs work with a torque converter."),
        (Gearbox { .. }, Transfer { .. } | Diff { .. }) => Ok(()),
        (Transfer { .. }, Diff { .. }) => Ok(()),
        (Diff { .. }, FrontWheels | RearWheels) => Ok(()),
        (_, FrontWheels | RearWheels) => Err("Wheels need a differential before them."),
        (_, Engine(_)) => Err("The engine is where power starts, so nothing connects into it."),
        _ => Err("Power flows engine, coupling, gearbox, transfer case, differential, wheels."),
    }
}

impl Drivetrain {
    pub fn preset(p: Preset, id: String, name: String, engine: Item) -> Drivetrain {
        let mut d = Drivetrain { id, name, nodes: vec![], links: vec![] };
        let fw = d.add(Block::FrontWheels, FRONT_X, 0.0);
        let rw = d.add(Block::RearWheels, REAR_X, 0.0);
        let front_end = |k| Block::Diff { kind: k, ratio: 3.9 };
        let gb = Block::gearbox(if p == Preset::FourWheel { GearKind::Automatic } else { GearKind::Manual });
        let coupling = if p == Preset::FourWheel { Block::converter() } else { Block::Clutch };
        let chain = |d: &mut Drivetrain, pos: [(f32, f32); 3]| {
            let e = d.add(Block::Engine(engine.clone()), pos[0].0, pos[0].1);
            let c = d.add(coupling.clone(), pos[1].0, pos[1].1);
            let g = d.add(gb.clone(), pos[2].0, pos[2].1);
            d.link(e, 0, c);
            d.link(c, 0, g);
            g
        };
        match p {
            Preset::Rwd | Preset::MidRwd | Preset::RearRwd => {
                let (pos, dx, dy) = match p {
                    Preset::Rwd => ([(-270.0, 0.0), (-110.0, 0.0), (50.0, 0.0)], 265.0, 0.0),
                    Preset::MidRwd => ([(0.0, -80.0), (160.0, -80.0), (160.0, 80.0)], 290.0, 0.0),
                    _ => ([(535.0, -100.0), (535.0, 0.0), (535.0, 100.0)], 280.0, 0.0),
                };
                let g = chain(&mut d, pos);
                let r = d.add(front_end(DiffKind::LimitedSlip), dx, dy);
                d.link(g, 0, r);
                d.link(r, 0, rw);
            }
            Preset::Fwd => {
                let g = chain(&mut d, [(-250.0, -80.0), (-90.0, -80.0), (-90.0, 60.0)]);
                let f = d.add(front_end(DiffKind::Open), -250.0, 60.0);
                d.link(g, 0, f);
                d.link(f, 0, fw);
            }
            Preset::Awd | Preset::FourWheel => {
                let g = chain(&mut d, [(-265.0, -80.0), (-110.0, -80.0), (45.0, -80.0)]);
                let locked = p == Preset::FourWheel;
                let t = d.add(Block::Transfer { kind: if locked { DiffKind::Locked } else { DiffKind::LimitedSlip }, rear: if locked { 0.5 } else { 0.6 } }, 45.0, 80.0);
                let f = d.add(front_end(DiffKind::Open), -265.0, 80.0);
                let r = d.add(front_end(DiffKind::LimitedSlip), 270.0, 0.0);
                d.link(g, 0, t);
                d.link(t, 0, r);
                d.link(t, 1, f);
                d.link(f, 0, fw);
                d.link(r, 0, rw);
            }
        }
        d
    }

    pub fn add(&mut self, block: Block, x: f32, y: f32) -> u32 {
        let id = self.nodes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        self.nodes.push(Node { id, x, y, block });
        id
    }
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
    pub fn node_mut(&mut self, id: u32) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }
    /// Connect, replacing whatever used that output or that input.
    pub fn link(&mut self, from: u32, port: usize, to: u32) {
        self.links.retain(|l| !(l.from == from && l.port == port) && l.to != to);
        self.links.push(Link { from, port, to });
    }
    pub fn try_link(&mut self, from: u32, port: usize, to: u32) -> Result<(), &'static str> {
        let (Some(a), Some(b)) = (self.node(from), self.node(to)) else { return Err("That block no longer exists.") };
        can_link(&a.block, &b.block)?;
        self.link(from, port, to);
        Ok(())
    }
    /// Remove a block; wheels belong to the car and stay.
    pub fn remove(&mut self, id: u32) {
        if self.node(id).is_some_and(|n| !n.block.is_wheels()) {
            self.nodes.retain(|n| n.id != id);
            self.links.retain(|l| l.from != id && l.to != id);
        }
    }
    fn next(&self, id: u32, port: usize) -> Option<&Node> {
        self.links.iter().find(|l| l.from == id && l.port == port).and_then(|l| self.node(l.to))
    }
    pub fn source_of(&self, id: u32) -> Option<&Node> {
        self.links.iter().find(|l| l.to == id).and_then(|l| self.node(l.from))
    }

    /// After a gearbox changes, give it the coupling it needs.
    pub fn match_coupling(&mut self, gearbox: u32) {
        let Some(Node { block: Block::Gearbox { kind, .. }, x: gx, y: gy, .. }) = self.node(gearbox).cloned() else { return };
        let Some(src) = self.source_of(gearbox).cloned() else { return };
        match (kind.coupling(), &src.block) {
            (_, a) if can_link(a, &self.node(gearbox).unwrap().block).is_ok() => {}
            (Some(c), Block::Clutch | Block::Converter { .. }) => self.node_mut(src.id).unwrap().block = c,
            (Some(c), Block::Engine(_)) => {
                let n = self.add(c, (src.x + gx) / 2.0, (src.y + gy) / 2.0 - 70.0);
                self.link(src.id, 0, n);
                self.link(n, 0, gearbox);
            }
            (None, Block::Clutch | Block::Converter { .. }) => {
                let engine = self.source_of(src.id).map(|e| e.id);
                self.remove(src.id);
                if let Some(e) = engine {
                    self.link(e, 0, gearbox);
                }
            }
            _ => {}
        }
    }

    pub fn plan(&self) -> Result<Plan, Vec<Problem>> {
        let mut bad = Vec::new();
        let mut say = |node: Option<u32>, text: &str| bad.push(Problem { node, text: text.into() });
        for role in 0..4 {
            let v: Vec<_> = self.nodes.iter().filter(|n| n.block.role() == role).collect();
            if let Some(extra) = v.get(1) {
                say(Some(extra.id), &format!("Only one {} can be used. Remove this one.", extra.block.title().to_lowercase()));
            }
        }
        for l in &self.links {
            if let (Some(a), Some(b)) = (self.node(l.from), self.node(l.to)) {
                if let Err(e) = can_link(&a.block, &b.block) {
                    say(Some(b.id), e);
                }
            }
        }
        for n in &self.nodes {
            if n.block.is_wheels() {
                continue;
            }
            let title = n.block.title().to_lowercase();
            if n.block.role() != 0 && self.source_of(n.id).is_none() {
                say(Some(n.id), &format!("Nothing drives this {title}."));
            }
            for port in 0..n.block.outputs() {
                if self.next(n.id, port).is_none() {
                    say(Some(n.id), &if n.block.outputs() == 2 { "The transfer case needs a differential on both outputs.".to_string() } else { format!("Connect this {title} to something.") });
                    break;
                }
            }
        }
        let engine = self.nodes.iter().find(|n| n.block.role() == 0);
        if engine.is_none() {
            say(None, "Add an engine.");
        }
        if !self.nodes.iter().any(|n| n.block.role() == 2) {
            say(None, "Add a gearbox.");
        }
        for n in &self.nodes {
            match &n.block {
                Block::Gearbox { kind, ratios, reverse, .. } => {
                    let ok = ratios.iter().chain([reverse]).all(|r| r.is_finite() && *r > 0.0);
                    if !ok || ratios.is_empty() || (*kind == GearKind::Cvt && ratios.len() < 2) {
                        say(Some(n.id), "Every gear ratio must be greater than zero.");
                    }
                }
                Block::Diff { ratio, .. } if !(ratio.is_finite() && *ratio > 0.0) => say(Some(n.id), "The final drive ratio must be greater than zero."),
                _ => {}
            }
        }
        if !bad.is_empty() {
            return Err(bad);
        }
        // Structure is sound from here on, so walking cannot fail or loop.
        let engine = engine.unwrap();
        let Block::Engine(item) = &engine.block else { unreachable!() };
        let mut at = self.next(engine.id, 0).unwrap();
        let mut coupling = None;
        if at.block.role() == 1 {
            coupling = Some(at.block.clone());
            at = self.next(at.id, 0).unwrap();
        }
        let gearbox = at.block.clone();
        at = self.next(at.id, 0).unwrap();
        let mut transfer = None;
        let mut diffs = vec![at];
        if let Block::Transfer { kind, rear } = at.block {
            transfer = Some((kind, rear));
            diffs = vec![self.next(at.id, 0).unwrap(), self.next(at.id, 1).unwrap()];
        }
        let (mut front, mut rear) = (None, None);
        for d in diffs {
            let Block::Diff { kind, ratio } = d.block else { unreachable!() };
            match self.next(d.id, 0).unwrap().block {
                Block::FrontWheels => front = Some((kind, ratio)),
                _ => rear = Some((kind, ratio)),
            }
        }
        Ok(Plan { engine: item.clone(), coupling, gearbox, transfer, front, rear })
    }

    /// Things that work but probably are not what was meant.
    pub fn advice(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Ok(p) = self.plan() {
            if let (Some((_, f)), Some((_, r))) = (p.front, p.rear) {
                if (f - r).abs() / r > 0.02 {
                    v.push(format!("Front and rear final drives differ ({f:.2} and {r:.2}), so the axles will fight each other."));
                }
            }
            if let Block::Gearbox { ratios, .. } = &p.gearbox {
                if ratios.windows(2).any(|w| w[1] >= w[0]) {
                    v.push("Gear ratios should get smaller with each gear.".into());
                }
            }
        }
        v
    }
}

/// Road speed in km/h on a typical 0.32 m radius tyre.
pub fn speed_kmh(rpm: f64, gear: f64, final_drive: f64) -> f64 {
    rpm / (gear * final_drive) * 2.0 * std::f64::consts::PI * 0.32 * 0.06
}

/// Shift-point settings for the game's gearbox logic.
pub fn shift_points(ratios: &[f64], idle: f64, redline: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    // Lists are indexed reverse, neutral, 1st, 2nd...
    let (mut low_up, mut low_down, mut high_down) = (vec![0.0; 2], vec![0.0; 3], vec![0.0; 3]);
    let up = idle + 0.33 * (redline - idle);
    low_up.extend(ratios.iter().map(|_| up.round()));
    for w in ratios.windows(2) {
        let step = (w[1] / w[0]).min(1.0);
        low_down.push((up * step * 0.8).max(idle * 1.2).round());
        high_down.push((redline * 0.97 * step * 0.88).max(idle * 1.2).round());
    }
    (low_up, low_down, high_down)
}

