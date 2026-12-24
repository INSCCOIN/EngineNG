//! Crank-angle resolved, single-zone, filling-and-emptying engine model.
//!
//! One cylinder is integrated through repeated 720 degree cycles until it
//! settles: valve flow (compressible orifice), piston work, Wiebe heat
//! release, Woschni wall losses, and a Livengood-Wu knock integral that
//! retards the spark. Intake tuning is a correlation, not wave dynamics.
use crate::design::{BlowerKind, EngineDesign, Fuel, Induction, Internals, Material};
use std::f64::consts::PI;

const R: f64 = 287.0;
const CP: f64 = 1005.0;
const P0: f64 = 101_325.0;
const T0: f64 = 298.0;
const STEP: f64 = 0.5;
const PSI: f64 = 6894.76;
/// Scales the Douglas-Eyzat delay. The model uses the bulk trapped gas
/// temperature, which runs hotter than the end gas in a real chamber.
const KNOCK_CAL: f64 = 1.9;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point {
    pub rpm: f64,
    /// Net crankshaft torque, Nm.
    pub torque: f64,
    pub friction_torque: f64,
    /// Volumetric efficiency relative to ambient air.
    pub ve: f64,
    pub boost_psi: f64,
    pub peak_bar: f64,
    /// Crank angle of 50% burn, degrees after TDC. Higher means more retard.
    pub ca50: f64,
    pub knock_limited: bool,
    pub knocking: bool,
    /// Brake thermal efficiency.
    pub efficiency: f64,
    pub exhaust_k: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub points: Vec<Point>,
    pub warnings: Vec<String>,
    pub static_friction: f64,
    pub dynamic_friction: f64,
    pub inertia: f64,
}

struct Geometry {
    area: f64,
    crank: f64,
    rod: f64,
    clearance: f64,
    swept: f64,
    bore: f64,
}
impl Geometry {
    fn new(d: &EngineDesign) -> Self {
        let bore = d.bore_mm / 1e3;
        let area = PI / 4.0 * bore * bore;
        let swept = area * d.stroke_mm / 1e3;
        Geometry { area, crank: d.stroke_mm / 2e3, rod: d.rod_mm / 1e3, clearance: swept / (d.compression - 1.0), swept, bore }
    }
    fn volume(&self, deg: f64) -> f64 {
        let (s, c) = deg.to_radians().sin_cos();
        let x = self.crank * (1.0 - c) + self.rod - (self.rod * self.rod - (self.crank * s).powi(2)).sqrt();
        self.clearance + self.area * x
    }
}

fn gamma(t: f64) -> f64 {
    (1.40 - 7.0e-5 * (t - 300.0)).clamp(1.24, 1.40)
}

/// Mass flow through a restriction, kg/s, from upstream to downstream.
fn orifice(cda: f64, pu: f64, tu: f64, pd: f64) -> f64 {
    let g = gamma(tu);
    let crit = (2.0 / (g + 1.0)).powf(g / (g - 1.0));
    let pr = (pd / pu).clamp(crit, 1.0);
    let f = 2.0 * g / (g - 1.0) * (pr.powf(2.0 / g) - pr.powf((g + 1.0) / g));
    cda * pu / (R * tu).sqrt() * f.max(0.0).sqrt()
}

/// Effective flow area of a set of valves at a crank angle.
fn valve_cda(deg: f64, center: f64, duration: f64, lift: f64, dia: f64, n: f64) -> f64 {
    let x = deg - (center - duration / 2.0);
    if x <= 0.0 || x >= duration {
        return 0.0;
    }
    let l = lift * (PI * x / duration).sin().powi(2);
    let curtain = PI * dia * l;
    let throat = PI / 4.0 * (0.85 * dia).powi(2);
    let cd = (0.70 - 0.5 * l / dia).max(0.45);
    n * cd * curtain.min(throat)
}

