use gtk4::{self as gtk, prelude::*};
use libadwaita as adw;

pub(super) enum Icon {
    Theme,
    Folder,
    Refresh,
    Search,
    Book,
    Medical,
    Tooth,
    File,
    Flask,
    Pulse,
    Bolt,
    External,
    Next,
}

// Draw in logical pixels so icons work even with incomplete icon themes.
pub(super) fn draw(icon: Icon, size: i32) -> gtk::DrawingArea {
    use std::f64::consts::{FRAC_PI_4, TAU};

    let area = gtk::DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    area.set_draw_func(move |area, cr, width, height| {
        let scale = size as f64 / 20.;
        cr.translate((width - size) as f64 / 2., (height - size) as f64 / 2.);
        cr.scale(scale, scale);
        let color = area.color();
        cr.set_source_rgb(
            color.red().into(),
            color.green().into(),
            color.blue().into(),
        );
        cr.set_line_width(1.7);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        let line = |points: &[(f64, f64)]| {
            cr.move_to(points[0].0, points[0].1);
            for &(x, y) in &points[1..] {
                cr.line_to(x, y);
            }
        };
        match icon {
            Icon::Book => {
                cr.move_to(10., 5.);
                cr.curve_to(7., 3., 5., 3., 2., 4.);
                cr.line_to(2., 16.);
                cr.curve_to(5., 15., 7., 15., 10., 17.);
                cr.curve_to(13., 15., 15., 15., 18., 16.);
                cr.line_to(18., 4.);
                cr.curve_to(15., 3., 13., 3., 10., 5.);
                cr.line_to(10., 17.);
            }
            Icon::Medical => {
                cr.rectangle(2., 5., 16., 12.);
                line(&[(7., 5.), (7., 2.), (13., 2.), (13., 5.)]);
                line(&[(7., 11.), (13., 11.)]);
                line(&[(10., 8.), (10., 14.)]);
            }
            Icon::Tooth => {
                cr.move_to(10., 4.);
                cr.curve_to(5., 1., 1., 4., 4., 11.);
                cr.curve_to(6., 20., 8., 19., 8., 14.);
                cr.curve_to(8., 10., 12., 10., 12., 14.);
                cr.curve_to(12., 19., 14., 20., 16., 11.);
                cr.curve_to(19., 4., 15., 1., 10., 4.);
                cr.close_path();
            }
            Icon::File => {
                line(&[(4., 2.), (12., 2.), (16., 6.), (16., 18.), (4., 18.)]);
                cr.close_path();
                line(&[(7., 10.), (13., 10.)]);
                line(&[(7., 14.), (11., 14.)]);
            }
            Icon::Flask => {
                line(&[(6., 2.), (14., 2.)]);
                line(&[
                    (8., 2.),
                    (8., 8.),
                    (2., 17.),
                    (18., 17.),
                    (12., 8.),
                    (12., 2.),
                ]);
                line(&[(6., 12.), (14., 12.)]);
            }
            Icon::Pulse => line(&[
                (1., 10.),
                (6., 10.),
                (9., 3.),
                (12., 17.),
                (15., 10.),
                (19., 10.),
            ]),
            Icon::Bolt => {
                line(&[
                    (12., 1.),
                    (3., 12.),
                    (9., 12.),
                    (8., 19.),
                    (17., 8.),
                    (11., 8.),
                ]);
                cr.close_path();
            }
            Icon::External => {
                line(&[(4., 16.), (16., 4.)]);
                line(&[(6., 4.), (16., 4.), (16., 14.)]);
            }
            Icon::Next => line(&[(7., 3.), (14., 10.), (7., 17.)]),
            Icon::Theme if adw::StyleManager::default().is_dark() => {
                cr.arc(10., 10., 4., 0., TAU);
                for i in 0..8 {
                    let (y, x) = (i as f64 * FRAC_PI_4).sin_cos();
                    cr.move_to(10. + 6.5 * x, 10. + 6.5 * y);
                    cr.line_to(10. + 8.5 * x, 10. + 8.5 * y);
                }
            }
            Icon::Theme => {
                cr.move_to(8., 2.);
                cr.curve_to(-2., 5., 1., 19., 11., 18.);
                cr.curve_to(14., 18., 17., 16., 18., 12.);
                cr.curve_to(11., 14., 6., 9., 8., 2.);
                cr.close_path();
            }
            Icon::Folder => {
                cr.move_to(2., 16.);
                cr.line_to(2., 4.);
                cr.line_to(8., 4.);
                cr.line_to(10., 6.);
                cr.line_to(16., 6.);
                cr.line_to(16., 9.);
                cr.move_to(2., 16.);
                cr.line_to(5., 9.);
                cr.line_to(18.5, 9.);
                cr.line_to(16., 16.);
                cr.close_path();
            }
            Icon::Refresh => {
                cr.arc(10., 10., 7., 0.2, TAU - 0.5);
                cr.move_to(16.2, 2.);
                cr.line_to(16.2, 6.7);
                cr.line_to(11.5, 6.7);
            }
            Icon::Search => {
                cr.arc(8.5, 8.5, 6., 0., TAU);
                cr.move_to(13., 13.);
                cr.line_to(18., 18.);
            }
        }
        let _ = cr.stroke();
    });
    area
}
