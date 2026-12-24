use crate::{plot, state::State};
use eframe::egui::{self, Color32, RichText, Ui};
use engineng_core::{design::*, physics::kw, scan::*, transplant::*};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

const ACCENT: Color32 = Color32::from_rgb(235, 140, 52);
const TORQUE: Color32 = Color32::from_rgb(235, 140, 52);
const POWER: Color32 = Color32::from_rgb(86, 156, 230);
const DETAIL: Color32 = Color32::from_rgb(82, 178, 140);
const GOOD: Color32 = Color32::from_rgb(96, 186, 120);
const WARN: Color32 = Color32::from_rgb(226, 178, 70);
const BAD: Color32 = Color32::from_rgb(232, 106, 92);

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Catalog,
    Designer,
    Garage,
    Setup,
}
#[derive(PartialEq, Clone, Copy)]
enum Detail {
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

/// The "fit to a car" window.
struct Fitting {
    item: Item,
    title: String,
    donor: Donor,
    search: String,
    /// Index into the catalog's parts, with its trial fit.
    hosts: Vec<(usize, Fit, Vec<String>)>,
}

pub struct App {
    s: State,
    tab: Tab,
    search: String,
    kind: Option<Kind>,
    vehicle: Option<String>,
    editing: Option<String>,
    detail: Detail,
    fitting: Option<Fitting>,
    confirm_delete: bool,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        ctx.set_theme(egui::Theme::Dark);
        ctx.all_styles_mut(|s| {
            s.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
            s.visuals.weak_text_color = Some(Color32::from_gray(150));
            s.visuals.override_text_color = Some(Color32::from_gray(222));
            s.visuals.hyperlink_color = ACCENT;
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(10.0, 5.0);
        });
        let s = State::new();
        let editing = s.library.engines.first().map(|e| e.id.clone());
        let tab = match std::env::var("ENGINENG_TAB").as_deref() {
            Ok("designer") => Tab::Designer,
            Ok("garage") => Tab::Garage,
            Ok("setup") => Tab::Setup,
            _ if s.settings.paths.game.is_none() => Tab::Setup,
            _ => Tab::Catalog,
        };
        App { s, tab, search: String::new(), kind: Some(Kind::Engine), vehicle: None, editing, detail: Detail::Boost, fitting: None, confirm_delete: false }
    }

    fn open_fitting(&mut self, item: Item, title: String) {
        if self.s.scan.is_some() || self.s.catalog.parts.is_empty() {
            return self.s.say(false, "Scan your game first, in Setup.");
        }
        match self.s.donor(&item) {
            Ok(donor) => {
                let cat = self.s.catalog.clone();
                let hosts = cat.parts.iter().enumerate()
                    .filter(|(_, p)| p.kind == Some(donor.kind))
                    .filter_map(|(i, p)| graft(&cat, p, &donor).ok().map(|g| (i, g.fit, g.notes)))
                    .filter(|h| h.1 != Fit::Unsupported)
                    .collect::<Vec<_>>();
                if hosts.is_empty() {
                    return self.s.say(false, "No installed car has a compatible part to build on.");
                }
                self.fitting = Some(Fitting { item, title, donor, search: String::new(), hosts });
            }
            Err(e) => self.s.say(false, e),
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.s.save();
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let current = self.editing.as_ref().filter(|_| self.tab == Tab::Designer)
            .and_then(|id| self.s.library.engines.iter().find(|e| e.id == *id)).cloned();
        let busy = self.s.poll(current.as_ref());
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if busy { 60 } else { 1000 }));