#[derive(Clone, Copy, Default)]
struct Cycle {
    work: f64,
    air: f64,
    peak: f64,
    fuel_j: f64,
    exhaust_t: f64,
    knock: f64,
}
#[derive(Clone, Copy)]
struct State {
    m: f64,
    t: f64,
    fresh: f64,
}
#[derive(Clone, Copy)]
struct Boundary {
    pi: f64,
    ti: f64,
    pe: f64,
    te: f64,
    ca50: f64,
}

/// One full cycle starting at 180 degrees after firing TDC, so the exhaust and
/// intake strokes set the charge that is then burned.
fn cycle(d: &EngineDesign, g: &Geometry, rpm: f64, b: Boundary, st: &mut State) -> Cycle {
    let (ni, ne) = d.valve_counts();
    let (di, de, lift) = (d.intake_valve_mm / 1e3, d.exhaust_valve_mm / 1e3, d.lift_mm / 1e3);
    let dt = STEP / (6.0 * rpm);
    let sp = d.piston_speed(rpm);
    let diesel = d.fuel == Fuel::Diesel;
    let (afr, lhv, ron) = d.fuel.props();
    let ivc = 360.0 + d.intake_center + d.intake_duration / 2.0; // on the 0..720 scale
    let burn = if diesel { 50.0 + rpm / 200.0 } else { (34.0 + rpm / 350.0) * if d.lambda > 1.0 { d.lambda } else { 1.0 } };
    // Wiebe exponent m = 2 puts half the burn at 51.6% of the duration.
    let soc = 720.0 + b.ca50 - 0.516 * burn;
    let wiebe = |deg: f64| if deg <= soc { 0.0 } else { 1.0 - (-5.0 * ((deg - soc) / burn).powi(3)).exp() };

    let mut c = Cycle::default();
    let (mut heat, mut reference) = (0.0, None::<(f64, f64, f64)>);
    let (mut out_m, mut out_h) = (0.0, 0.0);
    let mut deg = 180.0;
    while deg < 900.0 - 1e-9 {
        let v = g.volume(deg);
        let dv = g.volume(deg + STEP) - v;
        let p = st.m * R * st.t / v;
        c.peak = c.peak.max(p);
        let cv = R / (gamma(st.t) - 1.0);

        let mut dm = 0.0;
        let mut dh = 0.0;
        let mut dfresh = 0.0;
        for (cda, pm, tm, fresh_in, intake) in [
            (valve_cda(deg, 360.0 + d.intake_center, d.intake_duration, lift, di, ni), b.pi, b.ti, 1.0, true),
            (valve_cda(deg, 360.0 - d.exhaust_center, d.exhaust_duration, lift, de, ne), b.pe, b.te, 0.0, false),
        ] {
            if cda <= 0.0 {
                continue;
            }
            // Mass that would equalise pressure; explicit steps must not pass it.
            let limit = 0.5 * (pm - p).abs() * v / (R * if pm > p { tm } else { st.t });
            if pm > p {
                let q = (orifice(cda, pm, tm, p) * dt).min(limit);
                dm += q;
                dh += q * (R / (gamma(tm) - 1.0) + R) * tm;
                dfresh += q * fresh_in;
            } else {
                let q = (orifice(cda, p, st.t, pm) * dt).min(limit);
                dm -= q;
                dh -= q * (cv + R) * st.t;
                dfresh -= q * st.fresh;
                if !intake {
                    out_m += q;
                    out_h += q * st.t;
                }
            }
        }
        if deg >= ivc && reference.is_none() {
            reference = Some((p, v, st.t));
            c.air = st.m * st.fresh;
            // Rich mixtures burn all the air; lean ones all the fuel.
            heat = c.air / (afr * d.lambda.max(1.0)) * lhv * if diesel { 0.98 } else { 0.96 };
            c.fuel_j = c.air / (afr * d.lambda) * lhv;
        }
        let dq = heat * (wiebe(deg + STEP) - wiebe(deg));

        let surface = 2.4 * g.area + PI * g.bore * (v - g.clearance) / g.area;
        let mut w = 2.28 * sp;
        if let Some((pr, vr, tr)) = reference {
            if deg > soc {
                w += 3.24e-3 * g.swept * tr / (pr * vr) * (p - pr * (vr / v).powf(1.33)).max(0.0);
            }
            if !diesel && deg < soc + 0.85 * burn {
                let tu = tr * (p / pr).powf(0.25);
                let tau = KNOCK_CAL * 17.68e-3 * (ron / 100.0).powf(3.402) * (p / P0).powf(-1.7) * (3800.0 / tu).exp();
                c.knock += dt / tau;
            }
        }
        let h = 3.26 * g.bore.powf(-0.2) * (p / 1e3).powf(0.8) * st.t.powf(-0.55) * w.powf(0.8);
        let loss = h * surface * (st.t - 450.0) * dt;

        c.work += (p - P0) * dv;
        let de = dq - loss - p * dv + dh;
        st.t = ((st.m * cv * st.t + de) / ((st.m + dm).max(1e-9) * cv)).clamp(200.0, 4500.0);
        let fresh_m = (st.m * st.fresh + dfresh).max(0.0);
        st.m = (st.m + dm).max(1e-9);
        st.fresh = (fresh_m / st.m).min(1.0);
        if heat > 0.0 && deg > soc + burn {
            st.fresh = 0.0;
        }
        deg += STEP;
    }
    c.exhaust_t = if out_m > 0.0 { out_h / out_m } else { 900.0 };
    c
}

