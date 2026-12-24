//! The engine bench: every dimension of one engine, and its dyno sheet.
use crate::plot;
use crate::state::SimResult;
use crate::theme::*;
use eframe::egui::{self, RichText, Ui};
use engineng_core::{design::*, physics::kw};

#[derive(PartialEq, Clone, Copy)]
pub enum Detail {
    Boost,
    Ve,
    Pressure,
    Spark,
    Exhaust,
}
impl Detail {
    const ALL: [(Detail, &'static str); 5] = [
        (Detail::Boost, "Boost"),
        (Detail::Ve, "Airflow"),
        (Detail::Pressure, "Cylinder pressure"),
        (Detail::Spark, "Combustion timing"),
        (Detail::Exhaust, "Exhaust heat"),
    ];
}

pub fn dyno(ui: &mut Ui, report: &Option<(EngineDesign, SimResult)>, id: &str, metric: bool, detail: &mut Detail) {
    let Some((d, result)) = report else {
        ui.weak("The dyno sheet appears here.");
        return;
    };
    if d.id != id {
        return;
    }
    let r = match result {
        Ok(r) => r,
        Err(e) => {
            ui.label(RichText::new(e).color(BAD).size(15.0));
            return;
        }
    };
    let (tk, tu) = if metric { (1.0, "Nm") } else { (0.737562, "lb-ft") };
    let (pk, pu) = if metric { (1.0, "kW") } else { (1.341022, "hp") };
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&d.name).size(18.0).strong());
            let l = d.displacement_l();
            ui.weak(format!("{l:.2} L ({:.0} cu in), {:.1} m/s piston speed at redline", l * 61.024, d.piston_speed(d.redline_rpm)));
        });
        let key = egui::Id::unique("dyno_hover");
        let mut hover: Option<f64> = ui.data(|m| m.get_temp(key)).flatten();
        let last = hover;
        hover = None;
        let mut now = last;
        let h = ((ui.available_height() - 90.0) / 3.0).clamp(150.0, 260.0);
        let series = |f: &dyn Fn(&engineng_core::sim::Point) -> f64| r.points.iter().map(|p| (p.rpm, f(p))).collect::<Vec<_>>();
        let mut chart = |ui: &mut Ui, title: &str, unit: &str, points, color, decimals| {
            let mut hv = now;
            let c = plot::Chart { title, unit, points, color, height: h, decimals };
            let before = ui.input(|i| i.pointer.hover_pos());
            let top = ui.cursor().min.y;
            plot::draw(ui, &c, d.redline_rpm, &mut hv);
            if before.is_some_and(|q| q.y >= top && q.y <= top + h) {
                hover = hv;
                now = hv;
            }
        };
        chart(ui, "Torque at the crank", tu, series(&|p| p.torque * tk), TORQUE, 0);
        chart(ui, "Power", pu, series(&|p| kw(p.torque, p.rpm) * pk), POWER, 0);
        ui.horizontal_wrapped(|ui| {
            for (k, l) in Detail::ALL {
                ui.selectable_value(detail, k, l);
            }
        });
        let (t, u, pts, dec) = match *detail {
            Detail::Boost => ("Manifold boost", "psi", series(&|p| p.boost_psi), 1),
            Detail::Ve => ("Volumetric efficiency", "%", series(&|p| p.ve * 100.0), 0),
            Detail::Pressure => ("Peak cylinder pressure", "bar", series(&|p| p.peak_bar), 0),
            Detail::Spark => ("50% burn point", "° after top dead centre", series(&|p| p.ca50), 1),
            Detail::Exhaust => ("Exhaust temperature", "°C", series(&|p| p.exhaust_k - 273.0), 0),
        };
        chart(ui, t, u, pts, DETAIL, dec);
        if ui.input(|i| i.pointer.hover_pos()).is_none() {
            hover = None;
        }
        ui.data_mut(|m| m.insert_temp(key, hover));
        for w in &r.warnings {
            ui.label(RichText::new(w).color(WARN));
        }
    });
}

fn num(ui: &mut Ui, label: &str, hint: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, suffix: &str) {
    ui.label(label).on_hover_text(hint);
    let decimals = if speed < 0.05 { 2 } else if speed < 0.5 { 1 } else { 0 };
    ui.add(egui::DragValue::new(v).range(range).clamp_existing_to_range(false).speed(speed).suffix(suffix).max_decimals(decimals)).on_hover_text(hint);
    ui.end_row();
}

fn pick<T: PartialEq + Copy + 'static>(ui: &mut Ui, label: &str, v: &mut T, all: &[T], name: impl Fn(T) -> &'static str) {
    ui.label(label);
    egui::ComboBox::from_id_salt(label).selected_text(name(*v)).show_ui(ui, |ui| {
        for a in all {
            ui.selectable_value(v, *a, name(*a));
        }
    });
    ui.end_row();
}

fn section(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong()).default_open(true).show(ui, |ui| {
        egui::Grid::new(title).num_columns(2).spacing([18.0, 7.0]).min_col_width(140.0).show(ui, add);
    });
}

