use super::*;

pub(super) const SWATCHES: [Color; 9] = [
    rgb(194, 194, 207),
    rgb(221, 82, 102),
    rgb(196, 119, 87),
    rgb(195, 157, 60),
    rgb(92, 157, 114),
    rgb(76, 153, 167),
    rgb(96, 140, 221),
    rgb(133, 104, 207),
    rgb(189, 104, 151),
];
const SCENES: [&str; 7] = ["微光", "柔光", "极光", "月夜", "深海", "星空", "烟雾"];
const STYLES: [&str; 4] = ["水波", "电量条", "圆环", "简约"];

pub(super) fn hex(color: Color) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        color & 255,
        (color >> 8) & 255,
        color >> 16
    )
}

pub(super) fn to_hsv(color: Color) -> [f64; 3] {
    let [r, g, b] = [color & 255, (color >> 8) & 255, color >> 16].map(|v| f64::from(v) / 255.0);
    let top = r.max(g).max(b);
    let delta = top - r.min(g).min(b);
    let h = if delta == 0.0 {
        0.0
    } else if top == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if top == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    [h / 6.0, if top == 0.0 { 0.0 } else { delta / top }, top]
}

pub(super) fn from_hsv([h, s, v]: [f64; 3]) -> Color {
    let channel = |phase: f64| {
        let k = (phase + h * 6.0).rem_euclid(6.0);
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    rgb(channel(5.0), channel(3.0), channel(1.0))
}

pub(super) fn parse_hex(hex: &str) -> Option<Color> {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb((value >> 16) as u8, (value >> 8) as u8, value as u8))
}

pub(super) fn color_picker(app: &App, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>) {
    let p = c.look;
    let width = (c.width - 60).clamp(270, 336);
    let h = 310;
    let box_r = rect((c.width - width) / 2, (c.height - h) / 2, width, h);
    c.rounded(box_r, 23, p.sheet, Some(p.line));
    let x = box_r.x + 19;
    let w = box_r.w - 38;
    let y = box_r.y;
    c.text(
        rect(x, y + 13, w, 31),
        if matches!(app.color_target, ColorTarget::Theme) {
            "自定义主题色"
        } else {
            "自定义灯光颜色"
        },
        3,
        p.ink,
        false,
    );
    let field = rect(x, y + 54, w, 142);
    let hue = rect(x, y + 212, w, 13);
    let to_pixel = |color: Color| (color & 255) << 16 | (color & 0x00ff00) | ((color >> 16) & 255);
    let [h, s, v] = app.custom_color;
    let sv = (0..96 * 52)
        .map(|i| {
            to_pixel(from_hsv([
                h,
                f64::from(i % 96) / 95.0,
                1.0 - f64::from(i / 96) / 51.0,
            ]))
        })
        .collect::<Vec<_>>();
    c.clip_round(field, 9, || c.bitmap(field, 96, 52, &sv));
    let colors = (0..96)
        .map(|n| to_pixel(from_hsv([f64::from(n) / 95.0, 0.90, 0.96])))
        .collect::<Vec<_>>();
    c.clip_round(hue, 7, || c.bitmap(hue, 96, 1, &colors));
    let at_x = field.x + (f64::from(w - 1) * s).round() as i32;
    let at_y = field.y + (f64::from(field.h - 1) * (1.0 - v)).round() as i32;
    let at_h = hue.x + (f64::from(w - 1) * h).round() as i32;
    c.outline(rect(at_x - 7, at_y - 7, 15, 15), 8, WHITE, 2);
    c.rounded(rect(at_h - 4, hue.y - 3, 9, 19), 5, WHITE, Some(p.line));
    hits.push((field, Action::ColorArea(field, false)));
    let hover = rect(hue.x, hue.y - 6, hue.w, hue.h + 12);
    hits.push((hover, Action::ColorArea(hue, true)));
    let color = from_hsv(app.custom_color);
    let preview = app
        .color_hex
        .as_deref()
        .and_then(parse_hex)
        .unwrap_or(color);
    c.rounded(rect(x, y + 248, 29, 29), 8, preview, None);
    let input = rect(x + 35, y + 248, 81, 29);
    c.rounded(
        input,
        8,
        p.card,
        Some(if app.color_hex.is_some() {
            p.accent
        } else {
            p.line
        }),
    );
    let current = app
        .color_hex
        .as_ref()
        .map_or_else(|| hex(color), |v| format!("#{v}"));
    c.center(input, &current, 1, p.ink);
    hits.push((input, Action::EditHex));
    c.text(rect(x, y + 280, w, 22), &app.notice, 0, p.muted, false);
    chip(
        c,
        hits,
        rect(x + w - 121, y + 248, 55, 31),
        "取消",
        2,
        Action::CancelColor,
    );
    chip(
        c,
        hits,
        rect(x + w - 60, y + 248, 60, 31),
        "完成",
        1,
        Action::SaveColor(color),
    );
}

pub(super) fn palette(settings: &Settings) -> Palette {
    let dark = match settings.option("theme-mode", 3, 0) {
        1 => false,
        2 => true,
        _ => system_dark(),
    };
    let tint = settings
        .value("color")
        .and_then(|hex| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok())
        .filter(|v| *v <= 0xffffff)
        .map_or(SWATCHES[6], |v| {
            rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
        });
    Palette::new(dark, tint)
}

fn system_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = devices::hid::wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = devices::hid::wide("AppsUseLightTheme");
    let mut value = 1u32;
    let mut len = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut len,
        ) == 0
            && value == 0
    }
}