/// Intake ram gain: strongest when the reflected wave returns as the valve
/// shuts, with a weaker second harmonic.
fn ram(d: &EngineDesign, rpm: f64) -> f64 {
    let tuned = 7.5 * 345.0 / (d.runner_mm / 1e3);
    let g = |c: f64, w: f64| (-((rpm / c - 1.0) / w).powi(2)).exp();
    let strength = (rpm / 6000.0).clamp(0.3, 1.2);
    1.0 + strength * (0.13 * g(tuned, 0.28) + 0.05 * g(tuned / 2.0, 0.18) - 0.015)
}

fn hot(pr: f64, eff: f64, intercooler: f64) -> f64 {
    let t = T0 * (1.0 + (pr.powf(0.2857) - 1.0) / eff);
    t - intercooler * (t - T0)
}

pub fn run_point(d: &EngineDesign, rpm: f64) -> Point {
    let g = Geometry::new(d);
    let n = d.cylinders as f64;
    let diesel = d.fuel == Fuel::Diesel;
    let tube = |mm: f64| PI / 4.0 * (mm / 1e3).powi(2);
    let mbt = if diesel { 12.0 } else { 8.0 };
    let mut ca50: f64 = mbt;
    let mut st = State { m: P0 * g.volume(180.0) / (R * 900.0), t: 900.0, fresh: 0.0 };
    let (mut pr, mut pe, mut te) = (1.0f64, 1.05 * P0, 900.0);
    let mut c = Cycle::default();
    let mut blower_w = 0.0;
    let mut air_flow = 0.0;

    let cycles = 34;
    for i in 0..cycles {
        let rho = P0 / (R * T0);
        let drop = (air_flow / (0.75 * tube(d.throttle_mm))).powi(2) / (2.0 * rho);
        let (ti, eff) = match d.induction {
            Induction::Natural => (T0, 0.7),
            Induction::Turbo { intercooler, .. } => (hot(pr, 0.72, intercooler), 0.72),
            Induction::Blower { intercooler, .. } => (hot(pr, 0.62, intercooler), 0.62),
        };
        let pi = ((P0 - drop).max(0.4 * P0) * pr * ram(d, rpm)).max(0.3 * P0);
        // Port fuel evaporation offsets some of the port heating.
        let evap = match d.fuel { Fuel::E85 => 30.0, Fuel::Diesel => 0.0, _ => 10.0 };
        c = cycle(d, &g, rpm, Boundary { pi, ti: ti + 25.0 - evap, pe, te, ca50 }, &mut st);

        let flow = c.air * n * rpm / 120.0;
        air_flow += 0.5 * (flow - air_flow);
        te += 0.5 * (c.exhaust_t - te);
        let pipe = tube(d.exhaust_mm);
        let rho_e = P0 / (R * 750.0);
        let system = P0 + 2.2 * (air_flow * 1.07 / pipe).powi(2) / (2.0 * rho_e);
        let comp_w = |pr: f64| air_flow * CP * T0 * (pr.powf(0.2857) - 1.0) / eff;
        match d.induction {
            Induction::Natural => pe += 0.5 * (system - pe),
            Induction::Blower { boost_psi, kind, .. } => {
                let x = rpm / d.redline_rpm;
                let shape = match kind {
                    BlowerKind::Roots => (rpm / 1800.0).min(1.0),
                    BlowerKind::Centrifugal => x * x,
                };
                pr = 1.0 + boost_psi * PSI / P0 * shape;
                blower_w = comp_w(pr) * 1.1;
                pe += 0.5 * (system - pe);
            }
            Induction::Turbo { boost_psi, size, .. } => {
                let litres = d.displacement_l();
                // Turbine nozzle area and compressor choke grow with size.
                let nozzle = litres * (1.35 + 2.4 * size) * 1e-4;
                let choke = litres * (0.085 + 0.11 * size);
                let mex = air_flow * 1.07;
                // Pressure needed to push all the exhaust through the turbine.
                let (mut lo, mut hi) = (system, 8.0 * P0);
                for _ in 0..30 {
                    let mid = 0.5 * (lo + hi);
                    if orifice(nozzle, mid, te, system) < mex { lo = mid } else { hi = mid }
                }
                let power = |p: f64| mex * 1150.0 * te * 0.66 * (1.0 - (system / p).powf(0.24)).max(0.0);
                let target = 1.0 + boost_psi * PSI / P0;
                let head = (1.0 - (air_flow / choke).powi(4) * 0.5).max(0.15);
                let cap = 1.0 + (target - 1.0) * head;
                let avail = (1.0 + power(hi) * eff / (air_flow * CP * T0).max(1e-6)).powf(3.5);
                let next = avail.min(cap);
                pr += 0.35 * (next - pr);
                // Wastegate: only as much back pressure as the compressor needs.
                let mut p_need = hi;
                if avail > cap {
                    let (mut l, mut h) = (system, hi);
                    for _ in 0..30 {
                        let mid = 0.5 * (l + h);
                        if power(mid) < comp_w(pr) { l = mid } else { h = mid }
                    }
                    p_need = h;
                }
                pe += 0.4 * (p_need - pe);
            }
        }
        if !diesel && i > 5 && i < cycles - 5 {
            if c.knock > 1.0 {
                ca50 = (ca50 + 1.5 * (c.knock - 1.0).min(2.0)).min(32.0);
            } else if c.knock < 0.93 && ca50 > mbt {
                ca50 = (ca50 - 0.4).max(mbt);
            }
        }
    }

    let swept = g.swept * n;
    let sp = d.piston_speed(rpm);
    let fmep = 1e5 * (0.35 + 0.004 * c.peak / 1e5 + 0.06 * sp + 0.0009 * sp * sp + if diesel { 0.25 } else { 0.0 });
    let omega = rpm * PI / 30.0;
    let friction = fmep * swept / (4.0 * PI);
    let torque = c.work * n / (4.0 * PI) - friction - blower_w / omega;
    let fuel_w = c.fuel_j * n * rpm / 120.0;
    Point {
        rpm,
        torque,
        friction_torque: friction,
        ve: c.air / (P0 / (R * T0) * g.swept),
        boost_psi: (pr - 1.0) * P0 / PSI,
        peak_bar: c.peak / 1e5,
        ca50,
        knock_limited: ca50 > mbt + 1.0,
        knocking: !diesel && c.knock > 1.15,
        efficiency: if fuel_w > 0.0 { (torque * omega / fuel_w).max(0.0) } else { 0.0 },
        exhaust_k: c.exhaust_t,
    }
}

