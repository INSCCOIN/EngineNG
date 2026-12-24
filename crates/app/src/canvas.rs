//! The drivetrain canvas: a car seen from above, with blocks wired together.
use crate::theme::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use engineng_core::drivetrain::{can_link, Block, Drivetrain, Link, Problem};

pub const SIZE: Vec2 = vec2(138.0, 72.0);
const WHEELS: Vec2 = vec2(54.0, 420.0);
/// World area kept in view: the car plus a margin.
const WORLD: Vec2 = vec2(1215.0, 540.0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Selected {
    Node(u32),
    Link(Link),
}

#[derive(Default)]
pub struct Canvas {
    zoom: f32,
    pan: Vec2,
    /// Output being dragged: block, port.
    wire: Option<(u32, usize)>,
    pub selected: Option<Selected>,
}

pub enum Event {
    /// A connection was refused, and why.
    Refused(&'static str),
    OpenEngine,
}

pub struct View {
    rect: Rect,
    scale: f32,
    center: Vec2,
}
impl View {
    fn to_screen(&self, x: f32, y: f32) -> Pos2 {
        self.rect.center() + (vec2(x, y) + self.center) * self.scale
    }
    pub fn to_world(&self, p: Pos2) -> Vec2 {
        (p - self.rect.center()) / self.scale - self.center
    }
    pub fn contains(&self, p: Pos2) -> bool {
        self.rect.contains(p)
    }
}

fn size_of(b: &Block) -> Vec2 {
    if b.is_wheels() { WHEELS } else { SIZE }
}

/// Where a line leaves or enters a block: the middle of the facing side.
fn anchor(r: Rect, toward: Pos2, spread: f32) -> (Pos2, Vec2) {
    let d = toward - r.center();
    if d.x.abs() * r.height() >= d.y.abs() * r.width() {
        let s = d.x.signum();
        (pos2(if s > 0.0 { r.right() } else { r.left() }, r.center().y + spread), vec2(s, 0.0))
    } else {
        let s = d.y.signum();
        (pos2(r.center().x + spread, if s > 0.0 { r.bottom() } else { r.top() }), vec2(0.0, s))
    }
}

fn bezier(a: (Pos2, Vec2), b: (Pos2, Vec2)) -> Vec<Pos2> {
    let k = (a.0.distance(b.0) * 0.4).clamp(8.0, 120.0);
    let (c1, c2) = (a.0 + a.1 * k, b.0 + b.1 * k);
    (0..=24).map(|i| {
        let t = i as f32 / 24.0;
        let u = 1.0 - t;
        let v = a.0.to_vec2() * (u * u * u) + c1.to_vec2() * (3.0 * u * u * t) + c2.to_vec2() * (3.0 * u * t * t) + b.0.to_vec2() * (t * t * t);
        v.to_pos2()
    }).collect()
}

fn distance(line: &[Pos2], p: Pos2) -> f32 {
    line.windows(2).map(|w| {
        let d = w[1] - w[0];
        let t = if d.length_sq() > 0.0 { ((p - w[0]).dot(d) / d.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
        (w[0] + d * t).distance(p)
    }).fold(f32::MAX, f32::min)
}

/// A small pictogram per block type.
pub fn icon(p: &Painter, c: Pos2, r: f32, b: &Block, col: Color32) {
    let s = Stroke::new((r * 0.14).max(1.0), col);
    match b {
        Block::Engine(_) => {
            for i in 0..3 {
                let x = c.x + (i as f32 - 1.0) * r * 0.66;
                p.rect_stroke(Rect::from_center_size(pos2(x, c.y - r * 0.25), vec2(r * 0.46, r * 0.95)), 1.0, s, StrokeKind::Middle);
            }
            p.rect_filled(Rect::from_center_size(pos2(c.x, c.y + r * 0.6), vec2(r * 2.0, r * 0.4)), 1.0, col);
        }
        Block::Clutch => {
            p.vline(c.x - r * 0.25, c.y - r..=c.y + r, Stroke::new(s.width * 1.8, col));
            p.vline(c.x + r * 0.25, c.y - r..=c.y + r, Stroke::new(s.width * 1.8, col));
            p.hline(c.x - r..=c.x - r * 0.25, c.y, s);
            p.hline(c.x + r * 0.25..=c.x + r, c.y, s);
        }
        Block::Converter { .. } => {
            p.circle_stroke(c, r * 0.95, s);
            p.circle_stroke(c, r * 0.4, s);
            for i in 0..6 {
                let v = Vec2::angled(i as f32 * std::f32::consts::TAU / 6.0);
                p.line_segment([c + v * r * 0.4, c + v * r * 0.95], s);
            }
        }
        Block::Gearbox { .. } | Block::Transfer { .. } => {
            let gears: &[(f32, f32, f32)] = if matches!(b, Block::Gearbox { .. }) { &[(-0.42, 0.1, 0.55), (0.55, -0.15, 0.38)] } else { &[(0.0, -0.5, 0.4), (0.0, 0.5, 0.4)] };
            for (x, y, g) in gears {
                let q = c + vec2(*x, *y) * r;
                p.circle_stroke(q, g * r, s);
                for i in 0..8 {
                    let v = Vec2::angled(i as f32 * std::f32::consts::TAU / 8.0);
                    p.line_segment([q + v * *g * r, q + v * (*g + 0.17) * r], s);
                }
            }
        }
        Block::Diff { .. } => {
            p.circle_stroke(c, r * 0.55, s);
            p.vline(c.x, c.y - r..=c.y - r * 0.55, s);
            p.vline(c.x, c.y + r * 0.55..=c.y + r, s);
            p.line_segment([c + vec2(-0.3, -0.3) * r, c + vec2(0.3, 0.3) * r], s);
            p.line_segment([c + vec2(-0.3, 0.3) * r, c + vec2(0.3, -0.3) * r], s);
        }
        _ => {
            p.circle_stroke(c, r * 0.9, s);
        }
    }
}

fn car_outline(p: &Painter, v: &View) {
    let line = Stroke::new(1.5, Color32::from_rgb(52, 57, 64));
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(v.to_screen(x0, y0), v.to_screen(x1, y1));
    let z = v.scale;
    p.rect(r(-570.0, -222.0, 620.0, 222.0), 90.0 * z, Color32::from_rgb(24, 27, 31), line, StrokeKind::Middle);
    // Windscreen, roof and rear glass, just enough to say which way is forward.
    let faint = Stroke::new(1.0, Color32::from_rgb(38, 42, 48));
    p.rect_stroke(r(-150.0, -178.0, 380.0, 178.0), 40.0 * z, faint, StrokeKind::Middle);
    p.rect_stroke(r(-60.0, -156.0, 270.0, 156.0), 26.0 * z, faint, StrokeKind::Middle);
    let f = FontId::proportional((12.0 * z).max(9.0));
    p.text(v.to_screen(-556.0, 0.0), Align2::LEFT_CENTER, "FRONT", f.clone(), Color32::from_rgb(92, 98, 106));
    p.text(v.to_screen(606.0, 0.0), Align2::RIGHT_CENTER, "REAR", f, Color32::from_rgb(92, 98, 106));
}

impl Canvas {
    pub fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    /// `label` gives each block its two lines of text.
    pub fn show(&mut self, ui: &mut Ui, d: &mut Drivetrain, problems: &[Problem], label: impl Fn(&Block) -> (String, String), dropping: Option<&Block>) -> (View, Option<Event>) {
        if self.zoom == 0.0 {
            self.zoom = 1.0;
        }
        let mut event = None;
        let (rect, bg) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let fit = (rect.width() / WORLD.x).min(rect.height() / WORLD.y);
        if bg.hovered() {
            let (scroll, pointer) = ui.input(|i| (i.smooth_scroll_delta().y + (i.zoom_delta() - 1.0) * 300.0, i.pointer.hover_pos()));
            if let (true, Some(q)) = (scroll != 0.0, pointer) {
                let old = fit * self.zoom;
                self.zoom = (self.zoom * (1.0 + scroll * 0.002)).clamp(0.5, 3.0);
                // Keep the point under the cursor still.
                self.pan += (q - rect.center()) * (1.0 / (fit * self.zoom) - 1.0 / old);
            }
        }
        if bg.dragged() {
            self.pan += bg.drag_delta() / (fit * self.zoom);
        }
        if bg.clicked() {
            self.selected = None;
        }
        if bg.double_clicked() {
            self.reset_view();
        }
        let v = View { rect, scale: fit * self.zoom, center: self.pan + vec2(-25.0, 0.0) };
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, CANVAS);
        car_outline(&p, &v);

        // Move blocks first so wires follow without a frame of lag.
        let mut hits = Vec::new();
        for n in &mut d.nodes {
            let r = Rect::from_center_size(v.to_screen(n.x, n.y), size_of(&n.block) * v.scale);
            let sense = if n.block.is_wheels() { Sense::click() } else { Sense::click_and_drag() };
            let resp = ui.interact(r.intersect(rect), ui.scope_id().with(("node", n.id)), sense);
            if resp.dragged() && self.wire.is_none() {
                let m = resp.drag_delta() / v.scale;
                n.x = (n.x + m.x).clamp(-620.0, 670.0);
                n.y = (n.y + m.y).clamp(-250.0, 250.0);
            }
            if resp.clicked() || resp.drag_started() {
                self.selected = Some(Selected::Node(n.id));
            }
            if resp.double_clicked() && matches!(n.block, Block::Engine(_)) {
                event = Some(Event::OpenEngine);
            }
            hits.push((n.id, resp));
        }
        let boxes: Vec<(u32, Rect)> = d.nodes.iter().map(|n| (n.id, Rect::from_center_size(v.to_screen(n.x, n.y), size_of(&n.block) * v.scale))).collect();
        let rect_of = |id: u32| boxes.iter().find(|b| b.0 == id).map(|b| b.1);
        let pointer = ui.input(|i| i.pointer.hover_pos());

        // Wires.
        let t = ui.input(|i| i.time) as f32;
        let flowing = problems.is_empty();
        let over_block = hits.iter().any(|h| h.1.hovered());
        let mut outs: Vec<(u32, usize, Pos2)> = Vec::new();
        for l in d.links.clone() {
            let (Some(a), Some(mut b)) = (rect_of(l.from), rect_of(l.to)) else { continue };
            if d.node(l.to).is_some_and(|n| n.block.is_wheels()) {
                b = Rect::from_center_size(b.center(), Vec2::splat(22.0 * v.scale)); // the hub
            }
            // Two outputs that leave the same side need separating.
            let twin = d.links.iter().find(|o| o.from == l.from && o.port != l.port).and_then(|o| rect_of(o.to));
            let same_side = twin.is_some_and(|q| anchor(a, q.center(), 0.0).1 == anchor(a, b.center(), 0.0).1);
            let spread = if same_side { (l.port as f32 - 0.5) * 26.0 * v.scale } else { 0.0 };
            let start = anchor(a, b.center(), spread);
            let line = bezier(start, anchor(b, a.center(), 0.0));
            outs.push((l.from, l.port, start.0));
            let sel = self.selected == Some(Selected::Link(l));
            let hot = !over_block && self.wire.is_none() && pointer.is_some_and(|q| rect.contains(q) && distance(&line, q) < 7.0 && q.distance(start.0) > 10.0);
            if hot {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                if bg.clicked() {
                    self.selected = Some(Selected::Link(l));
                }
            }
            let col = d.node(l.from).map_or(MUTED, |n| block_color(&n.block));
            let w = if sel || hot { 6.0 } else { 4.0 } * v.scale.max(0.6);
            p.add(egui::Shape::line(line.clone(), Stroke::new(w, if sel { Color32::WHITE } else { col.gamma_multiply(if flowing { 0.9 } else { 0.5 }) })));
            if flowing {
                for k in 0..2 {
                    let f = ((t * 0.55 + k as f32 * 0.5).fract() * 24.0).min(23.99);
                    let i = f as usize;
                    p.circle_filled(line[i] + (line[i + 1] - line[i]) * f.fract(), 3.4 * v.scale.max(0.6), Color32::from_gray(235));
                }
            }
        }

        // Blocks.
        let wire_from = self.wire.and_then(|w| d.node(w.0).map(|n| n.block.clone()));
        for n in &d.nodes {
            let r = rect_of(n.id).unwrap();
            let col = block_color(&n.block);
            let sel = self.selected == Some(Selected::Node(n.id));
            let bad = problems.iter().any(|q| q.node == Some(n.id));
            let accepts = wire_from.as_ref().map(|f| can_link(f, &n.block).is_ok());
            let target = accepts == Some(true) || dropping.is_some_and(|b| b.role() == n.block.role() && b.role() < 4 && pointer.is_some_and(|q| r.contains(q)));
            let fade = if accepts == Some(false) && self.wire.map(|w| w.0) != Some(n.id) { 0.35 } else { 1.0 };
            let edge = if target { Stroke::new(2.5, GOOD) } else if sel { Stroke::new(2.5, Color32::WHITE) } else if bad { Stroke::new(2.0, BAD) } else { Stroke::new(1.0, Color32::from_rgb(70, 75, 82)) };
            let z = v.scale;
            if n.block.is_wheels() {
                let driven = d.source_of(n.id).is_some();
                let c = if driven { DETAIL } else { Color32::from_rgb(74, 80, 88) };
                p.line_segment([r.center_top() + vec2(0.0, 30.0 * z), r.center_bottom() - vec2(0.0, 30.0 * z)], Stroke::new(7.0 * z, c.gamma_multiply(0.8 * fade)));
                for y in [r.top() + 22.0 * z, r.bottom() - 22.0 * z] {
                    let w = Rect::from_center_size(pos2(r.center().x, y), vec2(84.0, 40.0) * z);
                    p.rect(w, 9.0 * z, Color32::from_rgb(33, 36, 40).gamma_multiply(fade), if edge.width > 1.0 { edge } else { Stroke::new(2.0, c.gamma_multiply(fade)) }, StrokeKind::Middle);
                    for i in 1..6 {
                        let x = w.left() + w.width() * i as f32 / 6.0;
                        p.vline(x, w.top() + 5.0 * z..=w.bottom() - 5.0 * z, Stroke::new(1.0, Color32::from_rgb(58, 63, 70).gamma_multiply(fade)));
                    }
                }
                p.circle_filled(r.center(), 11.0 * z, CANVAS);
                p.circle_stroke(r.center(), 11.0 * z, Stroke::new(3.0 * z, c.gamma_multiply(fade)));
                continue;
            }
            p.rect(r, 8.0 * z, BLOCK.gamma_multiply(fade), edge, StrokeKind::Middle);
            p.rect_filled(Rect::from_min_size(r.min, vec2(5.0 * z, r.height())), 8.0 * z, col.gamma_multiply(fade));
            icon(&p, pos2(r.left() + 25.0 * z, r.center().y), 12.0 * z, &n.block, col.gamma_multiply(fade));
            let (a, b) = label(&n.block);
            let a = if a.chars().count() > 13 { a.chars().take(12).collect::<String>().trim_end().to_string() + "…" } else { a };
            let clip = p.with_clip_rect(r.shrink(3.0).intersect(rect));
            let x = r.left() + 45.0 * z;
            clip.text(pos2(x, r.center().y - 10.0 * z), Align2::LEFT_CENTER, a, FontId::proportional(14.5 * z), Color32::from_gray(232).gamma_multiply(fade));
            clip.text(pos2(x, r.center().y + 10.0 * z), Align2::LEFT_CENTER, b, FontId::proportional(12.5 * z), MUTED.gamma_multiply(fade));
        }

        // Output handles, drawn over blocks. Drag one to another block.
        for n in &d.nodes {
            for port in 0..n.block.outputs() {
                let r = rect_of(n.id).unwrap();
                let at = outs.iter().find(|o| o.0 == n.id && o.1 == port).map_or_else(
                    || pos2(r.right(), r.center().y + if n.block.outputs() == 2 { (port as f32 - 0.5) * 26.0 * v.scale } else { 0.0 }), |o| o.2);
                let hit = Rect::from_center_size(at, Vec2::splat((28.0 * v.scale).max(22.0)));
                let resp = ui.interact(hit.intersect(rect), ui.scope_id().with(("out", n.id, port)), Sense::drag());
                let linked = outs.iter().any(|o| o.0 == n.id && o.1 == port);
                let resp = if linked { resp } else { resp.on_hover_text("Drag to another block to connect") };
                if resp.drag_started() {
                    self.wire = Some((n.id, port));
                }
                let col = block_color(&n.block);
                let live = resp.hovered() || self.wire == Some((n.id, port));
                p.circle(at, if live { 8.0 } else { 5.5 } * v.scale.max(0.7), if live { Color32::WHITE } else { col }, Stroke::new(2.0, CANVAS));
            }
        }
        if let Some((from, port)) = self.wire {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            if let (Some(a), Some(q)) = (rect_of(from), pointer) {
                p.add(egui::Shape::line(bezier(anchor(a, q, 0.0), (q, Vec2::ZERO)), Stroke::new(3.0, Color32::WHITE)));
            }
            if !ui.input(|i| i.pointer.any_down()) {
                self.wire = None;
                if let Some(to) = pointer.and_then(|q| boxes.iter().rev().find(|b| b.1.expand(6.0).contains(q))).map(|b| b.0).filter(|t| *t != from) {
                    if let Err(e) = d.try_link(from, port, to) {
                        event = Some(Event::Refused(e));
                    }
                }
            }
        }
        if flowing {
            ui.ctx().request_repaint();
        }
        (v, event)
    }
}