pub(super) fn backdrop(
    c: &Canvas,
    r: BoxRect,
    material: usize,
    style: usize,
    time: f64,
    point: Option<(i32, i32)>,
) {
    let p = c.look;
    if material == 0 {
        c.rounded(r, 0, p.shell, None);
        return;
    }
    let (shade, gleam, veil) = match style {
        2 => (rgb(69, 167, 145), rgb(114, 120, 217), rgb(116, 190, 196)),
        3 => (rgb(85, 112, 178), rgb(127, 139, 213), rgb(223, 231, 255)),
        4 => (rgb(48, 112, 164), rgb(63, 177, 188), rgb(94, 134, 196)),
        5 => (rgb(95, 87, 168), rgb(110, 148, 203), rgb(176, 166, 224)),
        6 => (rgb(106, 94, 196), rgb(107, 155, 218), rgb(126, 195, 201)),
        _ => (
            p.hue,
            mix(p.hue, rgb(156, 125, 224), 0.38),
            mix(p.hue, rgb(137, 210, 205), 0.63),
        ),
    };
    const WIDTH: usize = 46;
    const HEIGHT: usize = 31;
    let mut pixels = [0u32; WIDTH * HEIGHT];
    let clock = time * 0.28;
    let near = 0.19 + clock.sin() * 0.08;
    let far = 0.72 + (clock * 0.8).cos() * 0.09;
    let focus = point.map(|(x, y)| {
        (
            f64::from(x - r.x) / f64::from(r.w.max(1)),
            f64::from(y - r.y) / f64::from(r.h.max(1)),
        )
    });
    for y in 0..HEIGHT {
        let v = y as f64 / (HEIGHT - 1) as f64;
        for x in 0..WIDTH {
            let u = x as f64 / (WIDTH - 1) as f64;
            let field = |cx: f64, cy: f64, sx: f64, sy: f64| {
                (1.0 - ((u - cx) / sx).powi(2) - ((v - cy) / sy).powi(2))
                    .max(0.0)
                    .powi(2)
            };
            let mist = (u * 6.9 + v * 5.1 + clock).sin() * 0.08
                + (u * 11.0 - v * 6.0 - clock).cos() * 0.045;
            let mut color = mix(p.sheet, shade, 0.13 + v * 0.19 + mist);
            color = mix(color, gleam, (0.54 + mist) * field(near, 0.75, 0.74, 0.58));
            color = mix(color, veil, 0.56 * field(far, 0.50, 0.56, 0.46));
            color = mix(color, p.card, 0.63 * field(0.18, 0.02, 0.68, 0.51));
            if style == 2 {
                color = mix(
                    color,
                    veil,
                    0.22 * field(0.55, 0.38 + 0.08 * (u * 7.5 + clock).sin(), 0.84, 0.16),
                );
            }
            if style == 3 {
                color = mix(color, veil, 0.34 * field(0.79, 0.22, 0.20, 0.22));
            }
            if style == 4 {
                let ray = ((u * 28.0 - v * 10.0 + clock).cos() - 0.64).max(0.0);
                color = mix(color, veil, ray * (1.0 - v) * 0.48);
            }
            if style == 6 {
                let stream = 0.43 + 0.1 * (u * 7.0 - clock).sin();
                color = mix(color, gleam, 0.27 * field(0.53, stream, 0.79, 0.24));
            }
            if matches!(style, 3 | 5) && ((x * 191 + y * 293 + x * y * 59) % 431) < 2 {
                color = mix(color, p.card, 0.66);
            }
            if material == 1 {
                color = mix(color, p.shell, 0.34);
            }
            if let Some((px, py)) = focus {
                color = mix(color, p.card, 0.34 * field(px, py, 0.29, 0.39));
            }
            pixels[y * WIDTH + x] =
                0xff000000 | ((color & 255) << 16) | (color & 0x00ff00) | ((color >> 16) & 255);
        }
    }
    c.bitmap_blend(
        r,
        WIDTH as i32,
        HEIGHT as i32,
        &pixels,
        if material == 2 { 0.79 } else { 1.0 },
    );
}

pub(super) fn chip(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    label: &str,
    mode: u8,
    action: Action,
) {
    let p = c.look;
    let down = c.pressed.is_some_and(|(x, y)| r.contains(x, y));
    let hot = c.pointer.is_some_and(|(x, y)| r.contains(x, y));
    if down {
        c.rounded(r, 12, mix(p.tint, p.accent, 0.32), Some(p.accent));
        c.center(r, label, 2, p.ink);
        hits.push((r, action));
        return;
    }
    if mode == 1 {
        c.rounded(
            r,
            12,
            if hot {
                mix(p.tint, p.accent, 0.13)
            } else {
                p.tint
            },
            None,
        );
    } else if mode == 2 {
        c.rounded(
            r,
            12,
            if hot {
                mix(p.sheet, p.tint, 0.62)
            } else {
                p.sheet
            },
            Some(p.line),
        );
    } else if hot {
        c.rounded(r, 12, mix(p.sheet, p.tint, 0.72), None);
    }
    c.center(r, label, 1, p.ink);
    hits.push((r, action));
}

pub(super) fn choice(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    label: &str,
    selected: bool,
    action: Action,
) {
    let p = c.look;
    let hot = c.pointer.is_some_and(|(x, y)| r.contains(x, y));
    let down = c.pressed.is_some_and(|(x, y)| r.contains(x, y));
    let fill = if selected {
        mix(
            p.accent,
            p.sheet,
            if down {
                0.16
            } else if hot {
                0.09
            } else {
                0.0
            },
        )
    } else if hot {
        mix(p.sheet, p.tint, 0.60)
    } else {
        p.sheet
    };
    c.rounded(
        r,
        9,
        fill,
        Some(if selected || hot { p.accent } else { p.line }),
    );
    c.center(
        rect(r.x, r.y, r.w, r.h - i32::from(selected) * 2),
        label,
        1,
        if selected { p.card } else { p.ink },
    );
    if selected {
        let width = (r.w / 3).clamp(8, 28);
        c.rounded(
            rect(r.x + (r.w - width) / 2, r.y + r.h - 4, width, 2),
            1,
            p.card,
            None,
        );
    }
    hits.push((r, action));
}

pub(super) fn battery_summary(c: &Canvas, r: BoxRect, device: &Device) {
    let p = c.look;
    c.translucent(r, 17, p.card, 242, Some(p.line));
    let label = if device.charging {
        "充电中"
    } else if device.retained {
        "上次电量"
    } else {
        "当前电量"
    };
    let state = device.last_read.and_then(read_stamp).map_or_else(
        || {
            if device.battery.is_some() {
                "已读取".into()
            } else {
                "等待设备上报".into()
            }
        },
        |stamp| format!("上次读取 {stamp}"),
    );
    c.text(
        rect(r.x + 15, r.y + 9, r.w - 143, 28),
        label,
        3,
        p.ink,
        false,
    );
    c.text(
        rect(r.x + 15, r.y + 38, r.w - 143, 22),
        &state,
        1,
        p.muted,
        false,
    );
    let level = device
        .battery
        .map_or_else(|| "—".into(), |value| format!("{value}%"));
    let (ink, fill) = device
        .battery
        .filter(|_| !device.retained)
        .map_or((p.muted, mix(p.muted, p.tint, 0.39)), |level| {
            p.energy(level)
        });
    c.text(
        rect(r.x + r.w - 133, r.y + 12, 118, 43),
        &level,
        5,
        ink,
        true,
    );
    let meter = rect(r.x + 15, r.y + r.h - 23, r.w - 30, 9);
    c.rounded(meter, 5, p.line, None);
    if let Some(level) = device.battery.filter(|level| *level > 0) {
        c.rounded(
            rect(
                meter.x,
                meter.y,
                (meter.w * i32::from(level) / 100).max(2),
                meter.h,
            ),
            5,
            fill,
            None,
        );
    }
}

fn battery_axis(low: u8, high: u8) -> (i32, i32, i32) {
    let low = i32::from(low);
    let high = i32::from(high);
    if high - low > 35 {
        return (0, 100, 25);
    }
    let bottom = (low / 10 * 10 - 10).max(0);
    let top = high.div_euclid(10) * 10 + 10;
    (bottom.min(80), top.max(bottom + 20).min(100), 10)
}

const BATTERY_LINE_GAP: u64 = 30 * 60;

fn hovered_battery_sample(
    samples: &[(u64, u8)],
    (px, py): (i32, i32),
    position: impl Fn((u64, u8)) -> (i32, i32),
) -> Option<(u64, u8)> {
    let nearest = samples.iter().copied().min_by_key(|&sample| {
        let (x, y) = position(sample);
        ((x - px).abs(), (y - py).abs(), std::cmp::Reverse(sample.0))
    })?;
    let (x, y) = position(nearest);
    let dx = x - px;
    let dy = y - py;
    if dx * dx + dy * dy <= 25 {
        return Some(nearest);
    }
    let right = samples.partition_point(|&sample| position(sample).0 <= px);
    let left = samples.get(right.checked_sub(1)?)?;
    let right = samples.get(right)?;
    (right.0 - left.0 <= BATTERY_LINE_GAP).then_some(nearest)
}

