//! WorkforcePH HR identity. The company logo stays independent of the product mark.
use super::*;
use design::{INDIGO, LAVENDER, PURPLE, semibold};

pub(super) fn symbol(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, (size * 0.26) as u8, LAVENDER);
    let points = [
        (0.23, 0.29),
        (0.35, 0.71),
        (0.50, 0.33),
        (0.65, 0.71),
        (0.77, 0.29),
    ];
    let points = points.map(|(x, y)| rect.min + Vec2::new(x, y) * size);
    ui.painter()
        .line(points.to_vec(), Stroke::new(size * 0.105, INDIGO));
}

pub(super) fn wordmark(ui: &mut Ui, on_indigo: bool) {
    let on_dark = on_indigo || ui.visuals().dark_mode;
    let label = if on_dark { Color32::WHITE } else { INDIGO };
    let ph = if on_dark { LAVENDER } else { PURPLE };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        symbol(ui, 32.0);
        let mut job = egui::text::LayoutJob::default();
        for (run, color) in [("Workforce", label), ("PH", ph)] {
            job.append(run, 0.0, egui::TextFormat::simple(semibold(19.0), color));
        }
        ui.add(egui::Label::new(job).extend());
        ui.label(RichText::new("HR").font(semibold(12.0)).color(ph));
    });
}

pub(super) fn skyline(ui: &mut Ui, height: f32) {
    let (r, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let at = |x: f32, y: f32| egui::pos2(r.left() + r.width() * x, r.bottom() - height * y);
    let painter = ui.painter_at(r);
    painter.circle_filled(
        at(0.76, 0.68),
        height * 0.24,
        Color32::from_rgb(255, 217, 148),
    );
    for (x, w, h) in [
        (0.0, 0.16, 0.16),
        (0.13, 0.12, 0.38),
        (0.24, 0.13, 0.22),
        (0.34, 0.09, 0.62),
        (0.41, 0.16, 0.36),
        (0.66, 0.1, 0.44),
        (0.81, 0.11, 0.56),
        (0.91, 0.09, 0.3),
    ] {
        painter.rect_filled(
            egui::Rect::from_two_pos(at(x, h), at(x + w, 0.0)),
            1,
            Color32::from_rgb(98, 84, 157),
        );
    }
    for (x, w, h) in [
        (0.08, 0.13, 0.26),
        (0.27, 0.14, 0.44),
        (0.44, 0.10, 0.72),
        (0.57, 0.10, 0.93),
        (0.72, 0.14, 0.46),
    ] {
        painter.rect_filled(
            egui::Rect::from_two_pos(at(x, h), at(x + w, 0.0)),
            1,
            Color32::from_rgb(151, 135, 214),
        );
        painter.rect_filled(
            egui::Rect::from_two_pos(at(x, h), at(x + w * 0.32, 0.0)),
            0,
            Color32::from_rgb(78, 68, 145),
        );
        let rows = (height * h / 5.0) as usize;
        for row in 1..rows {
            for col in [0.52, 0.79] {
                let dot = at(x + w * col, h) + Vec2::new(0.0, 5.0 * row as f32);
                painter.rect_filled(
                    egui::Rect::from_center_size(dot, Vec2::splat(1.7)),
                    0,
                    LAVENDER,
                );
            }
        }
    }
    painter.rect_filled(
        egui::Rect::from_two_pos(at(0.0, 0.08), at(1.0, 0.0)),
        0,
        Color32::from_rgb(68, 59, 125),
    );
}

pub(super) fn sidebar_heading(
    ui: &mut Ui,
    logo: Option<&egui::TextureHandle>,
    name: &str,
    rail: bool,
    short: bool,
) {
    if rail {
        ui.vertical_centered(|ui| {
            symbol(ui, 34.0);
            ui.add_space(5.0);
            company_logo(ui, logo, name, 34.0);
        })
        .response
        .on_hover_text(format!("WorkforcePH HR · {name}"));
        ui.add_space(4.0);
        return;
    }
    wordmark(ui, true);
    if !short {
        skyline(ui, 47.0);
    }
    ui.vertical_centered(|ui| {
        company_logo(ui, logo, name, if short { 32.0 } else { 40.0 });
        ui.add(
            egui::Label::new(
                RichText::new(name)
                    .font(semibold(15.0))
                    .color(Color32::WHITE),
            )
            .truncate(),
        )
        .on_hover_text(name);
    });
    ui.add_space(5.0);
}