pub fn form(ui: &mut Ui, e: &mut EngineDesign, sounds: &[String]) {
    ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(f32::INFINITY).char_limit(60));
    section(ui, "Block", |ui| {
        pick(ui, "Layout", &mut e.layout, Layout::ALL, Layout::label);
        ui.label("Cylinders");
        ui.add(egui::DragValue::new(&mut e.cylinders).range(1..=16).speed(0.05));
        ui.end_row();
        num(ui, "Bore", "Cylinder diameter", &mut e.bore_mm, 30.0..=200.0, 0.1, " mm");
        num(ui, "Stroke", "Piston travel", &mut e.stroke_mm, 25.0..=250.0, 0.1, " mm");
        num(ui, "Rod length", "Centre to centre", &mut e.rod_mm, 40.0..=500.0, 0.2, " mm");
        num(ui, "Compression", "Static compression ratio", &mut e.compression, 5.0..=25.0, 0.02, ":1");
        pick(ui, "Block material", &mut e.block, Material::ALL, Material::label);
        pick(ui, "Internals", &mut e.internals, Internals::ALL, Internals::label);
    });
    section(ui, "Head and cams", |ui| {
        ui.label("Valves per cylinder");
        ui.add(egui::DragValue::new(&mut e.valves_per_cyl).range(2..=6).speed(0.03));
        ui.end_row();
        num(ui, "Intake valve", "Head diameter of each intake valve", &mut e.intake_valve_mm, 10.0..=90.0, 0.1, " mm");
        num(ui, "Exhaust valve", "Head diameter of each exhaust valve", &mut e.exhaust_valve_mm, 10.0..=80.0, 0.1, " mm");
        num(ui, "Valve lift", "Peak lift, both cams", &mut e.lift_mm, 3.0..=20.0, 0.05, " mm");
        num(ui, "Intake duration", "Seat to seat, crank degrees. Longer favours high rpm.", &mut e.intake_duration, 150.0..=360.0, 0.5, "°");
        num(ui, "Exhaust duration", "Seat to seat, crank degrees", &mut e.exhaust_duration, 150.0..=360.0, 0.5, "°");
        num(ui, "Intake centreline", "Degrees after top dead centre", &mut e.intake_center, 80.0..=140.0, 0.5, "°");
        num(ui, "Exhaust centreline", "Degrees before top dead centre", &mut e.exhaust_center, 80.0..=140.0, 0.5, "°");
    });
    section(ui, "Breathing", |ui| {
        num(ui, "Intake runner", "Longer runners move the tuned peak to lower rpm", &mut e.runner_mm, 80.0..=1000.0, 1.0, " mm");
        num(ui, "Throttle bore", "Total equivalent diameter", &mut e.throttle_mm, 15.0..=250.0, 0.2, " mm");
        num(ui, "Exhaust pipe", "Total equivalent diameter", &mut e.exhaust_mm, 15.0..=250.0, 0.2, " mm");
        let mut k = match e.induction { Induction::Natural => 0, Induction::Turbo { .. } => 1, Induction::Blower { .. } => 2 };
        let was = k;
        pick(ui, "Induction", &mut k, &[0, 1, 2], |k| ["Natural", "Turbocharger", "Supercharger"][k as usize]);
        if k != was {
            e.induction = match k {
                0 => Induction::Natural,
                1 => Induction::Turbo { boost_psi: 10.0, size: 0.4, intercooler: 0.7 },
                _ => Induction::Blower { boost_psi: 8.0, kind: BlowerKind::Roots, intercooler: 0.6 },
            };
        }
        let cooler = |ui: &mut Ui, v: &mut f64| {
            ui.label("Intercooler");
            ui.add(egui::Slider::new(v, 0.0..=0.95).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).on_hover_text("Share of the compression heat removed");
            ui.end_row();
        };
        match &mut e.induction {
            Induction::Natural => {}
            Induction::Turbo { boost_psi, size, intercooler } => {
                num(ui, "Boost limit", "Wastegate pressure", boost_psi, 1.0..=80.0, 0.1, " psi");
                ui.label("Turbo size");
                ui.add(egui::Slider::new(size, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).on_hover_text("Small spools early and chokes early; large does the reverse");
                ui.end_row();
                cooler(ui, intercooler);
            }
            Induction::Blower { boost_psi, kind, intercooler } => {
                num(ui, "Boost at redline", "", boost_psi, 1.0..=60.0, 0.1, " psi");
                pick(ui, "Blower type", kind, BlowerKind::ALL, BlowerKind::label);
                cooler(ui, intercooler);
            }
        }
    });
    section(ui, "Fuel and limits", |ui| {
        let was = e.fuel;
        pick(ui, "Fuel", &mut e.fuel, Fuel::ALL, Fuel::label);
        if was != e.fuel && (was == Fuel::Diesel || e.fuel == Fuel::Diesel) {
            (e.lambda, e.compression) = if e.fuel == Fuel::Diesel { (1.4, 17.0) } else { (0.9, 10.0) };
        }
        num(ui, "Lambda", "1.00 is a chemically exact mixture; lower is richer", &mut e.lambda, 0.65..=3.0, 0.005, "");
        num(ui, "Idle", "", &mut e.idle_rpm, 300.0..=3000.0, 5.0, " rpm");
        num(ui, "Redline", "", &mut e.redline_rpm, 1500.0..=20000.0, 20.0, " rpm");
        ui.label("Sound");
        let text = if e.sound.is_empty() { "Keep the car's own" } else { &e.sound }.to_string();
        egui::ComboBox::from_id_salt("sound").selected_text(text).show_ui(ui, |ui| {
            ui.selectable_value(&mut e.sound, String::new(), "Keep the car's own");
            for s in sounds {
                ui.selectable_value(&mut e.sound, s.clone(), s);
            }
        });
        ui.end_row();
    });
}