pub(super) fn battery_history(
    c: &Canvas,
    r: BoxRect,
    viewport: BoxRect,
    shift: i32,
    points: &[(u64, u8)],
) {
    let p = c.look;
    c.translucent(r, 17, p.card, 242, Some(p.line));
    c.text(
        rect(r.x + 14, r.y + 8, 135, 29),
        "48 小时电量",
        3,
        p.ink,
        false,
    );
    let now = settings::unix_seconds();
    let oldest = now.saturating_sub(settings::SAMPLE_WINDOW);
    let samples: Vec<_> = points
        .iter()
        .copied()
        .filter(|(at, level)| (oldest..=now).contains(at) && *level <= 100)
        .collect();
    let Some(low) = samples.iter().map(|sample| sample.1).min() else {
        c.center(
            rect(r.x + 12, r.y + 46, r.w - 24, r.h - 60),
            "暂无最近 48 小时的电量记录",
            1,
            p.muted,
        );
        return;
    };
    let high = samples.iter().map(|sample| sample.1).max().unwrap_or(low);
    c.text(
        rect(r.x + 148, r.y + 10, r.w - 162, 25),
        &format!("最低 {low}% · 最高 {high}%"),
        1,
        p.muted,
        true,
    );
    let (bottom, top, step) = battery_axis(low, high);
    let chart = rect(r.x + 53, r.y + 51, r.w - 71, r.h - 87);
    let y_at = |level: i32| chart.y + (top - level) * chart.h / (top - bottom);
    let x_at =
        |at: u64| chart.x + ((at - oldest) * chart.w as u64 / settings::SAMPLE_WINDOW) as i32;
    let position = |(at, level): (u64, u8)| (x_at(at), y_at(i32::from(level)));
    for level in (bottom..=top).step_by(step as usize) {
        let y = y_at(level);
        c.text(
            rect(r.x + 5, y - 9, 39, 18),
            &format!("{level}%"),
            0,
            p.muted,
            true,
        );
        c.line(&[(chart.x, y), (chart.x + chart.w, y)], p.line, 1);
    }
    let mid = chart.x + chart.w / 2;
    c.line(&[(mid, chart.y), (mid, chart.y + chart.h)], p.line, 1);
    let labels_y = chart.y + chart.h + 9;
    c.text(
        rect(chart.x, labels_y, 77, 20),
        "48 小时前",
        0,
        p.muted,
        false,
    );
    c.center(rect(mid - 40, labels_y, 80, 20), "24 小时前", 0, p.muted);
    c.text(
        rect(chart.x + chart.w - 55, labels_y, 55, 20),
        "现在",
        0,
        p.muted,
        true,
    );
    let (ink, line) = p.energy(samples.last().unwrap().1);
    for group in samples.chunk_by(|a, b| b.0 - a.0 <= BATTERY_LINE_GAP) {
        let coords: Vec<_> = group.iter().copied().map(position).collect();
        if coords.len() > 1 {
            let mut area = coords.clone();
            let base = chart.y + chart.h;
            area.push((coords.last().unwrap().0, base));
            area.push((coords[0].0, base));
            c.clip(chart, || {
                c.polygon(&area, mix(p.card, line, if p.dark { 0.18 } else { 0.13 }))
            });
            c.line(&coords, ink, 2);
        } else {
            let (x, y) = coords[0];
            c.rounded(rect(x - 2, y - 2, 5, 5), 3, ink, None);
        }
    }
    let (x, y) = position(*samples.last().unwrap());
    c.rounded(rect(x - 5, y - 5, 11, 11), 6, ink, Some(p.card));

    let Some((px, py)) = c.pointer.filter(|&(x, y)| viewport.contains(x, y)) else {
        return;
    };
    let py = py - shift;
    if !rect(chart.x - 5, chart.y - 5, chart.w + 11, chart.h + 11).contains(px, py) {
        return;
    }
    let Some(sample) = hovered_battery_sample(&samples, (px, py), position) else {
        return;
    };
    let Some(time) = local_unix_clock(sample.0) else {
        return;
    };
    let (x, y) = position(sample);
    let top = (viewport.y - shift).max(chart.y);
    let bottom = (viewport.y + viewport.h - shift).min(chart.y + chart.h);
    let left = viewport.x.max(r.x) + 6;
    let right = (viewport.x + viewport.w).min(r.x + r.w) - 6;
    let (width, height) = (154, 54);
    if bottom - top < height || right - left < width || !(top..=bottom).contains(&y) {
        return;
    }
    let tooltip_x = if x + 12 + width <= right {
        x + 12
    } else {
        x - 12 - width
    };
    let tooltip_y = if y - height - 8 >= top {
        y - height - 8
    } else {
        y + 8
    };
    let tooltip = rect(
        tooltip_x.clamp(left, right - width),
        tooltip_y.clamp(top, bottom - height),
        width,
        height,
    );
    let energy = p.energy(sample.1).0;
    c.line(&[(x, chart.y), (x, chart.y + chart.h)], p.accent, 1);
    c.rounded(rect(x - 5, y - 5, 11, 11), 6, energy, Some(p.card));
    c.rounded(tooltip, 11, p.card, Some(p.line));
    c.text(
        rect(tooltip.x + 10, tooltip.y + 4, width - 20, 21),
        &format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
        ),
        0,
        p.muted,
        false,
    );
    c.text(
        rect(tooltip.x + 10, tooltip.y + 24, width - 20, 25),
        &format!("剩余电量 {}%", sample.1),
        2,
        energy,
        false,
    );
}

#[cfg(test)]
mod battery_tests {
    use super::{battery_axis, hovered_battery_sample};

    #[test]
    fn hover_selects_stored_samples_and_respects_gaps() {
        let samples = [(600, 87), (1200, 86), (7200, 61), (14400, 0)];
        let position = |(time, level): (u64, u8)| (time as i32 / 60, 100 - i32::from(level));
        assert_eq!(
            hovered_battery_sample(&samples, (17, 40), position),
            Some(samples[1])
        );
        assert_eq!(hovered_battery_sample(&samples, (70, 20), position), None);
        assert_eq!(
            hovered_battery_sample(&samples, (120, 39), position),
            Some(samples[2])
        );
        assert_eq!(
            hovered_battery_sample(&samples, (240, 100), position),
            Some(samples[3])
        );
        assert_eq!(hovered_battery_sample(&[], (17, 40), position), None);
    }

    #[test]
    fn hover_uses_vertical_distance_when_samples_share_a_pixel() {
        let samples = [(610, 87), (620, 85), (630, 85)];
        let position = |(time, level): (u64, u8)| (time as i32 / 60, 100 - i32::from(level));
        assert_eq!(
            hovered_battery_sample(&samples, (10, 13), position),
            Some(samples[0])
        );
        assert_eq!(
            hovered_battery_sample(&samples, (10, 15), position),
            Some(samples[2])
        );
    }

    #[test]
    fn readable_battery_axis_contains_the_real_range() {
        for (low, high) in [(91, 100), (100, 100), (0, 0), (55, 66), (42, 78)] {
            let (bottom, top, tick) = battery_axis(low, high);
            assert!(bottom <= i32::from(low) && top >= i32::from(high));
            assert!(0 <= bottom && top <= 100 && top - bottom >= 20);
            assert_eq!((top - bottom) % tick, 0);
        }
        assert_eq!(battery_axis(90, 100), (80, 100, 10));
    }
}

pub(super) fn battery_card(d: &Device) -> bool {
    d.link != "显示器音频"
        && (d.battery.is_some() || d.charging || d.connected || matches!(d.link, "2.4G" | "蓝牙"))
}

