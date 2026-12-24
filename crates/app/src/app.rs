use crate::bench::{self, Detail};
use crate::canvas::{self, Canvas, Event, Selected};
use crate::state::State;
use crate::theme::*;
use eframe::egui::{self, vec2, Color32, Key, RichText, Sense, Ui};
use engineng_core::{design::*, drivetrain::*, physics, scan::*};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Canvas,
    Bench,
    Setup,
}

pub struct App {
    s: State,
    page: Page,
    current: Option<String>,
    canvas: Canvas,
    search: String,
    shelf: Kind,
    /// Block being dragged from the parts shelf.
    dragging: Option<Block>,
    detail: Detail,
    results: bool,
    confirm_delete: bool,
    undo: Vec<Library>,
    redo: Vec<Library>,
    settled: Library,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        ctx.set_theme(egui::Theme::Dark);
        ctx.all_styles_mut(|s| {
            s.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
            s.visuals.weak_text_color = Some(MUTED);
            s.visuals.override_text_color = Some(Color32::from_gray(222));
            s.visuals.panel_fill = PANEL;
            s.visuals.window_fill = PANEL;
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(10.0, 5.0);
        });
        let mut s = State::new();
        if s.library.drivetrains.is_empty() {
            // Open on something that already works.
            let engine = s.library.engines.first().cloned().unwrap_or_else(|| {
                let e = EngineDesign::default();
                s.library.engines.push(e.clone());
                e
            });
            let d = Drivetrain::preset(Preset::Awd, s.library.new_id("My first drivetrain"), "My first drivetrain".into(), Item::Design(engine.id));
            s.library.drivetrains.push(d);
        }
        let page = match std::env::var("ENGINENG_PAGE").as_deref() {
            Ok("bench") => Page::Bench,
            Ok("setup") => Page::Setup,
            _ => Page::Canvas,
        };
        App {
            current: s.library.drivetrains.first().map(|d| d.id.clone()),
            settled: s.library.clone(),
            s, page, canvas: Canvas::default(), search: String::new(), shelf: Kind::Engine, dragging: None,
            detail: Detail::Boost, results: false, confirm_delete: false, undo: vec![], redo: vec![],
        }
    }

    fn drivetrain(&self) -> Option<&Drivetrain> {
        self.s.library.drivetrains.iter().find(|d| Some(&d.id) == self.current.as_ref())
    }
    fn drivetrain_mut(&mut self) -> Option<&mut Drivetrain> {
        let id = self.current.as_ref();
        self.s.library.drivetrains.iter_mut().find(|d| Some(&d.id) == id)
    }
    fn engine_item(&self) -> Option<Item> {
        self.drivetrain()?.nodes.iter().find_map(|n| match &n.block { Block::Engine(i) => Some(i.clone()), _ => None })
    }

    fn new_engine(&mut self, from: Option<&EngineDesign>) -> Item {
        let mut e = from.cloned().unwrap_or_default();
        if from.is_some() {
            e.name = format!("{} copy", e.name);
        }
        e.id = self.s.library.new_id(&e.name);
        let id = e.id.clone();
        self.s.library.engines.push(e);
        Item::Design(id)
    }

    /// Put a block on the canvas. It takes over from one doing the same job,
    /// so swapping an engine keeps its wiring.
    fn place(&mut self, block: Block, at: Option<egui::Vec2>) {
        let Some(d) = self.drivetrain_mut() else { return };
        let role = block.role();
        let same = d.nodes.iter().find(|n| n.block.role() == role && role < 4).map(|n| n.id);
        let id = if let Some(id) = same {
            let gearbox = matches!(block, Block::Gearbox { .. });
            d.node_mut(id).unwrap().block = block;
            if gearbox {
                d.match_coupling(id);
            }
            id
        } else {
            let p = at.unwrap_or(vec2(120.0, 200.0));
            d.add(block, p.x.clamp(-620.0, 670.0), p.y.clamp(-250.0, 250.0))
        };
        self.canvas.selected = Some(Selected::Node(id));
    }

    /// Record a step once the mouse is up, so a drag undoes in one go.
    fn track_undo(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let (undo, redo) = ctx.input_mut(|i| {
            let redo = i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z) || i.consume_key(egui::Modifiers::COMMAND, Key::Y);
            (!typing && i.consume_key(egui::Modifiers::COMMAND, Key::Z), !typing && redo)
        });
        if undo || redo {
            let (from, to) = if undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
            if let Some(l) = from.pop() {
                to.push(std::mem::replace(&mut self.s.library, l));
                self.settled = self.s.library.clone();
                if self.drivetrain().is_none() {
                    self.current = self.s.library.drivetrains.first().map(|d| d.id.clone());
                }
                self.canvas.selected = None;
            }
        } else if !typing && !ctx.input(|i| i.pointer.any_down()) && self.settled != self.s.library {
            self.undo.push(std::mem::replace(&mut self.settled, self.s.library.clone()));
            self.redo.clear();
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.s.save();
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let engine = match self.engine_item() {
            Some(Item::Design(id)) => self.s.library.engines.iter().find(|e| e.id == id).cloned(),
            _ => None,
        };
        let busy = self.s.poll(engine.as_ref());
        if std::mem::take(&mut self.s.show_results) {
            self.results = true;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if busy { 60 } else { 1000 }));

        self.top_bar(ui);
        self.toast(ui.ctx());
        match self.page {
            Page::Canvas => {
                egui::Panel::left("shelf").exact_size(236.0).show(ui, |ui| self.shelf(ui));
                egui::Panel::right("inspector").exact_size(268.0).show(ui, |ui| self.inspector(ui));
                egui::CentralPanel::default().frame(egui::Frame::new().fill(CANVAS)).show(ui, |ui| self.stage(ui));
            }
            Page::Bench => self.bench(ui),
            Page::Setup => self.setup(ui),
        }
        self.results_window(ui.ctx());
        self.track_undo(ui.ctx());
    }
}

