//! Line charts sharing one crosshair, drawn directly with the painter.
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};

pub struct Chart<'a> {
    pub title: &'a str,
    pub unit: &'a str,
    pub points: Vec<(f64, f64)>,
    pub color: Color32,
    pub height: f32,
    pub decimals: usize,
}

fn nice(range: f64, n: f64) -> f64 {
    let raw = (range / n).max(1e-9);
    let mag = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|m| m * mag).find(|s| *s >= raw).unwrap_or(10.0 * mag)
}

/// `hover` carries the rpm under the pointer between stacked charts.
pub fn draw(ui: &mut Ui, c: &Chart, redline: f64, hover: &mut Option<f64>) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), c.height), Sense::hover());
    let visuals = ui.visuals().clone();
    let (text, faint) = (visuals.text_color(), visuals.weak_text_color());
    let p = ui.painter_at(rect);
    let small = FontId::proportional(11.0);
    p.text(rect.left_top() + vec2(2.0, 0.0), Align2::LEFT_TOP, format!("{} ({})", c.title, c.unit), FontId::proportional(13.0), text);
    let area = Rect::from_min_max(rect.min + vec2(44.0, 22.0), rect.max - vec2(14.0, 18.0));
    let (Some(first), Some(last)) = (c.points.first(), c.points.last()) else { return };
    let (x0, x1) = (first.0.min(0.0), last.0);
    let lo = c.points.iter().map(|p| p.1).fold(0.0, f64::min);
    let hi = c.points.iter().map(|p| p.1).fold(0.0, f64::max).max(1e-3);
    let ys = nice(hi - lo, 4.0);
    let (y0, y1) = ((lo / ys).floor() * ys, (hi / ys).ceil() * ys);
    let sx = |x: f64| area.left() + ((x - x0) / (x1 - x0)) as f32 * area.width();
    let sy = |y: f64| area.bottom() - ((y - y0) / (y1 - y0)) as f32 * area.height();
    let grid = Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.6));

    let mut y = y0;
    while y <= y1 + ys * 0.01 {
        p.hline(area.x_range(), sy(y), grid);
        let d = if ys < 1.0 { 1 } else { 0 };
        p.text(pos2(area.left() - 6.0, sy(y)), Align2::RIGHT_CENTER, format!("{y:.d$}"), small.clone(), faint);
        y += ys;
    }
    let xs = nice(x1 - x0, 7.0);
    let mut x = 0.0;
    while x <= x1 {
        p.text(pos2(sx(x), area.bottom() + 4.0), Align2::CENTER_TOP, format!("{x:.0}"), small.clone(), faint);
        x += xs;
    }
    if redline < x1 {
        let shade = Rect::from_min_max(pos2(sx(redline), area.top()), area.max);
        p.rect_filled(shade, 0.0, Color32::from_rgb(200, 60, 50).gamma_multiply(0.16));
        p.vline(sx(redline), area.y_range(), Stroke::new(1.0, Color32::from_rgb(210, 80, 70)));
    }
    let line: Vec<_> = c.points.iter().map(|&(x, y)| pos2(sx(x), sy(y))).collect();
    p.add(egui::Shape::line(line, Stroke::new(2.0, c.color)));

    if let Some(q) = resp.hover_pos().filter(|q| area.x_range().contains(q.x)) {
        *hover = Some(x0 + ((q.x - area.left()) / area.width()) as f64 * (x1 - x0));
    }
    let label = |rpm: f64, v: f64, tag: &str| {
        let d = c.decimals;
        p.text(pos2(area.right(), rect.top()), Align2::RIGHT_TOP, format!("{tag}{v:.d$} {} @ {rpm:.0} rpm", c.unit), FontId::proportional(13.0), text);
    };
    match hover.and_then(|h| Some((h, engineng_core::physics::lerp(&c.points, h)?))) {
        Some((h, v)) => {
            p.vline(sx(h), area.y_range(), Stroke::new(1.0, faint));
            p.circle_filled(pos2(sx(h), sy(v)), 4.0, c.color);
            label(h, v, "");
        }
        None => {
            if let Some(m) = c.points.iter().filter(|p| p.0 <= redline).max_by(|a, b| a.1.total_cmp(&b.1)) {
                p.circle_stroke(pos2(sx(m.0), sy(m.1)), 4.0, Stroke::new(1.5, c.color));
                label(m.0, m.1, "Peak ");
            }
        }
    }
}