pub(super) fn draw(app: &mut App, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>) {
    let p = c.look;
    let all = app
        .settings
        .card_order(app.devices.iter().filter(|d| battery_card(d)));
    let shown: Vec<_> = all
        .iter()
        .copied()
        .filter(|d| app.settings.shows_card(d))
        .collect();
    let margin = if c.width < 470 { 12 } else { 22 };
    let wide = c.width >= 540;
    let all_h = 77;
    let header = rect(margin, 38, c.width - 2 * margin, all_h);
    let gap = 9;
    let mut zone = rect(margin, 151, header.w - 8, (c.height - 242).max(1));
    let cols = ((zone.w + gap) / 195).clamp(1, 4) as usize;
    let fit_rows = ((zone.h + gap) / 116).max(1) as usize;
    let count = app.settings.option("home-count", 9, 0);
    let per_page = if count > 0 {
        count
    } else {
        (cols * fit_rows).min(8)
    };
    let cols = cols.min(per_page).min(shown.len().max(1));
    let page_rows = per_page.div_ceil(cols);
    let pages = shown.len().max(1).div_ceil(per_page);
    let rows = if pages > 1 {
        pages * page_rows
    } else {
        shown.len().div_ceil(cols)
    };
    let card_h = ((zone.h - (page_rows as i32 - 1) * gap) / page_rows as i32).clamp(107, 126);
    let card_w = (zone.w - (cols - 1) as i32 * gap) / cols as i32;
    let page_span = page_rows as i32 * (card_h + gap);
    zone.h = zone.h.min(page_span - gap);
    let content = rows as i32 * (card_h + gap) - gap;
    let max = (content - zone.h)
        .max(0)
        .max((pages - 1) as i32 * page_span);
    c.translucent(
        header,
        22,
        p.sheet,
        if app.settings.option("material", 3, 2) == 2 {
            230
        } else {
            255
        },
        Some(p.line),
    );
    let mark = if wide { 49 } else { 39 };
    art::battery(
        c,
        rect(margin + 15, header.y + (all_h - mark) / 2, mark, mark),
        app.elapsed(),
    );
    let action_w = if wide { 63 } else { 47 };
    let manage_w = if wide { 82 } else { 47 };
    let title_x = margin + 18 + mark + 8;
    let action_x = c.width - margin - 10 - 2 * action_w - manage_w;
    c.text(
        rect(title_x, header.y + 12, (action_x - title_x).max(80), 37),
        "设备电量",
        if wide { 4 } else { 3 },
        p.ink,
        false,
    );
    let count = if app.scanning && all.is_empty() {
        "正在扫描…".to_string()
    } else if all.len() == shown.len() {
        format!("{} 台设备", shown.len())
    } else {
        format!("显示 {} / {} 台设备", shown.len(), all.len())
    };
    c.text(
        rect(title_x, header.y + 50, (action_x - title_x).max(80), 22),
        &count,
        0,
        p.muted,
        false,
    );
    let y = header.y + (all_h - 34) / 2;
    chip(
        c,
        hits,
        rect(action_x + 4, y, action_w - 5, 34),
        if app.scanning { "读取中" } else { "刷新" },
        1,
        Action::Refresh,
    );
    chip(
        c,
        hits,
        rect(action_x + action_w + 4, y, manage_w - 5, 34),
        if wide { "管理设备" } else { "管理" },
        0,
        Action::Page(MainPage::Manage),
    );
    chip(
        c,
        hits,
        rect(action_x + action_w + manage_w + 4, y, action_w - 5, 34),
        "设置",
        2,
        Action::Page(MainPage::Settings),
    );

    let scroll = app.home_offset.clamp(0, max);
    if pages > 1 {
        let page = (scroll / page_span) as usize + 1;
        for (dx, label, target) in [
            (0, "‹", page.saturating_sub(2) as i32 * page_span),
            (99, "›", page.min(pages - 1) as i32 * page_span),
        ] {
            chip(
                c,
                hits,
                rect(zone.x + dx, 119, 28, 25),
                label,
                2,
                Action::HomeScrollTo(target),
            );
        }
        c.center(
            rect(zone.x + 29, 119, 69, 25),
            &format!("{page} / {pages} 页"),
            1,
            p.muted,
        );
    }

    let time = app.elapsed();
    let mut cards = Vec::new();
    c.clip(zone, || {
        for (i, device) in shown.iter().enumerate() {
            let pos = i % per_page;
            let (col, row) = (pos % cols, i / per_page * page_rows + pos / cols);
            let bounds = rect(
                zone.x + (card_w + gap) * col as i32,
                zone.y + (card_h + gap) * row as i32 - scroll,
                card_w,
                card_h,
            );
            let left = bounds.x.max(zone.x);
            let right = (bounds.x + bounds.w).min(zone.x + zone.w);
            let top = bounds.y.max(zone.y);
            let bottom = (bounds.y + bounds.h).min(zone.y + zone.h);
            if !(left < right && top < bottom) {
                continue;
            }
            let hit = rect(left, top, right - left, bottom - top);
            let hovered = app.pointer[0].is_some_and(|(x, y)| hit.contains(x, y));
            let previous = app
                .transitions
                .get(&device.id)
                .map(|(v, at)| (*v, at.elapsed().as_secs_f64()));
            card(
                c,
                bounds,
                device,
                app.settings.option("card-style", 4, 0),
                time,
                hovered,
                previous,
            );
            cards.push((hit, Action::OpenDevice(device.id.clone())));
        }
    });
    hits.extend(cards);
    if shown.is_empty() {
        c.center(
            rect(zone.x, zone.y + 16, zone.w, 54),
            "暂无显示的设备",
            2,
            p.muted,
        );
    }
    app.home_offset = scroll;
    app.home_max = max;
    app.carousel = None;
    if max > 0 {
        let track = rect(zone.x + zone.w + 2, zone.y, 10, zone.h);
        let thumb = (track.h * track.h / (track.h + max)).clamp(20.min(track.h), track.h);
        let start = (track.h - thumb) * scroll / max;
        let rail = rect(track.x + 3, track.y, 4, track.h);
        let grip = rect(track.x + 2, track.y + start, 6, thumb);
        c.rounded(rail, 2, mix(p.line, p.ink, 0.11), None);
        c.rounded(grip, 3, mix(p.accent, p.sheet, 0.27), None);
        app.carousel = Some((track, thumb, true));
    }
    let bar = rect(margin, c.height - 77, header.w, 44);
    c.rounded(bar, 15, p.sheet, Some(p.line));
    c.text(
        rect(bar.x + 13, bar.y, 100, 44),
        "自动刷新",
        2,
        p.ink,
        false,
    );
    let seg = rect(bar.x + bar.w - 199, bar.y + 4, 194, 36);
    c.rounded(seg, 12, p.tint, None);
    for (i, sec) in [15, 30, 60].into_iter().enumerate() {
        chip(
            c,
            hits,
            rect(seg.x + 3 + 63 * i as i32, seg.y + 4, 61, 28),
            &format!("{sec} 秒"),
            if sec == app.settings.seconds { 2 } else { 0 },
            Action::Interval(sec),
        );
    }
    let stamp = app.last_scan.as_deref().unwrap_or("等待扫描");
    c.text(
        rect(margin + 4, c.height - 33, 165, 25),
        stamp,
        0,
        p.muted,
        false,
    );
    chip(
        c,
        hits,
        rect(c.width - margin - 65, c.height - 32, 65, 25),
        "GitHub ↗",
        0,
        Action::GitHub,
    );
}