impl App {
    /// Messages float over the page so the canvas never shifts under the mouse.
    fn toast(&mut self, ctx: &egui::Context) {
        let Some(m) = &self.s.message else { return };
        if m.since.elapsed().as_secs_f32() > m.seconds {
            self.s.message = None;
            return;
        }
        let mut close = false;
        egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -64.0]).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).fill(BLOCK).show(ui, |ui| {
                ui.set_max_width(560.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(&m.text).color(if m.ok { GOOD } else { BAD })).wrap());
                    close = ui.button("Dismiss").clicked();
                });
            });
        });
        if close {
            self.s.message = None;
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        egui::Panel::top("nav").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("EngineNG").size(19.0).strong().color(ACCENT));
                ui.add_space(8.0);
                if self.page != Page::Canvas {
                    if ui.button("Back to drivetrain").clicked() {
                        self.page = Page::Canvas;
                    }
                } else {
                    if let Some(d) = self.drivetrain_mut() {
                        ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(170.0).char_limit(50)).on_hover_text("This name shows in the game");
                    }
                    ui.menu_button("Open", |ui| {
                        let list: Vec<_> = self.s.library.drivetrains.iter().map(|d| (d.id.clone(), d.name.clone())).collect();
                        for (id, name) in list {
                            if ui.selectable_label(Some(&id) == self.current.as_ref(), name).clicked() {
                                self.current = Some(id);
                                self.canvas.selected = None;
                                self.confirm_delete = false;
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button("New", |ui| {
                        for (p, label) in Preset::ALL {
                            if ui.button(label).clicked() {
                                let engine = self.engine_item().unwrap_or_else(|| self.new_engine(None));
                                let id = self.s.library.new_id(label);
                                self.s.library.drivetrains.push(Drivetrain::preset(p, id.clone(), label.into(), engine));
                                self.current = Some(id);
                                self.canvas.selected = None;
                                self.canvas.reset_view();
                                ui.close();
                            }
                        }
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.page == Page::Canvas && ui.button("Setup").clicked() {
                        self.page = Page::Setup;
                    }
                    if ui.button(if self.s.settings.metric { "Nm, km/h" } else { "lb-ft, mph" }).on_hover_text("Switch units").clicked() {
                        self.s.settings.metric = !self.s.settings.metric;
                    }
                    if self.page == Page::Canvas {
                        let ready = self.drivetrain().is_some_and(|d| d.plan().is_ok()) && self.s.build.is_none();
                        if ui.add_enabled(ready && self.s.applying.is_none(), egui::Button::new("Try in my car")).on_hover_text("Swaps it into the car you are driving and respawns it").clicked() {
                            if let Some(id) = self.current.clone() {
                                self.s.apply(&id);
                            }
                        }
                        let b = egui::Button::new(RichText::new("Make mod for every car").strong().color(Color32::BLACK)).fill(ACCENT);
                        if ui.add_enabled(ready, b).clicked() {
                            self.s.start_build(None);
                        }
                    }
                    let job = self.s.build.as_ref().map(|j| ("Making car", &j.done, &j.total)).or(self.s.scan.as_ref().map(|j| ("Reading", &j.done, &j.total)));
                    if let Some((what, a, b)) = job {
                        ui.weak(format!("{what} {} of {}", a.load(Ordering::Relaxed), b.load(Ordering::Relaxed)));
                        ui.spinner();
                    }
                });
            });
            ui.add_space(6.0);
        });
    }

    /// Everything that can be put on the canvas.
    fn shelf(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        ui.label(RichText::new("Drag onto the car").strong());
        let mut place = None;
        let generic = [
            Block::Clutch,
            Block::converter(),
            Block::gearbox(GearKind::Manual),
            Block::gearbox(GearKind::Automatic),
            Block::gearbox(GearKind::DualClutch),
            Block::Transfer { kind: DiffKind::LimitedSlip, rear: 0.6 },
            Block::Diff { kind: DiffKind::LimitedSlip, ratio: 3.9 },
        ];
        egui::Grid::new("blocks").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
            let name = |b: &Block| match b { Block::Gearbox { kind, .. } => kind.label().to_string(), b => b.title().into() };
            let mut i = 0;
            let mut cell = |ui: &mut Ui, label: &str, b: Option<&Block>| {
                let (r, resp) = ui.allocate_exact_size(vec2(106.0, 50.0), Sense::click_and_drag());
                let hot = resp.hovered() || resp.dragged();
                ui.painter().rect_filled(r, 7.0, if hot { BLOCK.gamma_multiply(1.5) } else { BLOCK });
                let shown = b.cloned().unwrap_or(Block::Engine(Item::Design(String::new())));
                canvas::icon(ui.painter(), r.center() - vec2(0.0, 9.0), 9.0, &shown, block_color(&shown));
                ui.painter().text(r.center_bottom() - vec2(0.0, 5.0), egui::Align2::CENTER_BOTTOM, label, egui::FontId::proportional(11.5), Color32::from_gray(215));
                i += 1;
                if i % 2 == 0 {
                    ui.end_row();
                }
                resp.on_hover_cursor(egui::CursorIcon::Grab)
            };
            let new = cell(ui, "New engine", None).on_hover_text("Design one from bore and stroke up");
            if new.clicked() {
                place = Some(None);
            }
            for b in &generic {
                let r = cell(ui, &name(b), Some(b));
                if r.drag_started() {
                    self.dragging = Some(b.clone());
                }
                if r.clicked() {
                    place = Some(Some(b.clone()));
                }
            }
        });
        match place {
            Some(None) => {
                let e = self.new_engine(None);
                self.place(Block::Engine(e), None);
                self.page = Page::Bench;
            }
            Some(Some(b)) => self.place(b, None),
            None => {}
        }

        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            for (k, l) in [(Kind::Engine, "Engines"), (Kind::Transmission, "Gearboxes")] {
                ui.selectable_value(&mut self.shelf, k, l);
            }
        });
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search yours and the game's").desired_width(f32::INFINITY));
        let cat = self.s.catalog.clone();
        let q = self.search.to_lowercase();
        let hit = |t: &[&str]| q.split_whitespace().all(|w| t.iter().any(|s| s.to_lowercase().contains(w)));
        let metric = self.s.settings.metric;
        // (title, detail, block)
        let mut rows: Vec<(String, String, Item)> = Vec::new();
        if self.shelf == Kind::Engine {
            rows.extend(self.s.library.engines.iter().filter(|e| hit(&[&e.name]))
                .map(|e| (e.name.clone(), format!("Yours, {:.1} L", e.displacement_l()), Item::Design(e.id.clone()))));
        }
        rows.extend(cat.parts.iter().filter(|p| p.kind == Some(self.shelf) && hit(&[&p.display, &p.name, &p.spec, cat.vehicle_name(&p.namespace), &cat.sources[p.source].label]))
            .map(|p| (p.display.clone(), format!("{}: {}", cat.vehicle_name(&p.namespace), if metric { &p.spec } else { &p.spec_us }), Item::Existing { namespace: p.namespace.clone(), part: p.name.clone() })));
        if cat.parts.is_empty() && self.s.scan.is_none() {
            ui.weak("Choose your game folder in Setup to use real engines and gearboxes here.");
        }
        let mut chosen = None;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 38.0, rows.len(), |ui, range| {
            for (title, detail, item) in &rows[range] {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click_and_drag());
                if resp.hovered() || resp.dragged() {
                    ui.painter().rect_filled(r, 5.0, BLOCK);
                }
                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                p.text(r.left_top() + vec2(6.0, 4.0), egui::Align2::LEFT_TOP, title, egui::FontId::proportional(13.0), Color32::from_gray(228));
                p.text(r.left_top() + vec2(6.0, 20.0), egui::Align2::LEFT_TOP, detail, egui::FontId::proportional(11.0), MUTED);
                let (go, drag) = (resp.clicked(), resp.drag_started());
                resp.on_hover_text(format!("{title}\n{detail}"));
                if go || drag {
                    chosen = Some((item.clone(), drag));
                }
            }
        });
        if let Some((item, drag)) = chosen {
            match self.block_from(item) {
                Some(b) if drag => self.dragging = Some(b),
                Some(b) => self.place(b, None),
                None => self.s.say(false, "This gearbox has no readable gear ratios."),
            }
        }
    }

    fn block_from(&self, item: Item) -> Option<Block> {
        let Item::Existing { namespace, part } = &item else { return Some(Block::Engine(item)) };
        let p = self.s.catalog.find(namespace, part)?;
        if p.kind == Some(Kind::Engine) {
            return Some(Block::Engine(item));
        }
        let ph = physics::resolve(&self.s.catalog, p)?;
        let kind = GearKind::from_device(&ph.device_type)?;
        let g = ph.gear_ratios();
        let reverse = g.iter().copied().find(|r| *r < 0.0).map_or(3.4, f64::abs);
        let ratios: Vec<f64> = if kind == GearKind::Cvt {
            let n = |k: &str, or| ph.props.get(k).and_then(|v| v.as_f64()).unwrap_or(or);
            vec![n("maxGearRatio", 2.6), n("minGearRatio", 0.42)]
        } else {
            g.into_iter().filter(|r| *r > 0.0).collect()
        };
        (!ratios.is_empty()).then(|| Block::Gearbox { kind, name: p.display.clone(), reverse, ratios })
    }

    fn stage(&mut self, ui: &mut Ui) {
        let Some(mut d) = self.drivetrain().cloned() else {
            ui.centered_and_justified(|ui| ui.weak("Choose New above to start a drivetrain."));
            return;
        };
        let problems = d.plan().err().unwrap_or_default();
        egui::Panel::bottom("status").exact_size(62.0).show(ui, |ui| {
            ui.add_space(6.0);
            if problems.is_empty() {
                ui.label(RichText::new("Complete. Ready to go into every car.").color(GOOD));
                for a in d.advice() {
                    ui.label(RichText::new(a).color(WARN));
                }
            }
            for p in problems.iter().take(2) {
                ui.label(RichText::new(&p.text).color(WARN));
            }
            ui.add_space(4.0);
        });
        let mut canvas = std::mem::take(&mut self.canvas);
        let (view, event) = canvas.show(ui, &mut d, &problems, |b| self.label(b), self.dragging.as_ref());
        self.canvas = canvas;
        let typing = ui.ctx().egui_wants_keyboard_input();
        if !typing && ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
            match self.canvas.selected.take() {
                Some(Selected::Node(id)) => d.remove(id),
                Some(Selected::Link(l)) => d.links.retain(|x| *x != l),
                None => {}
            }
        }
        if let Some(slot) = self.drivetrain_mut() {
            *slot = d;
        }
        match event {
            Some(Event::Refused(e)) => {
                self.s.say(false, e);
                self.s.message.as_mut().unwrap().seconds = 5.0;
            }
            Some(Event::OpenEngine) => self.open_engine(),
            None => {}
        }
        // Finish a drag that started on the shelf.
        if let Some(b) = &self.dragging {
            let pos = ui.input(|i| i.pointer.hover_pos());
            if let Some(q) = pos {
                let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("ghost")));
                let r = egui::Rect::from_center_size(q, canvas::SIZE * 0.8);
                p.rect_filled(r, 7.0, BLOCK);
                canvas::icon(&p, r.center(), 12.0, b, block_color(b));
            }
            if !ui.input(|i| i.pointer.any_down()) {
                let b = self.dragging.take().unwrap();
                if let Some(q) = pos.filter(|q| view.contains(*q)) {
                    let at = view.to_world(q);
                    self.place(b, Some(at));
                }
            }
        }
    }

    fn label(&self, b: &Block) -> (String, String) {
        match b {
            Block::Engine(item) => {
                let name = match item {
                    Item::Design(id) => self.s.library.engines.iter().find(|e| e.id == *id).map(|e| e.name.clone()),
                    Item::Existing { namespace, part } => self.s.catalog.find(namespace, part).map(|p| p.display.clone()),
                };
                let info = self.s.curve(item).and_then(|(c, _, red)| physics::peaks(&c, red)).map_or(String::new(), |p| {
                    if self.s.settings.metric { format!("{:.0} kW", p.2) } else { format!("{:.0} hp", p.2 * 1.341022) }
                });
                (name.unwrap_or("Missing engine".into()), info)
            }
            Block::Clutch => ("Clutch".into(), "Friction".into()),
            Block::Converter { stall_ratio, .. } => ("Converter".into(), format!("{stall_ratio:.1}x at stall")),
            Block::Gearbox { kind, ratios, name, .. } => (
                if name.is_empty() { kind.label().into() } else { name.clone() },
                if *kind == GearKind::Cvt { "Stepless".into() } else { format!("{}-speed", ratios.len()) },
            ),
            Block::Transfer { kind, rear } => ("Transfer".into(), if *kind == DiffKind::Locked { "Locked".into() } else { format!("{:.0}:{:.0} F:R", (1.0 - rear) * 100.0, rear * 100.0) }),
            Block::Diff { kind, ratio } => (format!("{ratio:.2} diff"), kind.label().into()),
            _ => (String::new(), String::new()),
        }
    }

    fn open_engine(&mut self) {
        match self.engine_item() {
            Some(Item::Design(_)) => self.page = Page::Bench,
            Some(_) => self.s.say(true, "This engine comes from the game or a mod, so its internals can't be edited. Choose New engine to design your own."),
            None => {}
        }
    }

    fn inspector(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        let metric = self.s.settings.metric;
        let curve = self.engine_item().and_then(|i| self.s.curve(&i));
        let selected = self.canvas.selected;
        let Some(d) = self.drivetrain().cloned() else { return };
        match selected {
            Some(Selected::Link(l)) if d.links.contains(&l) => {
                ui.label(RichText::new("Connection").size(17.0).strong());
                let t = |id| d.node(id).map_or("", |n| n.block.title());
                ui.label(format!("{} to {}", t(l.from), t(l.to).to_lowercase()));
                if ui.button("Disconnect").clicked() {
                    if let Some(d) = self.drivetrain_mut() {
                        d.links.retain(|x| *x != l);
                    }
                    self.canvas.selected = None;
                }
                return;
            }
            Some(Selected::Node(id)) if d.node(id).is_some() => return self.block_panel(ui, id, curve),
            _ => {}
        }
        // Nothing selected: how the whole car behaves.
        ui.label(RichText::new("How it drives").size(17.0).strong());
        let Ok(plan) = d.plan() else {
            ui.weak("Finish the drivetrain to see gearing and speeds.");
            self.delete_drivetrain(ui);
            return;
        };
        if let Some((c, _, red)) = &curve {
            mini_dyno(ui, c, *red, metric);
            let (kind, final_drive) = (&plan.gearbox, plan.rear.or(plan.front).map_or(1.0, |x| x.1));
            if let Block::Gearbox { ratios, .. } = kind {
                ui.add_space(6.0);
                ui.label(RichText::new("Top speed in each gear").strong()).on_hover_text("At redline on a typical 25-inch tyre, before air resistance");
                let speeds: Vec<f64> = ratios.iter().map(|r| speed_kmh(*red, *r, final_drive) * if metric { 1.0 } else { 0.621371 }).collect();
                let max = speeds.iter().copied().fold(1.0, f64::max);
                for (i, v) in speeds.iter().enumerate() {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::hover());
                    let bar = r.with_max_x(r.left() + 24.0 + (r.width() - 90.0) * (*v / max) as f32).with_min_x(r.left() + 24.0).shrink2(vec2(0.0, 3.0));
                    ui.painter().rect_filled(bar, 3.0, POWER);
                    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, (i + 1).to_string(), egui::FontId::proportional(12.5), MUTED);
                    ui.painter().text(egui::pos2(bar.right() + 6.0, r.center().y), egui::Align2::LEFT_CENTER, format!("{v:.0} {}", if metric { "km/h" } else { "mph" }), egui::FontId::proportional(12.5), Color32::from_gray(220));
                }
            }
        } else {
            ui.weak("Running the engine...");
        }
        self.delete_drivetrain(ui);
    }

    fn delete_drivetrain(&mut self, ui: &mut Ui) {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if self.confirm_delete {
                if ui.button(RichText::new("Delete it").color(BAD)).clicked() {
                    let id = self.current.take();
                    self.s.library.drivetrains.retain(|d| Some(&d.id) != id.as_ref());
                    self.current = self.s.library.drivetrains.first().map(|d| d.id.clone());
                    self.confirm_delete = false;
                }
                if ui.button("Keep it").clicked() {
                    self.confirm_delete = false;
                }
            } else if ui.button("Delete drivetrain").clicked() {
                self.confirm_delete = true;
            }
        });
    }

    fn block_panel(&mut self, ui: &mut Ui, id: u32, curve: Option<(Vec<(f64, f64)>, f64, f64)>) {
        let metric = self.s.settings.metric;
        let (mut open, mut duplicate, mut remove, mut kind_changed) = (false, false, false, false);
        let Some(mut n) = self.drivetrain().and_then(|d| d.node(id)).cloned() else { return };
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            canvas::icon(ui.painter(), r.center(), 11.0, &n.block, block_color(&n.block));
            ui.label(RichText::new(n.block.title()).size(17.0).strong());
        });
        let wheels = n.block.is_wheels();
        match &mut n.block {
            Block::Engine(item) => {
                let (a, b) = self.label(&Block::Engine(item.clone()));
                ui.label(RichText::new(a).strong());
                ui.weak(b);
                if let Some((c, _, red)) = &curve {
                    mini_dyno(ui, c, *red, metric);
                }
                if matches!(item, Item::Design(_)) {
                    open = ui.add(egui::Button::new(RichText::new("Open engine bench").strong().color(Color32::BLACK)).fill(ACCENT)).clicked();
                    duplicate = ui.button("Work on a copy").clicked();
                } else {
                    ui.weak("From the game or a mod. Its real performance data is used.");
                }
            }
            Block::Clutch => {
                ui.weak("For manual and sequential gearboxes. The game sizes it to the engine.");
            }
            Block::Converter { stall_ratio, diameter_m } => {
                ui.label("Torque multiplication at stall");
                ui.add(egui::Slider::new(stall_ratio, 1.2..=3.0).fixed_decimals(2).suffix("x"));
                ui.label("Diameter").on_hover_text("Smaller lets the engine rev higher before the car moves");
                ui.add(egui::Slider::new(diameter_m, 0.18..=0.45).custom_formatter(|v, _| format!("{:.0} mm", v * 1000.0)).custom_parser(|s| s.trim_end_matches("mm").trim().parse::<f64>().ok().map(|v| v / 1000.0)));
            }
            Block::Gearbox { kind, name, reverse, ratios } => {
                let was = *kind;
                egui::ComboBox::from_id_salt("gk").selected_text(kind.label()).show_ui(ui, |ui| {
                    for k in GearKind::ALL {
                        ui.selectable_value(kind, k, k.label());
                    }
                });
                if was != *kind {
                    kind_changed = true;
                    name.clear();
                    if (was == GearKind::Cvt) != (*kind == GearKind::Cvt) {
                        if let Block::Gearbox { ratios: r, .. } = Block::gearbox(*kind) {
                            *ratios = r;
                        }
                    }
                }
                gear_editor(ui, *kind, reverse, ratios);
            }
            Block::Transfer { kind, rear } => {
                diff_kind(ui, kind);
                if *kind != DiffKind::Locked {
                    ui.label("Torque split");
                    ui.add(egui::Slider::new(rear, 0.0..=1.0).step_by(0.05).custom_formatter(|v, _| format!("{:.0}% rear", v * 100.0)));
                }
            }
            Block::Diff { kind, ratio } => {
                diff_kind(ui, kind);
                ui.label("Final drive").on_hover_text("Higher accelerates harder; lower goes faster");
                ui.add(egui::Slider::new(ratio, 1.5..=7.0).fixed_decimals(2).suffix(":1"));
            }
            _ => {
                let driven = self.drivetrain().is_some_and(|d| d.source_of(id).is_some());
                ui.weak(if driven { "Driven." } else { "Free-rolling. Connect a differential to drive them." });
            }
        }
        if !wheels {
            ui.add_space(12.0);
            remove = ui.button("Remove block").clicked();
        }
        if let Some(d) = self.drivetrain_mut() {
            if let Some(slot) = d.node_mut(id) {
                *slot = n;
            }
            if kind_changed {
                d.match_coupling(id);
            }
            if remove {
                d.remove(id);
                self.canvas.selected = None;
            }
        }
        if duplicate {
            if let Some(Item::Design(e)) = self.engine_item() {
                let from = self.s.library.engines.iter().find(|x| x.id == e).cloned();
                let copy = self.new_engine(from.as_ref());
                self.place(Block::Engine(copy), None);
            }
        }
        if open || duplicate {
            self.page = Page::Bench;
        }
    }

    fn bench(&mut self, ui: &mut Ui) {
        let Some(Item::Design(id)) = self.engine_item() else {
            self.page = Page::Canvas;
            return;
        };
        egui::Panel::left("engine").default_size(350.0).show(ui, |ui| {
            ui.add_space(8.0);
            let sounds = &self.s.sounds;
            if let Some(e) = self.s.library.engines.iter_mut().find(|e| e.id == id) {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| bench::form(ui, e, sounds));
            } else {
                ui.label("This engine was deleted. Choose another from the shelf.");
            }
        });
        egui::CentralPanel::default().show(ui, |ui| bench::dyno(ui, &self.s.report, &id, self.s.settings.metric, &mut self.detail));
    }

    fn results_window(&mut self, ctx: &egui::Context) {
        let Some(b) = &self.s.built else { return };
        if !self.results {
            return;
        }
        let mut open = true;
        let cat = &self.s.catalog;
        egui::Window::new("Your mod is ready").open(&mut open).collapsible(false).resizable(false).default_width(560.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label("In BeamNG, open the vehicle selector, choose any car below, and pick the configuration starting with [NG]. The first time, restart the game so it finds the mod.");
            egui::ScrollArea::vertical().max_height(380.0).auto_shrink([false, true]).show(ui, |ui| {
                for d in &b.library.drivetrains {
                    let cars: Vec<_> = b.cars.iter().filter(|c| c.design == d.id).collect();
                    let skipped: Vec<_> = b.skipped.iter().filter(|s| s.0 == d.id).collect();
                    ui.add_space(8.0);
                    if cars.is_empty() && skipped.is_empty() {
                        ui.label(RichText::new(format!("{}: left out because it is not finished", d.name)).color(WARN));
                        continue;
                    }
                    ui.label(RichText::new(format!("{}: {} car{}", d.name, cars.len(), if cars.len() == 1 { "" } else { "s" })).strong().color(GOOD));
                    let (easy, multi): (Vec<_>, Vec<_>) = cars.iter().partition(|c| c.picks.len() == 1);
                    let names = |v: &[&&engineng_core::fleet::CarBuild]| v.iter().map(|c| cat.vehicle_name(&c.namespace)).collect::<Vec<_>>().join(", ");
                    if !easy.is_empty() {
                        ui.label(format!("Also a single pick in the parts menu, under the engine: {}", names(&easy)));
                    }
                    if !multi.is_empty() {
                        ui.label(format!("Use the configuration or Try in my car: {}", names(&multi)));
                    }
                    if !skipped.is_empty() {
                        egui::CollapsingHeader::new(format!("{} not possible", skipped.len())).id_salt(&d.id).show(ui, |ui| {
                            for (_, s) in skipped {
                                ui.weak(format!("{}: {}", cat.vehicle_name(&s.namespace), s.reason));
                            }
                        });
                    }
                }
            });
        });
        self.results = open;
    }

    fn setup(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.heading("Where BeamNG.drive lives");
                ui.label("EngineNG only reads these folders, apart from its own mod in mods/unpacked/engineng and a small engineng folder for messages.");
                let before = self.s.settings.paths.clone();
                let p = &mut self.s.settings.paths;
                folder(ui, "Game folder", "The one that contains content/vehicles.", &mut p.game, |d| d.join("content/vehicles").is_dir());
                folder(ui, "User folder", "The one that contains mods. In the launcher: Manage User Folder, then Open in Explorer.", &mut p.user, |d| d.is_dir());
                let changed = *p != before;
                ui.add_space(10.0);
                if ui.add_enabled(self.s.scan.is_none(), egui::Button::new("Scan again")).clicked() || changed {
                    self.s.start_scan();
                }
                let c = &self.s.catalog;
                if !c.parts.is_empty() {
                    let n = |k| c.parts.iter().filter(|p| p.kind == Some(k)).count();
                    ui.label(format!("{} cars, {} engines, {} gearboxes.", engineng_core::fleet::cars(c).len(), n(Kind::Engine), n(Kind::Transmission)));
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
}

fn diff_kind(ui: &mut Ui, kind: &mut DiffKind) {
    ui.horizontal_wrapped(|ui| {
        for k in DiffKind::ALL {
            ui.selectable_value(kind, k, k.label());
        }
    });
}

/// Gears as bars you drag, with exact values beside them.
fn gear_editor(ui: &mut Ui, kind: GearKind, reverse: &mut f64, ratios: &mut Vec<f64>) {
    let cvt = kind == GearKind::Cvt;
    if !cvt {
        ui.horizontal(|ui| {
            ui.label(format!("{} gears", ratios.len()));
            if ui.add_enabled(ratios.len() > 1, egui::Button::new("-")).clicked() {
                ratios.pop();
            }
            if ui.add_enabled(ratios.len() < 12, egui::Button::new("+")).clicked() {
                ratios.push((ratios.last().copied().unwrap_or(3.5) * 0.8 * 100.0).round() / 100.0);
            }
        });
    }
    let max = ratios.iter().copied().chain([*reverse, 4.0]).fold(0.0, f64::max);
    let bar = |ui: &mut Ui, label: String, v: &mut f64| {
        ui.horizontal(|ui| {
            ui.add_sized([26.0, 18.0], egui::Label::new(RichText::new(label).color(MUTED)));
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 66.0, 18.0), Sense::click_and_drag());
            if let Some(q) = resp.interact_pointer_pos() {
                let x = ((q.x - r.left()) / r.width()).clamp(0.02, 1.0) as f64;
                *v = (x * max * 100.0).round() / 100.0;
            }
            ui.painter().rect_filled(r, 4.0, BLOCK);
            ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * (*v / max).min(1.0) as f32), 4.0, if resp.hovered() || resp.dragged() { POWER.gamma_multiply(1.2) } else { POWER });
            resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            ui.add(egui::DragValue::new(v).range(0.1..=20.0).speed(0.01).fixed_decimals(2));
        });
    };
    let n = ratios.len();
    for (i, r) in ratios.iter_mut().enumerate() {
        bar(ui, if cvt { if i == 0 { "Low".into() } else if i + 1 == n { "High".into() } else { (i + 1).to_string() } } else { (i + 1).to_string() }, r);
    }
    if !cvt {
        bar(ui, "R".into(), reverse);
    }
}