pub fn simulate(d: &EngineDesign) -> Result<Report, String> {
    d.check()?;
    let step = if d.redline_rpm > 10_000.0 { 500.0 } else { 250.0 };
    let mut rpms = vec![500.0];
    let mut r = 750.0;
    while r < d.redline_rpm + 500.0 {
        rpms.push(r);
        r += step;
    }
    rpms.push(d.redline_rpm + 500.0);
    rpms.dedup();
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8);
    let mut points: Vec<Point> = std::thread::scope(|s| {
        let rpms = &rpms;
        let hs: Vec<_> = (0..threads)
            .map(|k| s.spawn(move || rpms.iter().skip(k).step_by(threads).map(|&r| run_point(d, r)).collect::<Vec<_>>()))
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    points.sort_by(|a, b| a.rpm.total_cmp(&b.rpm));
    Ok(report(d, points))
}

fn report(d: &EngineDesign, points: Vec<Point>) -> Report {
    let in_range: Vec<&Point> = points.iter().filter(|p| p.rpm >= d.idle_rpm && p.rpm <= d.redline_rpm).collect();
    let mut warnings = Vec::new();
    let sp = d.piston_speed(d.redline_rpm);
    let (max_sp, max_bar) = match d.internals {
        Internals::Cast => (20.5, 95.0),
        Internals::Forged => (25.0, 150.0),
        Internals::Billet => (28.0, 220.0),
    };
    let max_bar = if d.fuel == Fuel::Diesel { max_bar * 1.5 } else { max_bar };
    if sp > max_sp {
        warnings.push(format!("Mean piston speed is {sp:.1} m/s at redline; {} parts are good for about {max_sp}.", d.internals.label().to_lowercase()));
    }
    let peak = in_range.iter().map(|p| p.peak_bar).fold(0.0, f64::max);
    if peak > max_bar {
        warnings.push(format!("Cylinder pressure peaks at {peak:.0} bar; {} parts are good for about {max_bar:.0}.", d.internals.label().to_lowercase()));
    }
    let span = |f: &dyn Fn(&Point) -> bool| {
        let v: Vec<f64> = in_range.iter().filter(|p| f(p)).map(|p| p.rpm).collect();
        (!v.is_empty()).then(|| (v[0], v[v.len() - 1]))
    };
    if let Some((a, b)) = span(&|p| p.knocking) {
        warnings.push(format!("Knocks even with full spark retard between {a:.0} and {b:.0} rpm. Lower the compression or boost, or use higher-octane fuel."));
    } else if let Some((a, b)) = span(&|p| p.knock_limited) {
        warnings.push(format!("Spark is retarded to avoid knock between {a:.0} and {b:.0} rpm, which costs torque."));
    }
    if in_range.first().is_some_and(|p| p.torque < 0.12 * in_range.iter().map(|p| p.torque).fold(0.0, f64::max)) {
        warnings.push("Very little torque at idle speed; it may stall. Try shorter cam durations or a higher idle.".into());
    }
    // Straight-line fit of friction against crank speed, as the game models it.
    let n = in_range.len().max(1) as f64;
    let w = |p: &Point| p.rpm * PI / 30.0;
    let (mx, my) = (in_range.iter().map(|p| w(p)).sum::<f64>() / n, in_range.iter().map(|p| p.friction_torque).sum::<f64>() / n);
    let (sxy, sxx) = in_range.iter().fold((0.0, 0.0), |(a, b), p| {
        (a + (w(p) - mx) * (p.friction_torque - my), b + (w(p) - mx).powi(2))
    });
    let slope = if sxx > 0.0 { (sxy / sxx).max(0.0) } else { 0.0 };
    let heavy = if d.block == Material::Iron { 1.1 } else { 1.0 };
    let l = d.displacement_l();
    Report {
        warnings,
        static_friction: (my - slope * mx).max(1.0),
        dynamic_friction: slope,
        inertia: heavy * (0.02 + 0.042 * l) * if d.fuel == Fuel::Diesel { 1.4 } else { 1.0 },
        points,
    }
}

impl Report {
    pub fn curve(&self) -> Vec<(f64, f64)> {
        self.points.iter().map(|p| (p.rpm, p.torque)).collect()
    }
}