fn names(d: &Device) -> (&str, &str) {
    for (prefix, brand) in [
        ("ROG ", "ROG"),
        ("LunaFury ", "LunaFury"),
        ("GameSir ", "GameSir"),
        ("Xbox ", "XBOX"),
        ("HyperX ", "HyperX"),
        ("Everglide ", "Everglide"),
        ("Logitech ", "Logitech G"),
        ("Razer ", "RAZER"),
        ("ATK ", "ATK"),
        ("SRS-", "SONY"),
    ] {
        if let Some(name) = d.name.strip_prefix(prefix) {
            return (brand, if brand == "SONY" { &d.name } else { name });
        }
    }
    if d.name == "XB13" {
        return ("SONY", "SRS-XB13");
    }
    ("", &d.name)
}

fn card(
    c: &Canvas,
    r: BoxRect,
    d: &Device,
    style: usize,
    time: f64,
    hover: bool,
    previous: Option<(u8, f64)>,
) {
    let p = c.look;
    let source = d.battery.unwrap_or(0);
    let value = previous.map_or(source, |(origin, t)| {
        let f = (t / 0.48).clamp(0.0, 1.0);
        (f64::from(origin) + (f64::from(source) - f64::from(origin)) * (1.0 - (1.0 - f).powi(3)))
            .round() as u8
    });
    let (energy, liquid) = p.energy(source);
    let (brand, name) = names(d);
    let bg = if hover {
        mix(p.card, p.tint, 0.19)
    } else {
        p.card
    };
    c.translucent(
        r,
        23,
        bg,
        242,
        Some(if hover {
            mix(p.line, p.accent, 0.26)
        } else {
            p.line
        }),
    );
    let art_size = (r.h - 29).min(r.w * 32 / 100).clamp(53, 94);
    let art = rect(
        r.x + r.w - art_size - 12,
        r.y + (r.h - art_size) / 2 + 4,
        art_size,
        art_size,
    );
    let body = (art.x - r.x - 21).max(55);
    let x = r.x + 13;
    let compact = r.h < 132;
    let y = r.y + if compact { 4 } else { (r.h - 124) / 2 + 5 };
    if matches!(brand, "ROG" | "XBOX" | "PLAYSTATION")
        && art::brand(c, brand, rect(x, y + 3, 22, 17))
    {
        c.text(rect(x + 27, y, body - 26, 24), brand, 1, p.ink, false);
    } else if !brand.is_empty() && art::brand(c, brand, rect(x, y + 3, 61, 18)) {
    } else {
        c.text(
            rect(x, y, body, 24),
            if brand.is_empty() {
                art::category(d)
            } else {
                brand
            },
            2,
            p.ink,
            false,
        );
    }
    c.text(
        rect(x, y + 19, body, 24),
        name,
        if body < 108 {
            1
        } else if body < 133 {
            2
        } else {
            3
        },
        p.ink,
        false,
    );
    let link = if d.retained {
        "上次读数"
    } else if !d.connected {
        "离线"
    } else {
        d.link
    };
    c.text(
        rect(x, y + 40, body, 17),
        &format!("{} · {link}", art::category(d)),
        0,
        p.muted,
        false,
    );
    let label = d
        .battery
        .map(|_| format!("{value}%"))
        .unwrap_or_else(|| "—".into());
    let scale = if !compact && body >= 148 {
        5
    } else if !compact && body >= 92 {
        4
    } else {
        3
    };
    art::power(
        c,
        x,
        y + 59,
        &label,
        if d.retained || d.battery.is_none() {
            p.muted
        } else {
            energy
        },
        scale,
    );
    if d.charging {
        c.text(rect(x + 75, y + 56, 18, 28), "ϟ", 3, energy, false);
    }
    if let Some(stamp) = d.last_read.and_then(read_stamp).filter(|_| r.h >= 107) {
        c.text(
            rect(x, y + 59 + 7 * scale, body + 7, 18),
            &format!("上次读取 {stamp}"),
            0,
            p.muted,
            false,
        );
    }
    let base = mix(p.tint, p.sheet, 0.39);
    c.rounded(art, 19, base, None);
    let water = mix(base, liquid, if d.retained { 0.32 } else { 0.67 });
    c.clip_round(art, 19, || {
        if style == 0 && d.battery.is_some() {
            let phase = if hover || d.charging { time * 3.8 } else { 0.5 };
            let crest =
                art.y + art.h - (f64::from(art.h) * f64::from(value) / 100.0).round() as i32;
            for (n, color) in [(0, mix(base, water, 0.56)), (1, water)] {
                let wave = |i: i32| {
                    crest
                        + ((f64::from(i) / f64::from(art.w) * 6.5 + phase + f64::from(n) * 1.45)
                            .sin()
                            * 4.5)
                            .round() as i32
                        + n * 4
                };
                let mut path = (0..=art.w)
                    .step_by(3)
                    .map(|i| (art.x + i, wave(i)))
                    .collect::<Vec<_>>();
                path.extend([
                    (art.x + art.w, wave(art.w)),
                    (art.x + art.w, art.y + art.h),
                    (art.x, art.y + art.h),
                ]);
                if value > 0 {
                    c.polygon(&path, color);
                }
            }
        }
        if style == 1 && value > 0 {
            let meter = rect(art.x + art.w - 16, art.y + 16, 6, art.h - 32);
            let h = meter.h * i32::from(value) / 100;
            c.rounded(meter, 3, p.sheet, None);
            c.rounded(
                rect(meter.x, meter.y + meter.h - h, meter.w, h),
                3,
                liquid,
                None,
            );
        }
        if style == 2 && value > 0 {
            let center = (art.x + art.w / 2, art.y + art.h / 2);
            let radius = art.w * 38 / 100;
            let path = (0..=i32::from(value))
                .step_by(2)
                .map(|tick| {
                    let phase = f64::from(tick) * std::f64::consts::TAU / 100.0;
                    (
                        center.0 + (f64::from(radius) * phase.sin()) as i32,
                        center.1 - (f64::from(radius) * phase.cos()) as i32,
                    )
                })
                .collect::<Vec<_>>();
            c.line(&path, liquid, 4);
        }
        let size = (art.w * 68 / 100).max(24);
        art::device(
            c,
            d,
            rect(
                art.x + (art.w - size) / 2,
                art.y + (art.h - size) / 2,
                size,
                size,
            ),
            p.accent,
        );
    });
    let badge = rect(art.x + art.w - 23, art.y - 6, 28, 28);
    c.rounded(badge, 13, p.sheet, Some(p.line));
    art::connection(
        c,
        rect(badge.x + 5, badge.y + 5, badge.w - 10, badge.h - 10),
        d.link,
    );
}

fn local_clock(ticks: u64) -> Option<windows_sys::Win32::Foundation::SYSTEMTIME> {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    let ticks = ticks.checked_sub(504_911_232_000_000_000)?;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut utc: SYSTEMTIME = zeroed();
        let mut local: SYSTEMTIME = zeroed();
        if FileTimeToSystemTime(&file, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
        {
            return None;
        }
        Some(local)
    }
}
fn local_unix_clock(seconds: u64) -> Option<windows_sys::Win32::Foundation::SYSTEMTIME> {
    local_clock(621_355_968_000_000_000u64.checked_add(seconds.checked_mul(10_000_000)?)?)
}
pub(super) fn clock(ticks: u64) -> Option<String> {
    let t = local_clock(ticks)?;
    Some(format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond))
}
fn read_stamp(ticks: u64) -> Option<String> {
    let t = local_clock(ticks)?;
    let today = local_unix_clock(settings::unix_seconds())?;
    if (t.wYear, t.wMonth, t.wDay) == (today.wYear, today.wMonth, today.wDay) {
        clock(ticks)
    } else {
        Some(format!(
            "{:02}-{:02} {:02}:{:02}",
            t.wMonth, t.wDay, t.wHour, t.wMinute
        ))
    }
}