fn mini_dyno(ui: &mut Ui, curve: &[(f64, f64)], redline: f64, metric: bool) {
    let pts: Vec<(f64, f64)> = curve.iter().copied().filter(|p| p.0 <= redline).collect();
    let Some((t, tr, p, pr)) = physics::peaks(&pts, redline) else { return };
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 110.0), Sense::hover());
    ui.painter().rect_filled(r, 6.0, CANVAS);
    let a = r.shrink(10.0);
    for (f, max, col) in [(&(|x: &(f64, f64)| x.1) as &dyn Fn(&(f64, f64)) -> f64, t, TORQUE), (&|x| physics::kw(x.1, x.0), p, POWER)] {
        let line = pts.iter().map(|x| egui::pos2(a.left() + (x.0 / redline) as f32 * a.width(), a.bottom() - (f(x) / max.max(1.0)).max(0.0) as f32 * a.height())).collect();
        ui.painter().add(egui::Shape::line(line, egui::Stroke::new(2.0, col)));
    }
    let (t, tu, p, pu) = if metric { (t, "Nm", p, "kW") } else { (t * 0.737562, "lb-ft", p * 1.341022, "hp") };
    ui.label(RichText::new(format!("{t:.0} {tu} at {tr:.0} rpm")).color(TORQUE));
    ui.label(RichText::new(format!("{p:.0} {pu} at {pr:.0} rpm")).color(POWER));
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