        egui::Panel::top("nav").show(ui, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("EngineNG").size(19.0).strong().color(ACCENT));
                ui.add_space(14.0);
                for (t, l) in [(Tab::Catalog, "Catalog"), (Tab::Designer, "Engine designer"), (Tab::Garage, "Build"), (Tab::Setup, "Setup")] {
                    let l = if t == Tab::Garage && !self.s.library.targets.is_empty() { format!("{l} ({})", self.s.library.targets.len()) } else { l.into() };
                    if ui.selectable_label(self.tab == t, RichText::new(l).size(15.0)).clicked() {
                        self.tab = t;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.s.settings.metric { "Units: Nm, kW" } else { "Units: lb-ft, hp" };
                    if ui.button(label).clicked() {
                        self.s.settings.metric = !self.s.settings.metric;
                    }
                    if let Some(j) = &self.s.scan {
                        ui.label(format!("Scanning {} of {}", j.done.load(Ordering::Relaxed), j.total.load(Ordering::Relaxed)));
                        ui.spinner();
                    }
                });
            });
            ui.add_space(5.0);
        });
        if let Some(m) = &self.s.message {
            let mut close = false;
            egui::Panel::bottom("message").show(ui, |ui| {
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    close = ui.button("Dismiss").clicked();
                    ui.add(egui::Label::new(RichText::new(&m.text).color(if m.ok { GOOD } else { BAD })).wrap());
                });
                ui.add_space(5.0);
            });
            if close {
                self.s.message = None;
            }
        }
        match self.tab {
            Tab::Catalog => self.catalog(ui),
            Tab::Designer => self.designer(ui),
            Tab::Garage => self.garage(ui),
            Tab::Setup => self.setup(ui),
        }
        self.fitting_window(ui.ctx());
    }
}

