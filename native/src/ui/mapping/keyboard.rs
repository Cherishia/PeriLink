use super::*;

const STANDARD_ROWS: [&[(u8, u8)]; 6] = [
    &[
        (41, 4),
        (0, 4),
        (58, 4),
        (59, 4),
        (60, 4),
        (61, 4),
        (0, 2),
        (62, 4),
        (63, 4),
        (64, 4),
        (65, 4),
        (0, 2),
        (66, 4),
        (67, 4),
        (68, 4),
        (69, 4),
    ],
    &[
        (53, 4),
        (30, 4),
        (31, 4),
        (32, 4),
        (33, 4),
        (34, 4),
        (35, 4),
        (36, 4),
        (37, 4),
        (38, 4),
        (39, 4),
        (45, 4),
        (46, 4),
        (42, 8),
    ],
    &[
        (43, 6),
        (20, 4),
        (26, 4),
        (8, 4),
        (21, 4),
        (23, 4),
        (28, 4),
        (24, 4),
        (12, 4),
        (18, 4),
        (19, 4),
        (47, 4),
        (48, 4),
        (49, 6),
    ],
    &[
        (57, 7),
        (4, 4),
        (22, 4),
        (7, 4),
        (9, 4),
        (10, 4),
        (11, 4),
        (13, 4),
        (14, 4),
        (15, 4),
        (51, 4),
        (52, 4),
        (40, 9),
    ],
    &[
        (225, 9),
        (29, 4),
        (27, 4),
        (6, 4),
        (25, 4),
        (5, 4),
        (17, 4),
        (16, 4),
        (54, 4),
        (55, 4),
        (56, 4),
        (229, 11),
    ],
    &[
        (224, 5),
        (227, 5),
        (226, 5),
        (44, 25),
        (230, 5),
        (231, 5),
        (101, 5),
        (228, 5),
    ],
];

const NAVIGATION: [[u8; 3]; 6] = [
    [70, 71, 72],
    [73, 74, 75],
    [76, 77, 78],
    [0, 0, 0],
    [0, 82, 0],
    [80, 81, 79],
];
const NUMBER_PAD: &[(u8, i32, i32, i32, i32)] = &[
    (83, 1, 0, 1, 1),
    (84, 1, 1, 1, 1),
    (85, 1, 2, 1, 1),
    (86, 1, 3, 1, 1),
    (95, 2, 0, 1, 1),
    (96, 2, 1, 1, 1),
    (97, 2, 2, 1, 1),
    (87, 2, 3, 1, 2),
    (92, 3, 0, 1, 1),
    (93, 3, 1, 1, 1),
    (94, 3, 2, 1, 1),
    (89, 4, 0, 1, 1),
    (90, 4, 1, 1, 1),
    (91, 4, 2, 1, 1),
    (88, 4, 3, 1, 2),
    (98, 5, 0, 2, 1),
    (99, 5, 2, 1, 1),
];

pub(super) const WIDE_BOARD: i32 = 886;

fn layout(area: BoxRect, section: KeySection) -> Vec<(u8, BoxRect)> {
    let key_h = (area.h / 6).clamp(1, 51);
    let gap = (key_h / 9).clamp(2, 5);
    let combined = section == KeySection::Main && area.w >= WIDE_BOARD;
    let mut caps = Vec::with_capacity(104);
    if section == KeySection::Extended {
        let step = area.w / 7;
        for (i, id) in (104..=115).chain([50, 100]).enumerate() {
            caps.push((
                id,
                rect(
                    area.x + (i % 7) as i32 * step,
                    area.y + (i / 7) as i32 * key_h,
                    step - gap,
                    key_h - gap,
                ),
            ));
        }
        return caps;
    }
    let take_main = section == KeySection::Main;
    let main_w = if combined {
        (area.w - 24) * 15 / 22
    } else {
        area.w
    };
    if take_main {
        for (row, keys) in STANDARD_ROWS.into_iter().enumerate() {
            let mut x = 0;
            for &(id, width) in keys {
                let start = main_w * x / 60;
                x += i32::from(width);
                if id != 0 {
                    caps.push((
                        id,
                        rect(
                            area.x + start,
                            area.y + row as i32 * key_h,
                            (main_w * x / 60 - start - gap).max(1),
                            (key_h - gap).max(1),
                        ),
                    ));
                }
            }
        }
    }
    if !take_main || combined {
        let unit = if combined {
            (area.w - main_w - 24) / 7
        } else {
            (area.w - 12) / 7
        }
        .min(66);
        let left = if combined {
            area.x + main_w + 12
        } else {
            area.x + (area.w - unit * 7 - 12) / 2
        };
        let cap = |x, row, col, w, h| {
            rect(
                x + col * unit,
                area.y + row * key_h,
                w * unit - gap,
                h * key_h - gap,
            )
        };
        for (row, keys) in NAVIGATION.into_iter().enumerate() {
            for (col, id) in keys.into_iter().enumerate().filter(|(_, id)| *id != 0) {
                caps.push((id, cap(left, row as i32, col as i32, 1, 1)));
            }
        }
        for &(id, row, col, w, h) in NUMBER_PAD {
            caps.push((id, cap(left + 3 * unit + 12, row, col, w, h)));
        }
    }
    caps
}