pub(super) fn settings(app: &App, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>) -> i32 {
    let p = c.look;
    let material = app.settings.option("material", 3, 2);
    let r = rect(1, 1, c.width - 2, c.height - 2);
    art::battery(c, rect(r.x + 20, r.y + 14, 25, 25), app.elapsed());
    c.text(rect(r.x + 52, r.y + 11, 104, 31), "设置", 2, p.ink, false);
    let close = rect(r.x + r.w - 55, r.y + 10, 36, 32);
    if c.pointer.is_some_and(|(x, y)| close.contains(x, y)) {
        c.rounded(close, 11, p.tint, None);
    }
    let cx = close.x + close.w / 2;
    let cy = close.y + close.h / 2;
    c.line(&[(cx - 4, cy - 4), (cx + 4, cy + 4)], p.accent, 2);
    c.line(&[(cx + 4, cy - 4), (cx - 4, cy + 4)], p.accent, 2);
    hits.push((close, Action::Collapse));

    let side = if c.width < 520 { 112 } else { 153 };
    let tabs = [("☼", "外观"), ("▣", "托盘卡片"), ("↓", "更新")];
    for (i, (icon, label)) in tabs.into_iter().enumerate() {
        let item = rect(r.x + 15, r.y + 54 + i as i32 * 46, side - 22, 40);
        if app.settings_tab == i || c.pointer.is_some_and(|(x, y)| item.contains(x, y)) {
            c.rounded(item, 12, p.tint, None);
        }
        c.center(rect(item.x + 7, item.y, 23, item.h), icon, 2, p.accent);
        c.text(
            rect(item.x + 32, item.y, item.w - 34, item.h),
            label,
            2,
            p.ink,
            false,
        );
        hits.push((item, Action::SettingsTab(i)));
    }
    let area = rect(r.x + side + 12, r.y + 52, r.w - side - 32, r.h - 69);
    let x = area.x;
    let w = area.w - 9;
    let mut y = area.y - app.views[2].scroll;
    let start = hits.len();
    let pane = |top, h| c.translucent(rect(x, top, w, h), 17, p.card, 231, Some(p.line));
    let title = |top, label| c.text(rect(x + 13, top + 7, w - 26, 26), label, 2, p.ink, false);
    c.clip(area, || {
        c.text(rect(x, y, w, 34), tabs[app.settings_tab].1, 4, p.ink, false);
        y += 43;
        match app.settings_tab {
            0 => {
                pane(y, 74);
                title(y, "主题");
                let slot = (w - 25) / 3;
                for (i, label) in ["跟随系统", "浅色", "深色"].into_iter().enumerate() {
                    chip(
                        c,
                        hits,
                        rect(x + 12 + i as i32 * slot, y + 34, slot - 4, 29),
                        label,
                        if app.settings.option("theme-mode", 3, 0) == i {
                            2
                        } else {
                            0
                        },
                        Action::Appearance("theme-mode", i),
                    );
                }
                y += 84;

                pane(y, 111);
                title(y, "背景色");
                let step = ((w - 23) / 10).clamp(14, 36);
                let dot = (step - 6).clamp(10, 24);
                let first = x + (w - 9 * step - dot) / 2;
                for (i, color) in SWATCHES.iter().copied().enumerate() {
                    let item = rect(first + i as i32 * step, y + 37, dot, dot);
                    c.rounded(item, dot / 2, color, None);
                    if p.hue == color {
                        c.outline(
                            rect(item.x - 3, item.y - 3, dot + 6, dot + 6),
                            (dot + 6) / 2,
                            p.accent,
                            2,
                        );
                    }
                    hits.push((
                        rect(item.x - 3, item.y - 3, step, dot + 6),
                        Action::ThemeColor(color),
                    ));
                }
                let rainbow = rect(first + 9 * step, y + 37, dot, dot);
                c.clip_round(rainbow, dot / 2, || {
                    let colors = [
                        rgb(243, 134, 143),
                        rgb(253, 211, 133),
                        rgb(138, 211, 161),
                        rgb(111, 174, 224),
                    ];
                    for (i, color) in colors.into_iter().enumerate() {
                        let a = dot * i as i32 / 4;
                        let b = dot * (i as i32 + 1) / 4;
                        c.rounded(rect(rainbow.x + a, rainbow.y, b - a, dot), 0, color, None);
                    }
                });
                hits.push((
                    rect(rainbow.x - 3, rainbow.y - 3, step, dot + 6),
                    Action::OpenColor,
                ));
                chip(
                    c,
                    hits,
                    rect(x + 13, y + 73, 137, 29),
                    &format!("{} · 自定义", hex(p.hue)),
                    2,
                    Action::OpenColor,
                );
                y += 121;

                pane(y, 126);
                title(y, "材质");
                let width = (w - 27) / 3;
                for (i, label) in ["纯色", "柔雾", "液态玻璃"].into_iter().enumerate() {
                    let item = rect(x + 12 + width * i as i32, y + 32, width - 4, 82);
                    let current = material == i;
                    if current {
                        c.rounded(item, 13, p.tint, Some(p.accent));
                    }
                    let sample = rect(item.x + 8, item.y + 9, item.w - 16, 42);
                    preview_backdrop(c, sample, i, 0);
                    c.outline(sample, 10, p.line, 1);
                    c.rounded(
                        rect(sample.x + 7, sample.y + 6, 9, 28),
                        4,
                        mix(p.tint, p.accent, 0.17),
                        None,
                    );
                    c.rounded(rect(sample.x + 23, sample.y + 15, 19, 3), 1, p.muted, None);
                    c.rounded(
                        rect(sample.x + 23, sample.y + 24, (sample.w - 31).max(1), 4),
                        2,
                        p.card,
                        None,
                    );
                    c.center(rect(item.x, item.y + 54, item.w, 24), label, 2, p.ink);
                    hits.push((item, Action::Appearance("material", i)));
                }
                y += 136;

                pane(y, 178);
                title(y, "背景样式");
                let slot = (w - 24) / 4;
                for (position, i) in [3, 4, 2, 5, 6, 0, 1].into_iter().enumerate() {
                    let item = rect(
                        x + 13 + (position % 4) as i32 * slot,
                        y + 35 + (position / 4) as i32 * 68,
                        slot - 7,
                        40,
                    );
                    preview_backdrop(c, item, 2, i);
                    if app.settings.option("backdrop", 7, 0) == i {
                        c.outline(
                            rect(item.x - 2, item.y - 2, item.w + 4, item.h + 4),
                            10,
                            p.accent,
                            2,
                        );
                    }
                    c.center(rect(item.x, item.y + 40, item.w, 23), SCENES[i], 2, p.ink);
                    hits.push((
                        rect(item.x, item.y, item.w, 64),
                        Action::Appearance("backdrop", i),
                    ));
                }
                y += 188;

                pane(y, 111);
                title(y, "电量卡片样式");
                let slot = (w - 23) / 4;
                for (i, label) in STYLES.into_iter().enumerate() {
                    let item = rect(x + 11 + i as i32 * slot, y + 33, slot - 4, 69);
                    if app.settings.option("card-style", 4, 0) == i {
                        c.rounded(item, 12, p.tint, Some(p.accent));
                    }
                    style_preview(c, rect(item.x + (item.w - 39) / 2, item.y + 5, 39, 39), i);
                    c.center(rect(item.x, item.y + 44, item.w, 23), label, 1, p.ink);
                    hits.push((item, Action::Appearance("card-style", i)));
                }
                y += 121;

                pane(y, 104);
                let startup = settings::startup_enabled();
                for (i, (label, active, action)) in [
                    (
                        "指针高光",
                        app.settings.option("glass", 2, 1) == 1,
                        Action::Appearance("glass", 1 - app.settings.option("glass", 2, 1)),
                    ),
                    (
                        "省电模式",
                        app.settings.option("eco", 2, 0) == 1,
                        Action::Appearance("eco", 1 - app.settings.option("eco", 2, 0)),
                    ),
                    ("开机自启", startup, Action::Startup(!startup)),
                ]
                .into_iter()
                .enumerate()
                {
                    let row = rect(x + 12, y + 4 + i as i32 * 32, w - 24, 31);
                    c.text(
                        rect(row.x, row.y, row.w - 58, row.h),
                        label,
                        2,
                        p.ink,
                        false,
                    );
                    toggle(
                        c,
                        rect(row.x + row.w - 40, row.y + 6, 40, 19),
                        active,
                        p.accent,
                    );
                    hits.push((row, action));
                }
                y += 112;
            }
            1 => {
                pane(y, 76);
                title(y, "显示数量");
                let slot = (w - 23) / 8;
                for i in 1..=8 {
                    chip(
                        c,
                        hits,
                        rect(x + 12 + (i as i32 - 1) * slot, y + 35, slot - 4, 29),
                        &i.to_string(),
                        if app.settings.limit == i { 1 } else { 2 },
                        Action::Appearance("tray-limit", i),
                    );
                }
                y += 86;
                let mut candidates = app
                    .settings
                    .tray_candidates(&app.devices)
                    .collect::<Vec<_>>();
                let count = app.settings.pins.as_ref().map_or(0, Vec::len);
                let visible = app.settings.tray(&app.devices);
                let showing = visible.len();
                let rank = |id: &str| visible.iter().position(|device| device.id == id);
                candidates.sort_by_key(|device| {
                    (
                        rank(&device.id).unwrap_or(usize::MAX),
                        !app.settings.is_pinned(device),
                    )
                });
                let rows = candidates.len() as i32;
                pane(y, 74 + rows * 36);
                title(y, "选择设备");
                let description = if app.settings.pins.is_some() {
                    format!("已选 {count} 台 · 当前显示 {showing} 台")
                } else {
                    format!("自动选择 · 托盘显示 {showing} 台")
                };
                let hint = if showing > 1 {
                    format!("{description} · 可拖动排序")
                } else {
                    description
                };
                c.text(rect(x + 13, y + 33, w - 23, 24), &hint, 1, p.muted, false);
                for (i, d) in candidates.into_iter().enumerate() {
                    let row = rect(x + 12, y + 62 + i as i32 * 36, w - 24, 34);
                    if showing > 1 && rank(&d.id).is_some() {
                        let grip = rect(row.x, row.y, 28, row.h);
                        super::tray_order::grip(c, grip, app.tray_dragging(2, &d.id));
                        hits.push((grip, Action::TrayReorder(d.id.clone(), row.w)));
                    }
                    let battery = d.battery.map_or_else(|| "—".into(), |v| format!("{v}%"));
                    c.text(
                        rect(row.x + 33, row.y, row.w - 88, row.h),
                        &format!("{} · {battery}", d.name),
                        1,
                        p.ink,
                        false,
                    );
                    toggle(
                        c,
                        rect(row.x + row.w - 42, row.y + 7, 40, 20),
                        app.settings.is_pinned(d),
                        p.ink,
                    );
                    hits.push((
                        rect(row.x + 32, row.y, row.w - 32, row.h),
                        Action::Pin(d.id.clone()),
                    ));
                }
                y += 87 + rows * 36;
                chip(
                    c,
                    hits,
                    rect(x, y, 105, 33),
                    "自动选择",
                    if app.settings.pins.is_none() { 1 } else { 2 },
                    Action::AutomaticTray,
                );
                chip(
                    c,
                    hits,
                    rect(x + 113, y, 123, 33),
                    "恢复默认位置",
                    2,
                    Action::ResetTrayPosition,
                );
                y += 43;
            }
            _ => {
                y += update_settings(app, c, hits, x, y, w);
            }
        }
    });
    let mut clipped = hits.split_off(start);
    clipped.retain(|(r, _)| r.y >= area.y && r.y + r.h <= area.y + area.h);
    hits.extend(clipped);
    let max = (y + app.views[2].scroll - area.y - area.h).max(0);
    if max > 0 {
        let height = ((area.h * area.h) / (area.h + max)).max(22);
        let offset = app.views[2].scroll.min(max) * (area.h - height) / max;
        c.rounded(
            rect(area.x + area.w - 4, area.y + offset, 4, height),
            2,
            mix(p.line, p.accent, 0.55),
            None,
        );
    }
    max
}

