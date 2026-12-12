use super::*;
use keymap::AZOTH_ROWS;

pub(super) fn mouse_board(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    area: BoxRect,
    source: Option<Source>,
) {
    let p = c.look;
    let width = (area.w / 3).clamp(88, 126);
    let height = (area.h - 13).clamp(155, 196);
    let body = rect(
        area.x + (area.w - width) / 2,
        area.y + (area.h - height) / 2,
        width,
        height,
    );
    let at = |x: i32, y: i32| (body.x + x * body.w / 126, body.y + y * body.h / 186);
    let scaled = |x, y, w, h| {
        let (left, top) = at(x, y);
        let (right, bottom) = at(x + w, y + h);
        rect(left, top, right - left, bottom - top)
    };
    let shade = mix(p.accent, p.shell, if p.dark { 0.62 } else { 0.16 });
    let rim = mix(shade, p.hue, 0.40);
    let pearl = mix(shade, p.sheet, 0.14);
    let lit = |slot| {
        if source == Some(Source::Mouse(slot)) {
            p.hue
        } else {
            pearl
        }
    };
    let silhouette = |ox, oy| {
        let mut points = vec![(63.0, 0.0)];
        for (a, b, end) in [
            ((99., 0.), (122., 17.), (122., 53.)),
            ((122., 78.), (118., 96.), (123., 125.)),
            ((127., 156.), (112., 176.), (92., 181.)),
            ((75., 187.), (51., 187.), (34., 181.)),
            ((14., 176.), (-1., 156.), (3., 125.)),
            ((8., 96.), (4., 78.), (4., 53.)),
            ((4., 17.), (27., 0.), (63., 0.)),
        ] {
            let start = *points.last().unwrap();
            for i in 1..=8 {
                let t = f32::from(i as u8) / 8.;
                let u = 1. - t;
                let axis = |v, w, x, y| {
                    u * u * u * v + 3. * u * u * t * w + 3. * u * t * t * x + t * t * t * y
                };
                points.push((
                    axis(start.0, a.0, b.0, end.0),
                    axis(start.1, a.1, b.1, end.1),
                ));
            }
        }
        points
            .into_iter()
            .map(|(x, y)| {
                (
                    body.x as f32 + x * body.w as f32 / 126. + ox,
                    body.y as f32 + y * body.h as f32 / 186. + oy,
                )
            })
            .collect::<Vec<_>>()
    };
    c.rounded(
        rect(body.x - 17, body.y - 4, body.w + 34, body.h + 12),
        42,
        mix(p.tint, p.card, 0.48),
        None,
    );
    c.polygon_f(&silhouette(0., 4.), mix(p.accent, p.tint, 0.50));
    let shell = silhouette(0., 0.);
    c.polygon_f(&shell, shade);
    c.line_f(&shell, rim, 1.2);
    c.clip_shape(&shell, body, || {
        for (x, slot) in [(7, 0), (65, 1)] {
            c.rounded(scaled(x, 6, 54, 75), 19, lit(slot), None);
            c.line(&[at(x + 11, 80), at(x + 43, 80)], rim, 1);
        }
    });
    c.rounded(scaled(55, 23, 16, 38), 7, mix(shade, p.ink, 0.50), None);
    c.rounded(scaled(58, 28, 10, 27), 5, lit(2), None);
    for y in [33, 38, 43, 48] {
        c.line(&[at(60, y), at(66, y)], rim, 1);
    }
    for (slot, b) in [
        (1, scaled(73, 12, 41, 56)),
        (2, scaled(53, 23, 20, 38)),
        (4, scaled(-2, 73, 12, 16)),
        (3, scaled(-2, 93, 12, 16)),
        (5, scaled(56, 91, 14, 8)),
    ] {
        if matches!(slot, 3 | 4 | 5) {
            c.rounded(b, 5, lit(slot), Some(rim));
        }
        hits.push((b, Action::Mapping(Command::Source(Source::Mouse(slot)))));
    }
    c.rounded(scaled(58, 160, 10, 4), 2, p.hue, None);
    let column = ((area.w - body.w - 44) / 2).clamp(67, 147);
    let row_y = area.y + (area.h - 144) / 2;
    for (slot, row, left, anchor_x, anchor_y) in [
        (0, 0, true, 9, 31),
        (4, 1, true, 1, 81),
        (3, 2, true, 1, 102),
        (5, 3, true, 4, 95),
        (1, 0, false, 117, 28),
        (6, 1, false, 120, 51),
        (2, 2, false, 120, 62),
        (7, 3, false, 118, 74),
    ] {
        let item = rect(
            if left {
                area.x + 3
            } else {
                area.x + area.w - column - 3
            },
            row_y + row * 38,
            column,
            30,
        );
        let border = if left { item.x + item.w } else { item.x };
        let join = if left {
            body.x - 9 - row * 2
        } else {
            body.x + body.w + 9 + row * 2
        };
        let (ax, ay) = at(anchor_x, anchor_y);
        let line = if source == Some(Source::Mouse(slot)) {
            p.accent
        } else {
            p.line
        };
        c.line(
            &[
                (border, item.y + 15),
                (join, item.y + 15),
                (join, ay),
                (ax, ay),
            ],
            line,
            1,
        );
        if slot == 0 {
            c.rounded(item, 10, mix(p.tint, p.sheet, 0.5), Some(p.line));
            c.center(item, "左键 · 保留", 1, p.muted);
        } else {
            group_select(
                c,
                hits,
                item,
                MOUSE_BUTTONS[slot].1,
                source == Some(Source::Mouse(slot)),
                Action::Mapping(Command::Source(Source::Mouse(slot))),
            );
        }
    }
}