pub(super) fn draw(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    area: BoxRect,
    section: KeySection,
    rog: bool,
    target: Option<u16>,
    current: Option<u16>,
    pulse: f64,
) {
    let p = c.look;
    let board = rect(area.x + 9, area.y + 8, area.w - 18, area.h - 16);
    c.rounded(area, 17, mix(p.tint, p.shell, 0.35), Some(p.line));
    for (id, cap) in layout(board, section) {
        let Some(key) = keymap::keyboard(id) else {
            continue;
        };
        let code = u16::from(if rog { key.rog } else { key.hid });
        if code == 0 {
            continue;
        }
        let name = match id {
            42 => "⌫",
            70 => "Prt",
            71 => "Scr",
            72 => "Pause",
            83 => "Num",
            84 => "/",
            85 => "×",
            86 => "−",
            87 => "+",
            88 => "↵",
            89 => "1",
            90 => "2",
            91 => "3",
            92 => "4",
            93 => "5",
            94 => "6",
            95 => "7",
            96 => "8",
            97 => "9",
            98 => "0",
            99 => ".",
            224 | 228 => "Ctrl",
            225 | 229 => "Shift",
            226 | 230 => "Alt",
            227 | 231 => "Win",
            _ => key_label(id),
        };
        let active = target == Some(code);
        let stored = current == Some(code);
        let hot = c.pointer.is_some_and(|(x, y)| cap.contains(x, y));
        let down = c.pressed.is_some_and(|(x, y)| cap.contains(x, y));
        let inset = i32::from(down) + if active && pulse > 0.6 { 1 } else { 0 };
        let face = rect(
            cap.x + inset,
            cap.y + inset,
            cap.w - 2 * inset,
            cap.h - 2 * inset,
        );
        let fill = if active {
            mix(p.accent, p.hue, pulse * 0.42)
        } else if hot || stored {
            p.tint
        } else {
            p.sheet
        };
        let ink = if active {
            if p.dark {
                p.shell
            } else {
                WHITE
            }
        } else {
            p.ink
        };
        c.rounded(
            face,
            6,
            fill,
            (!active).then_some(if stored { p.accent } else { p.line }),
        );
        c.center(
            face,
            name,
            if cap.w < 31 || cap.h < 25 { 0 } else { 1 },
            ink,
        );
        hits.push((cap, Action::Mapping(Command::Choose(code))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_standard_key_is_reachable_without_clipping_at_small_and_large_sizes() {
        let small = rect(1, 1, 340, 118);
        let large = rect(4, 4, 1060, 278);
        let basic = layout(small, KeySection::Main);
        let extras = layout(small, KeySection::Extra);
        let all = layout(large, KeySection::Main);
        assert_eq!(basic.len() + extras.len(), 104);
        assert_eq!(all.len(), 104);
        for (area, keys) in [(small, basic), (small, extras), (large, all)] {
            assert!(keys.iter().all(|(_, k)| k.w > 0
                && k.h > 0
                && area.contains(k.x, k.y)
                && area.contains(k.x + k.w - 1, k.y + k.h - 1)));
        }
    }
}