impl App {
    fn catalog(&mut self, ui: &mut Ui) {
        let cat = self.s.catalog.clone();
        let mut fit = None;
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search name, car, author or spec").desired_width(270.0));
                for k in Kind::ALL {
                    let n = cat.parts.iter().filter(|p| p.kind == Some(k)).count();
                    if ui.selectable_label(self.kind == Some(k), format!("{} ({n})", k.label())).clicked() {
                        self.kind = Some(k);
                    }
                }
                egui::ComboBox::from_id_salt("veh")
                    .selected_text(self.vehicle.as_deref().map_or("All cars", |v| cat.vehicle_name(v)).to_string())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.vehicle, None, "All cars");
                        let mut ns: Vec<&str> = cat.parts.iter().filter(|p| p.kind.is_some()).map(|p| p.namespace.as_str()).collect();
                        ns.sort_by_key(|n| cat.vehicle_name(n).to_lowercase());
                        ns.dedup();
                        for n in ns {
                            ui.selectable_value(&mut self.vehicle, Some(n.into()), cat.vehicle_name(n));
                        }
                    });
            });
            ui.separator();
            if cat.parts.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(if self.s.scan.is_some() { "Reading your cars and mods..." } else { "No parts yet. Choose your game folders to fill the catalog." });
                    if self.s.scan.is_none() && ui.button("Open Setup").clicked() {
                        self.tab = Tab::Setup;
                    }
                });
                return;
            }
            let metric = self.s.settings.metric;
            let q = self.search.to_lowercase();
            let rows: Vec<&Part> = cat.parts.iter()
                .filter(|p| p.kind == self.kind && self.vehicle.as_ref().is_none_or(|v| *v == p.namespace))
                .filter(|p| q.split_whitespace().all(|w| {
                    [&p.display, &p.name, &p.author, &p.spec, cat.vehicle_name(&p.namespace), &cat.sources[p.source].label].iter().any(|s| s.to_lowercase().contains(w))
                }))
                .collect();
            if rows.is_empty() {
                ui.label("Nothing matches. Clear the search or choose All cars.");
            }
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 44.0, rows.len(), |ui, range| {
                for p in &rows[range] {
                    ui.allocate_ui(egui::vec2(ui.available_width(), 44.0), |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.set_height(44.0);
                            if matches!(p.kind, Some(Kind::Engine | Kind::Transmission)) && ui.button("Fit to a car").clicked() {
                                fit = Some((Item::Existing { namespace: p.namespace.clone(), part: p.name.clone() }, p.display.clone()));
                            }
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&p.display).strong());
                                    let src = &cat.sources[p.source];
                                    ui.weak(cat.vehicle_name(&p.namespace));
                                    if src.is_mod {
                                        ui.label(RichText::new(format!("mod: {}", src.label)).color(ACCENT).small());
                                    }
                                });
                                ui.add(egui::Label::new(RichText::new(if metric { &p.spec } else { &p.spec_us }).weak()).truncate())
                                    .on_hover_text(format!("{}\n{}\nBy {}", p.name, p.file, if p.author.is_empty() { "unknown" } else { &p.author }));
                            });
                        });
                    });
                }
            });
        });
        if let Some((i, t)) = fit {
            self.open_fitting(i, t);
        }
    }

    fn new_design(&mut self, mut d: EngineDesign) {
        d.id = self.s.library.new_id(&d.name);
        self.editing = Some(d.id.clone());
        self.s.library.engines.push(d);
        self.confirm_delete = false;
    }

    fn designer(&mut self, ui: &mut Ui) {
        let mut add = None;
        let mut fit = None;
        let mut delete = None;
        egui::Panel::left("designs").default_size(400.0).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let name = self.editing.as_ref().and_then(|id| self.s.library.engines.iter().find(|e| e.id == *id)).map_or("Choose a design", |e| &e.name).to_string();
                egui::ComboBox::from_id_salt("pick").width(190.0).selected_text(name).show_ui(ui, |ui| {
                    for e in &self.s.library.engines {
                        if ui.selectable_label(self.editing.as_ref() == Some(&e.id), &e.name).clicked() {
                            self.editing = Some(e.id.clone());
                            self.confirm_delete = false;
                        }
                    }
                });
                if ui.button("New").clicked() {
                    add = Some(EngineDesign::default());
                }
                let cur = self.editing.as_ref().and_then(|id| self.s.library.engines.iter().find(|e| e.id == *id));
                if let Some(e) = cur {
                    if ui.button("Duplicate").clicked() {
                        add = Some(EngineDesign { name: format!("{} copy", e.name), ..e.clone() });
                    }
                }
            });
            ui.separator();
            let sounds = &self.s.sounds;
            let Some(e) = self.editing.as_ref().and_then(|id| self.s.library.engines.iter_mut().find(|e| e.id == *id)) else {
                ui.label("Start a new engine to see its dyno sheet.");
                return;
            };
            egui::Panel::bottom("actions").show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Fit to a car").strong().color(Color32::BLACK)).fill(ACCENT)).clicked() {
                        fit = Some((Item::Design(e.id.clone()), e.name.clone()));
                    }
                    if self.confirm_delete {
                        if ui.button(RichText::new("Delete for good").color(BAD)).clicked() {
                            delete = Some(e.id.clone());
                        }
                        if ui.button("Keep").clicked() {
                            self.confirm_delete = false;
                        }
                    } else if ui.button("Delete").clicked() {
                        self.confirm_delete = true;
                    }
                });
                ui.add_space(6.0);
            });
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| form(ui, e, sounds));
        });
        egui::CentralPanel::default().show(ui, |ui| self.dyno(ui));
        if let Some(d) = add {
            self.new_design(d);
        }
        if let Some((i, t)) = fit {
            self.open_fitting(i, t);
        }
        if let Some(id) = delete {
            self.s.library.engines.retain(|e| e.id != id);
            self.s.library.targets.retain(|t| t.item != Item::Design(id.clone()));
            self.editing = self.s.library.engines.first().map(|e| e.id.clone());
            self.confirm_delete = false;
        }
    }

    fn dyno(&mut self, ui: &mut Ui) {
        let Some((d, result)) = &self.s.report else {
            ui.weak("The dyno sheet appears here.");
            return;
        };
        if self.editing.as_ref() != Some(&d.id) {
            return;
        }
        let r = match result {
            Ok(r) => r,
            Err(e) => {
                ui.label(RichText::new(e).color(BAD).size(15.0));
                return;
            }
        };
        let metric = self.s.settings.metric;
        let (tk, tu) = if metric { (1.0, "Nm") } else { (0.737562, "lb-ft") };
        let (pk, pu) = if metric { (1.0, "kW") } else { (1.341022, "hp") };
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&d.name).size(18.0).strong());
                let l = d.displacement_l();
                ui.weak(format!("{l:.2} L ({:.0} cu in), {:.1} m/s piston speed at redline", l * 61.024, d.piston_speed(d.redline_rpm)));
            });
            let id = egui::Id::unique("dyno_hover");
            let mut hover: Option<f64> = ui.data(|m| m.get_temp(id)).flatten();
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
                    ui.selectable_value(&mut self.detail, k, l);
                }
            });
            let (t, u, pts, dec) = match self.detail {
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
            ui.data_mut(|m| m.insert_temp(id, hover));
            for w in &r.warnings {
                ui.label(RichText::new(w).color(WARN));
            }
        });
    }

    fn garage(&mut self, ui: &mut Ui) {
        let mut remove = None;
        let mut apply = None;
        egui::CentralPanel::default().show(ui, |ui| {
            if self.s.library.targets.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| ui.label("Nothing to build yet. Use \"Fit to a car\" on a catalog part or one of your designs."));
                return;
            }
            ui.horizontal(|ui| {
                let stale = self.s.built.as_ref() != Some(&self.s.library);
                let b = egui::Button::new(RichText::new("Build mod").strong().color(Color32::BLACK)).fill(ACCENT);
                if ui.add(b).clicked() {
                    self.s.build();
                }
                ui.weak(if stale { "Changes here reach the game after you build." } else { "The mod matches this list." });
            });
            ui.separator();
            let cat = self.s.catalog.clone();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let names: Vec<String> = self.s.library.targets.iter().map(|t| match &t.item {
                    Item::Design(id) => self.s.library.engines.iter().find(|e| e.id == *id).map_or(id.clone(), |e| e.name.clone()),
                    Item::Existing { namespace, part } => cat.find(namespace, part).map_or(part.clone(), |p| format!("{} from {}", p.display, cat.vehicle_name(namespace))),
                }).collect();
                for (i, t) in self.s.library.targets.iter_mut().enumerate() {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&names[i]).strong().size(15.0));
                            ui.weak("in");
                            ui.label(cat.vehicle_name(&t.namespace));
                        });
                        let host = cat.find(&t.namespace, &t.host_part);
                        match host {
                            Some(h) => ui.weak(format!("Mounts, nodes and visuals from: {}", h.display)),
                            None if self.s.scan.is_some() => ui.weak("Waiting for the scan..."),
                            None => ui.label(RichText::new("This car's original part is no longer installed.").color(BAD)),
                        };
                        ui.horizontal(|ui| {
                            if ui.add_enabled(host.is_some() && self.s.applying.is_none(), egui::Button::new("Apply to my car now")).on_hover_text("Builds if needed, then swaps the part into the car you are driving and respawns it.").clicked() {
                                apply = Some(t.clone());
                            }
                            ui.checkbox(&mut t.verified, "I drove it and it works");
                            if ui.button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                }
            });
        });
        if let Some(t) = apply {
            self.s.apply(&t);
        }
        if let Some(i) = remove {
            self.s.library.targets.remove(i);
        }
    }

    fn setup(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.heading("Where BeamNG.drive lives");
                ui.label("EngineNG only reads these folders, apart from its own mod in mods/unpacked/engineng and a small engineng folder for messages.");
                ui.add_space(8.0);
                let before = self.s.settings.paths.clone();
                let p = &mut self.s.settings.paths;
                folder(ui, "Game folder", "The one that contains content/vehicles.", &mut p.game, |d| d.join("content/vehicles").is_dir());
                folder(ui, "User folder", "The one that contains mods. In the launcher: Manage User Folder, then Open in Explorer.", &mut p.user, |d| d.is_dir());
                let changed = *p != before;
                ui.add_space(8.0);
                if (ui.add_enabled(self.s.scan.is_none(), egui::Button::new("Scan again")).clicked() || changed) && self.s.scan.is_none() {
                    self.s.start_scan();
                }
                let c = &self.s.catalog;
                if !c.parts.is_empty() {
                    ui.label(format!("{} parts from {} cars and mods.", c.parts.len(), c.sources.len()));
                }
                if !c.problems.is_empty() {
                    ui.add_space(8.0);
                    egui::CollapsingHeader::new(format!("{} files could not be read", c.problems.len())).show(ui, |ui| {
                        c.problems.iter().take(300).for_each(|p| {
                            ui.weak(p);
                        });
                    });
                }
            });
        });
    }

    fn fitting_window(&mut self, ctx: &egui::Context) {
        let Some(f) = &mut self.fitting else { return };
        let cat = self.s.catalog.clone();
        let mut open = true;
        let mut chosen = None;
        egui::Window::new(format!("Fit {} to a car", f.title)).id(egui::Id::unique("fit")).open(&mut open).collapsible(false)
            .default_size([640.0, 480.0]).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(format!("Pick the {} to build on. Its mounts and looks stay; its performance is replaced.", f.donor.kind.label().to_lowercase()));
            ui.add(egui::TextEdit::singleline(&mut f.search).hint_text("Search cars").desired_width(f32::INFINITY));
            ui.separator();
            let q = f.search.to_lowercase();
            let mut hosts: Vec<_> = f.hosts.iter().filter(|(i, ..)| {
                let p = &cat.parts[*i];
                q.split_whitespace().all(|w| [cat.vehicle_name(&p.namespace), &p.display, &p.name].iter().any(|s| s.to_lowercase().contains(w)))
            }).collect();
            hosts.sort_by_key(|(i, fit, _)| (cat.vehicle_name(&cat.parts[*i].namespace).to_lowercase(), *fit));
            egui::ScrollArea::vertical().auto_shrink(false).max_height(380.0).show(ui, |ui| {
                for (i, fit, notes) in hosts {
                    let p = &cat.parts[*i];
                    ui.horizontal(|ui| {
                        let t = Target { namespace: p.namespace.clone(), host_part: p.name.clone(), item: f.item.clone(), verified: false };
                        let have = self.s.library.targets.iter().any(|x| Target { verified: false, ..x.clone() } == t);
                        if ui.add_enabled(!have, egui::Button::new(if have { "Added" } else { "Add" })).clicked() {
                            chosen = Some(t);
                        }
                        let (l, c) = if *fit == Fit::Likely { ("Should work", GOOD) } else { ("Check notes", WARN) };
                        ui.label(RichText::new(l).color(c));
                        ui.label(RichText::new(cat.vehicle_name(&p.namespace)).strong());
                        ui.weak(&p.display);
                    });
                    for n in notes {
                        ui.horizontal(|ui| {
                            ui.add_space(24.0);
                            ui.add(egui::Label::new(RichText::new(n).color(WARN).small()).wrap());
                        });
                    }
                }
            });
        });
        if let Some(t) = chosen {
            self.s.library.targets.push(t);
            self.s.say(true, "Added to the Build tab.");
        }
        if !open {
            self.fitting = None;
        }
    }
}

fn folder(ui: &mut Ui, title: &str, hint: &str, path: &mut Option<PathBuf>, valid: impl Fn(&std::path::Path) -> bool) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong());
    ui.weak(hint);
    ui.horizontal(|ui| {
        if ui.button("Choose").clicked() {
            if let Some(p) = rfd::FileDialog::new().set_title(title).pick_folder() {
                *path = Some(p);
            }
        }
        match path {
            Some(p) if valid(p) => ui.label(RichText::new(p.display().to_string()).color(GOOD)),
            Some(p) => ui.label(RichText::new(format!("{} (not the right folder)", p.display())).color(BAD)),
            None => ui.label(RichText::new("Not found automatically").color(WARN)),
        };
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

fn form(ui: &mut Ui, e: &mut EngineDesign, sounds: &[String]) {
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