pub(super) fn toggle(c: &Canvas, r: BoxRect, active: bool, color: Color) {
    let p = c.look;
    c.rounded(
        r,
        r.h / 2,
        if active { color } else { p.tint },
        Some(if active { color } else { p.line }),
    );
    let knob = r.h - 6;
    c.rounded(
        rect(
            r.x + if active { r.w - knob - 3 } else { 3 },
            r.y + 3,
            knob,
            knob,
        ),
        knob / 2,
        WHITE,
        None,
    );
}

fn preview_backdrop(c: &Canvas, r: BoxRect, material: usize, style: usize) {
    let p = c.look;
    let (base, highlight) = match style {
        2 => (rgb(21, 49, 68), rgb(64, 146, 146)),
        3 => (rgb(36, 51, 105), rgb(106, 135, 199)),
        4 => (rgb(22, 59, 92), rgb(76, 137, 170)),
        5 => (rgb(35, 30, 78), rgb(96, 91, 157)),
        6 => (rgb(36, 36, 68), rgb(135, 121, 183)),
        _ => (mix(p.tint, p.hue, 0.19), mix(p.card, p.hue, 0.21)),
    };
    c.rounded(r, 9, base, None);
    if material == 0 {
        return;
    }
    c.clip_round(r, 9, || match style {
        3 => {
            let moon = rect(r.x + r.w * 2 / 3, r.y + 8, 11, 11);
            c.rounded(moon, 6, rgb(217, 234, 255), None);
            c.rounded(rect(moon.x - 2, moon.y - 2, 9, 9), 5, base, None);
            for i in 0..4 {
                c.rounded(
                    rect(moon.x - 5 + i, r.y + r.h - 12 + i * 3, 22 - i * 3, 1),
                    0,
                    highlight,
                    None,
                );
            }
        }
        5 => {
            for (x, y) in [
                (7, 11),
                (21, 22),
                (33, 8),
                (38, 30),
                (47, 15),
                (56, 26),
                (69, 8),
            ] {
                c.rounded(
                    rect(r.x + x * r.w / 76, r.y + y * r.h / 40, 2, 2),
                    1,
                    mix(highlight, WHITE, 0.55),
                    None,
                );
            }
        }
        2 | 4 => {
            for i in 0..4 {
                let x = r.x + i * r.w / 4 - 5;
                if style == 4 {
                    c.polygon(
                        &[
                            (x, r.y),
                            (x + 9, r.y),
                            (x + 30, r.y + r.h),
                            (x + 17, r.y + r.h),
                        ],
                        mix(base, highlight, 0.62),
                    );
                } else {
                    c.rounded(
                        rect(x, r.y + 8 + i * 4, r.w / 2, 21),
                        12,
                        mix(base, highlight, 0.66),
                        None,
                    );
                }
            }
        }
        _ => {
            for i in (1..=7).rev() {
                let inset = (7 - i) * 3;
                c.rounded(
                    rect(
                        r.x - 8 + inset,
                        r.y + r.h / 3 + inset / 3,
                        r.w + 2 - inset,
                        r.h - inset / 2,
                    ),
                    19,
                    mix(base, highlight, (8 - i) as f64 * 0.09),
                    None,
                );
            }
        }
    });
}