pub(super) fn azoth_board(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    area: BoxRect,
    selected: Option<Source>,
) {
    let p = c.look;
    c.rounded(area, 15, mix(p.tint, p.shell, 0.22), Some(p.line));
    let board = rect(area.x + 9, area.y + 8, area.w - 18, area.h - 16);
    let row_h = board.h / 6;
    for (row, cells) in AZOTH_ROWS.into_iter().enumerate() {
        let mut position = 0i32;
        for &(id, width) in cells {
            let start = board.w * position / 64;
            position += i32::from(width);
            let keycap = rect(
                board.x + start,
                board.y + row as i32 * row_h,
                (board.w * position / 64 - start - 3).max(1),
                row_h - 3,
            );
            let key = keymap::keyboard(id);
            let source = key.map(|k| Source::Rog(k.rog));
            let active = source.is_some() && selected == source;
            let hot = c.pointer.is_some_and(|(x, y)| keycap.contains(x, y));
            let fill = if active {
                p.accent
            } else if hot && source.is_some() {
                p.tint
            } else if source.is_some() {
                p.sheet
            } else {
                mix(p.tint, p.accent, 0.28)
            };
            c.rounded(
                keycap,
                6,
                fill,
                Some(if active { p.accent } else { p.line }),
            );
            let label = if id == 0 && row == 5 {
                "Fn"
            } else {
                key_label(id)
            };
            if keycap.w > 13 {
                let ink = if active {
                    if p.dark {
                        p.shell
                    } else {
                        WHITE
                    }
                } else {
                    p.ink
                };
                c.center(keycap, label, 0, ink);
            }
            if let Some(source) = source {
                hits.push((keycap, Action::Mapping(Command::Source(source))));
            }
        }
    }
}

pub(in crate::ui) fn ae_key_rects(
    board: BoxRect,
    layout: &AeLayout,
) -> impl Iterator<Item = (&devices::peripherals::AeKey, BoxRect)> {
    let max_x = layout
        .keys
        .iter()
        .map(|key| i32::from(key.x + key.width))
        .max()
        .unwrap_or(1);
    let top = i32::from(layout.keys.iter().map(|key| key.y).min().unwrap_or(0));
    let max_y = layout
        .keys
        .iter()
        .map(|key| i32::from(key.y) + 4 - top)
        .max()
        .unwrap_or(1);
    layout.keys.iter().map(move |key| {
        let x = i32::from(key.x);
        let y = i32::from(key.y) - top;
        let w = i32::from(key.width);
        (
            key,
            rect(
                board.x + board.w * x / max_x,
                board.y + board.h * y / max_y,
                (board.w * (x + w) / max_x - board.w * x / max_x - 3).max(2),
                (board.h * (y + 4) / max_y - board.h * y / max_y - 3).max(2),
            ),
        )
    })
}

pub(in crate::ui) fn ae_cap_label(key: &devices::peripherals::AeKey, physical: bool) -> String {
    let label = if physical || matches!(key.current, 0 | 1) {
        ae_name(key.base)
    } else {
        ae_name(key.current)
    };
    match label.as_str() {
        "空格" => "Space",
        "退格" => "⌫",
        "左 Ctrl" | "右 Ctrl" => "Ctrl",
        "左 Win" | "右 Win" => "Win",
        "左 Alt" | "右 Alt" => "Alt",
        "左 Shift" | "右 Shift" => "Shift",
        other if other.starts_with("0x") && key.base == 0x00b6 => "⏮",
        other if other.starts_with("0x") && key.base == 0x00b5 => "⏭",
        other if other.starts_with("0x") => "···",
        _ => return label,
    }
    .into()
}
pub(super) fn ae_board(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    area: BoxRect,
    layout: &AeLayout,
    selected: Option<Source>,
) {
    let p = c.look;
    c.rounded(area, 19, mix(p.tint, p.accent, 0.14), None);
    let board = rect(area.x + 9, area.y + 9, area.w - 18, area.h - 18);
    for (key, r) in ae_key_rects(board, layout) {
        let source = Source::Ae(key.row, key.col);
        let label = ae_cap_label(key, false);
        if key.base < 0xf100 && key.current < 0xf100 {
            group_select(
                c,
                hits,
                r,
                &label,
                selected == Some(source),
                Action::Mapping(Command::Source(source)),
            );
        } else {
            c.rounded(r, 8, p.tint, None);
            c.center(r, &label, 0, p.muted);
        }
    }
}
