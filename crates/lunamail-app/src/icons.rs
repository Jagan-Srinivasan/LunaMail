//! Outline icons drawn on a 20x20 grid, so they look the same on every system.

use eframe::egui::{
    epaint::PathShape, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, Vec2,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Icon {
    Menu, Inbox, Star, StarFilled, Send, Draft, Mail, MailOpen, Spam, Trash, Compose,
    Archive, Refresh, Settings, Sun, Moon, Back, Reply, Forward, Close, Attach,
    Filter, MoreVert, Label, Smile, Pane,
    Minimize, PopOut, Link, ListBullet, ListNumbered, Quote, Indent, Outdent,
    Clock, Save, Check, ChevronDown, People,
}

pub fn draw(painter: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let k = size / 20.0;
    let at = |x: f32, y: f32| center + Vec2::new(x - 10.0, y - 10.0) * k;
    let stroke = Stroke::new(1.6 * k, color);
    let pts = |v: &[(f32, f32)]| v.iter().map(|&(x, y)| at(x, y)).collect::<Vec<_>>();
    let line = |v: &[(f32, f32)]| {
        painter.add(Shape::line(pts(v), stroke));
    };
    let closed = |v: &[(f32, f32)]| {
        painter.add(Shape::closed_line(pts(v), stroke));
    };
    let arc = |cx: f32, cy: f32, r: f32, from: f32, to: f32| {
        let v: Vec<Pos2> = (0..=20)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 20.0).to_radians();
                at(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        painter.add(Shape::line(v, stroke));
    };
    match icon {
        Icon::Menu => {
            for y in [5.0, 10.0, 15.0] {
                line(&[(3.0, y), (17.0, y)]);
            }
        }
        Icon::Inbox => {
            closed(&[(3.0, 3.0), (17.0, 3.0), (17.0, 17.0), (3.0, 17.0)]);
            line(&[(3.0, 12.0), (7.0, 12.0), (8.5, 14.0), (11.5, 14.0), (13.0, 12.0), (17.0, 12.0)]);
        }
        Icon::Star | Icon::StarFilled => {
            let v: Vec<Pos2> = (0..10)
                .map(|i| {
                    let a = (-90.0 + 36.0 * i as f32).to_radians();
                    let r = if i % 2 == 0 { 8.0 } else { 3.6 };
                    at(10.0 + r * a.cos(), 10.5 + r * a.sin())
                })
                .collect();
            if icon == Icon::StarFilled {
                // A star is concave, so fill it as a fan around its centre.
                for i in 0..10 {
                    painter.add(Shape::Path(PathShape::convex_polygon(
                        vec![at(10.0, 10.5), v[i], v[(i + 1) % 10]],
                        color,
                        Stroke::NONE,
                    )));
                }
            }
            painter.add(Shape::closed_line(v, stroke));
        }
        Icon::Send => {
            closed(&[(3.0, 3.5), (17.5, 10.0), (3.0, 16.5), (4.5, 10.0)]);
            line(&[(4.5, 10.0), (11.0, 10.0)]);
        }
        Icon::Draft => {
            line(&[(12.0, 2.5), (5.0, 2.5), (5.0, 17.5), (15.0, 17.5), (15.0, 5.5), (12.0, 2.5), (12.0, 5.5), (15.0, 5.5)]);
            line(&[(7.5, 10.0), (12.5, 10.0)]);
            line(&[(7.5, 13.5), (12.5, 13.5)]);
        }
        Icon::Mail => {
            closed(&[(2.5, 4.5), (17.5, 4.5), (17.5, 15.5), (2.5, 15.5)]);
            line(&[(2.5, 4.5), (10.0, 10.5), (17.5, 4.5)]);
        }
        Icon::MailOpen => {
            closed(&[(2.5, 8.0), (10.0, 2.5), (17.5, 8.0), (17.5, 17.0), (2.5, 17.0)]);
            line(&[(2.5, 8.0), (10.0, 13.0), (17.5, 8.0)]);
        }
        Icon::Spam => {
            closed(&[(6.5, 2.5), (13.5, 2.5), (17.5, 6.5), (17.5, 13.5), (13.5, 17.5), (6.5, 17.5), (2.5, 13.5), (2.5, 6.5)]);
            line(&[(10.0, 6.0), (10.0, 11.0)]);
            painter.circle_filled(at(10.0, 14.0), 1.1 * k, color);
        }
        Icon::Trash => {
            line(&[(3.0, 5.0), (17.0, 5.0)]);
            line(&[(7.5, 5.0), (7.5, 2.5), (12.5, 2.5), (12.5, 5.0)]);
            line(&[(5.0, 5.0), (5.0, 17.5), (15.0, 17.5), (15.0, 5.0)]);
            line(&[(8.2, 8.5), (8.2, 14.0)]);
            line(&[(11.8, 8.5), (11.8, 14.0)]);
        }
        Icon::Compose => {
            closed(&[(3.0, 14.0), (13.0, 4.0), (16.0, 7.0), (6.0, 17.0), (3.0, 17.0)]);
            line(&[(11.0, 6.0), (14.0, 9.0)]);
        }
        Icon::Archive => {
            closed(&[(2.5, 3.0), (17.5, 3.0), (17.5, 6.5), (2.5, 6.5)]);
            line(&[(3.5, 6.5), (3.5, 17.0), (16.5, 17.0), (16.5, 6.5)]);
            line(&[(10.0, 8.5), (10.0, 14.0)]);
            line(&[(7.5, 11.5), (10.0, 14.0), (12.5, 11.5)]);
        }
        Icon::Refresh => {
            arc(10.0, 10.0, 6.5, 20.0, 320.0);
            line(&[(15.5, 2.5), (15.5, 6.5), (11.5, 6.5)]);
        }
        Icon::Settings => {
            let v: Vec<(f32, f32)> = (0..32)
                .map(|i| {
                    let a = (i as f32 * 11.25).to_radians();
                    let r = if (i / 2) % 2 == 0 { 8.0 } else { 6.0 };
                    (10.0 + r * a.cos(), 10.0 + r * a.sin())
                })
                .collect();
            closed(&v);
            painter.circle_stroke(at(10.0, 10.0), 2.6 * k, stroke);
        }
        Icon::Sun => {
            painter.circle_stroke(at(10.0, 10.0), 3.5 * k, stroke);
            for i in 0..8 {
                let a = (i as f32 * 45.0).to_radians();
                let (s, c) = a.sin_cos();
                line(&[(10.0 + 6.0 * c, 10.0 + 6.0 * s), (10.0 + 8.5 * c, 10.0 + 8.5 * s)]);
            }
        }
        Icon::Moon => {
            arc(10.0, 10.0, 7.0, 10.0, 260.0);
            arc(13.9, 6.1, 5.2, 55.0, 215.0);
        }
        Icon::Back => {
            line(&[(17.0, 10.0), (3.5, 10.0)]);
            line(&[(9.0, 4.5), (3.5, 10.0), (9.0, 15.5)]);
        }
        Icon::Reply => {
            line(&[(8.0, 4.5), (3.0, 9.5), (8.0, 14.5)]);
            line(&[(3.0, 9.5), (12.0, 9.5), (15.5, 11.5), (17.0, 16.0)]);
        }
        Icon::Forward => {
            line(&[(12.0, 4.5), (17.0, 9.5), (12.0, 14.5)]);
            line(&[(17.0, 9.5), (8.0, 9.5), (4.5, 11.5), (3.0, 16.0)]);
        }
        Icon::Attach => {
            line(&[(13.5, 6.0), (13.5, 14.0)]);
            arc(10.0, 14.0, 3.5, 0.0, 180.0);
            line(&[(6.5, 14.0), (6.5, 5.0)]);
            arc(9.0, 5.0, 2.5, 180.0, 360.0);
            line(&[(11.5, 5.0), (11.5, 13.5)]);
        }
        Icon::Close => {
            line(&[(5.0, 5.0), (15.0, 15.0)]);
            line(&[(15.0, 5.0), (5.0, 15.0)]);
        }
        Icon::Filter => {
            // Gmail-style search options: three slider rails with knobs.
            for y in [5.0, 10.0, 15.0] {
                line(&[(3.0, y), (17.0, y)]);
            }
            line(&[(7.0, 3.0), (7.0, 7.0)]);
            line(&[(13.0, 8.0), (13.0, 12.0)]);
            line(&[(8.0, 13.0), (8.0, 17.0)]);
        }
        Icon::MoreVert => {
            for y in [4.5, 10.0, 15.5] {
                painter.circle_filled(at(10.0, y), 1.5 * k, color);
            }
        }
        Icon::Label => {
            closed(&[(2.5, 9.0), (9.0, 2.5), (17.5, 2.5), (17.5, 11.0), (11.0, 17.5)]);
            painter.circle_filled(at(13.5, 6.5), 1.4 * k, color);
        }
        Icon::Pane => {
            closed(&[(2.5, 4.0), (17.5, 4.0), (17.5, 16.0), (2.5, 16.0)]);
            line(&[(12.0, 4.0), (12.0, 16.0)]);
        }
        Icon::Smile => {
            painter.circle_stroke(at(10.0, 10.0), 7.5 * k, stroke);
            painter.circle_filled(at(7.3, 8.2), 1.1 * k, color);
            painter.circle_filled(at(12.7, 8.2), 1.1 * k, color);
            arc(10.0, 10.0, 4.0, 25.0, 155.0);
        }
        Icon::Minimize => {
            line(&[(5.0, 10.5), (15.0, 10.5)]);
        }
        Icon::PopOut => {
            line(&[(9.0, 4.5), (4.5, 4.5), (4.5, 15.5), (15.5, 15.5), (15.5, 11.0)]);
            line(&[(9.5, 10.5), (15.5, 4.5)]);
            line(&[(11.5, 4.5), (15.5, 4.5), (15.5, 8.5)]);
        }
        Icon::Link => {
            arc(7.5, 10.0, 3.4, 45.0, 315.0);
            arc(12.5, 10.0, 3.4, -135.0, 135.0);
        }
        Icon::ListBullet => {
            for y in [5.0, 10.0, 15.0] {
                painter.circle_filled(at(4.5, y), 1.2 * k, color);
                line(&[(8.0, y), (17.0, y)]);
            }
        }
        Icon::ListNumbered => {
            let labels = ["1", "2", "3"];
            for (i, y) in [5.0, 10.0, 15.0].iter().enumerate() {
                painter.text(
                    at(4.8, *y),
                    Align2::CENTER_CENTER,
                    labels[i],
                    FontId::proportional(6.6 * k),
                    color,
                );
                line(&[(8.0, *y), (17.0, *y)]);
            }
        }
        Icon::Quote => {
            for x in [4.5_f32, 11.0] {
                painter.rect_filled(
                    Rect::from_min_size(at(x, 7.5), Vec2::new(4.2 * k, 4.0 * k)),
                    1.2 * k,
                    color,
                );
                painter.add(Shape::convex_polygon(
                    pts(&[(x, 11.5), (x + 2.0, 11.5), (x + 0.4, 14.5)]),
                    color,
                    Stroke::NONE,
                ));
            }
        }
        Icon::Indent => {
            line(&[(3.0, 5.0), (17.0, 5.0)]);
            line(&[(10.0, 10.0), (17.0, 10.0)]);
            line(&[(3.0, 15.0), (17.0, 15.0)]);
            line(&[(3.0, 7.8), (6.4, 10.0), (3.0, 12.2)]);
        }
        Icon::Outdent => {
            line(&[(3.0, 5.0), (17.0, 5.0)]);
            line(&[(10.0, 10.0), (17.0, 10.0)]);
            line(&[(3.0, 15.0), (17.0, 15.0)]);
            line(&[(6.4, 7.8), (3.0, 10.0), (6.4, 12.2)]);
        }
        Icon::Clock => {
            painter.circle_stroke(at(10.0, 10.0), 7.0 * k, stroke);
            line(&[(10.0, 6.0), (10.0, 10.0), (13.0, 11.5)]);
        }
        Icon::Save => {
            closed(&[(4.0, 3.5), (14.0, 3.5), (16.5, 6.0), (16.5, 16.5), (4.0, 16.5)]);
            line(&[(7.0, 3.5), (7.0, 8.0), (13.0, 8.0), (13.0, 3.5)]);
            line(&[(7.0, 16.5), (7.0, 11.5), (13.5, 11.5), (13.5, 16.5)]);
        }
        Icon::Check => {
            line(&[(4.0, 10.5), (8.5, 15.0), (16.0, 5.5)]);
        }
        Icon::ChevronDown => {
            line(&[(5.5, 8.0), (10.0, 12.5), (14.5, 8.0)]);
        }
        Icon::People => {
            painter.circle_stroke(at(7.5, 7.0), 3.0 * k, stroke);
            arc(7.5, 16.5, 5.0, 180.0, 360.0);
            arc(13.5, 7.0, 2.6, -90.0, 90.0);
            arc(13.5, 16.5, 4.5, 280.0, 360.0);
        }
    }
}