fn style_preview(c: &Canvas, r: BoxRect, style: usize) {
    let p = c.look;
    let (_, liquid) = p.energy(66);
    if style != 3 {
        c.rounded(r, 10, p.tint, None);
    }
    if style == 0 {
        c.clip_round(r, 10, || {
            c.polygon(
                &[
                    (r.x, r.y + 15),
                    (r.x + 11, r.y + 12),
                    (r.x + 25, r.y + 16),
                    (r.x + r.w, r.y + 13),
                    (r.x + r.w, r.y + r.h),
                    (r.x, r.y + r.h),
                ],
                liquid,
            )
        });
    } else if style == 1 {
        c.rounded(rect(r.x + 6, r.y + 30, 27, 4), 2, p.line, None);
        c.rounded(rect(r.x + 6, r.y + 30, 18, 4), 2, liquid, None);
    } else if style == 2 {
        c.outline(rect(r.x + 3, r.y + 3, 33, 33), 16, liquid, 2);
    }
    let mouse = rect(r.x + 13, r.y + if style == 1 { 5 } else { 8 }, 13, 22);
    c.outline(mouse, 7, p.accent, 2);
    c.rounded(rect(mouse.x + 5, mouse.y + 4, 3, 6), 1, p.accent, None);
}

fn update_settings(
    app: &App,
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    x: i32,
    y: i32,
    w: i32,
) -> i32 {
    let p = c.look;
    c.rounded(rect(x, y, w, 124), 17, p.card, Some(p.line));
    c.text(
        rect(x + 13, y + 8, w - 24, 25),
        concat!("当前版本 ", env!("CARGO_PKG_VERSION")),
        2,
        p.ink,
        false,
    );
    let button = rect(x + 13, y + 43, 132, 31);
    if app.update_busy {
        c.rounded(button, 12, p.tint, None);
        c.center(button, "请稍候", 2, p.muted);
    } else {
        chip(
            c,
            hits,
            button,
            if app.available_update.is_some() {
                "下载并重启"
            } else {
                "检查更新"
            },
            1,
            Action::CheckUpdates,
        );
    }
    c.text(
        rect(x + 13, y + 84, w - 26, 26),
        &app.update_status,
        1,
        p.muted,
        false,
    );
    134
}

pub(super) fn manage(app: &App, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>) -> i32 {
    let p = c.look;
    let shell = rect(18, 37, c.width - 36, c.height - 51);
    c.rounded(shell, 23, p.sheet, Some(p.line));
    c.text(
        rect(shell.x + 17, shell.y + 10, shell.w - 120, 41),
        "显示设备",
        4,
        p.ink,
        false,
    );
    c.text(
        rect(shell.x + 18, shell.y + 52, shell.w - 30, 24),
        "上下拖动排序，拖到另一组切换显示",
        1,
        p.muted,
        false,
    );
    chip(
        c,
        hits,
        rect(shell.x + shell.w - 69, shell.y + 15, 53, 30),
        "完成",
        1,
        Action::Page(MainPage::Home),
    );
    let control = rect(shell.x + 13, shell.y + 81, shell.w - 26, 37);
    c.rounded(control, 13, mix(p.sheet, p.tint, 0.40), None);
    c.text(
        rect(control.x + 9, control.y, 86, control.h),
        "每页显示",
        2,
        p.ink,
        false,
    );
    let count = app.settings.option("home-count", 9, 0);
    let step = ((control.w - 136) / 8).min(42);
    chip(
        c,
        hits,
        rect(control.x + 86, control.y + 4, 43, 29),
        "自动",
        if count == 0 { 1 } else { 0 },
        Action::Appearance("home-count", 0),
    );
    for i in 1..=8 {
        chip(
            c,
            hits,
            rect(
                control.x + 132 + (i - 1) as i32 * step,
                control.y + 4,
                step - 2,
                29,
            ),
            &i.to_string(),
            if count == i { 1 } else { 0 },
            Action::Appearance("home-count", i),
        );
    }
    let width = (shell.w - 35) / 2;
    let order = app
        .settings
        .card_order(app.devices.iter().filter(|d| battery_card(d)));
    let biggest = [true, false]
        .into_iter()
        .map(|show| {
            order
                .iter()
                .filter(|d| app.settings.shows_card(d) == show)
                .count()
        })
        .max()
        .unwrap_or(0);
    let top = shell.y + 154;
    let bottom = shell.y + shell.h - 12;
    let max = (biggest as i32 * 54 - (bottom - top)).max(0);
    for (column, visible) in [true, false].into_iter().enumerate() {
        let lane = rect(
            shell.x + 13 + column as i32 * (width + 9),
            shell.y + 127,
            width,
            shell.h - 139,
        );
        c.rounded(lane, 14, mix(p.sheet, p.tint, 0.44), Some(p.line));
        c.text(
            rect(lane.x + 10, lane.y + 2, width - 20, 26),
            if visible {
                "主界面显示"
            } else {
                "已隐藏"
            },
            2,
            p.ink,
            false,
        );
        let start = hits.len();
        c.clip(rect(lane.x + 3, top, lane.w - 6, bottom - top), || {
            for (i, d) in order
                .iter()
                .filter(|d| app.settings.shows_card(d) == visible)
                .enumerate()
            {
                let y = top + i as i32 * 54 - app.views[0].scroll.min(max);
                if y + 49 <= top || y >= bottom {
                    continue;
                }
                let item = rect(lane.x + 6, y, lane.w - 12, 47);
                let hovering = app.pointer[0].is_some_and(|(x, y)| item.contains(x, y));
                c.rounded(
                    item,
                    11,
                    if hovering { p.tint } else { p.card },
                    Some(p.line),
                );
                let icon = rect(item.x + 7, item.y + 7, 33, 33);
                c.rounded(icon, 8, p.tint, None);
                art::device(c, d, icon, p.accent);
                c.text(
                    rect(item.x + 48, item.y + 5, item.w - 76, 20),
                    &d.name,
                    1,
                    p.ink,
                    false,
                );
                c.text(
                    rect(item.x + 48, item.y + 25, item.w - 76, 17),
                    d.kind,
                    0,
                    p.muted,
                    false,
                );
                c.center(
                    rect(item.x + item.w - 23, item.y + 2, 16, item.h - 4),
                    "⠿",
                    2,
                    p.muted,
                );
                hits.push((item, Action::ManageCard(d.id.clone())));
            }
        });
        let mut clipped = hits.split_off(start);
        clipped.retain(|(r, _)| r.y >= top && r.y + r.h <= bottom);
        hits.extend(clipped);
    }
    max
}
