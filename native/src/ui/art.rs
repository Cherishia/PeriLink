use super::*;

type Shape = Vec<Vec<(f32, f32)>>;
fn shape(name: &str) -> Option<&'static Shape> {
    static ART: std::sync::OnceLock<HashMap<&'static str, Shape>> = std::sync::OnceLock::new();
    ART.get_or_init(|| {
        include_str!("original-art.tsv")
            .lines()
            .filter_map(|line| {
                let (key, points) = line.split_once('\t')?;
                let paths = points
                    .split(';')
                    .filter_map(|path| {
                        let points = path
                            .split_whitespace()
                            .filter_map(|point| {
                                let (x, y) = point.split_once(',')?;
                                Some((x.parse().ok()?, y.parse().ok()?))
                            })
                            .collect::<Vec<_>>();
                        (points.len() > 1).then_some(points)
                    })
                    .collect();
                Some((key, paths))
            })
            .collect()
    })
    .get(name)
}
fn transformed(path: &[(f32, f32)], r: BoxRect, extent: f32) -> Vec<(f32, f32)> {
    let scale = (r.w.min(r.h) as f32) / extent;
    let x = r.x as f32 + (r.w as f32 - extent * scale) * 0.5;
    let y = r.y as f32 + (r.h as f32 - extent * scale) * 0.5;
    path.iter()
        .map(|(px, py)| (x + px * scale, y + py * scale))
        .collect()
}
fn color_shape(c: &Canvas, key: &str, r: BoxRect, extent: f32, color: Color, stroke: Option<f32>) {
    if let Some(paths) = shape(key) {
        for path in paths {
            let positions = transformed(path, r, extent);
            if let Some(stroke) = stroke {
                c.line_f(&positions, color, stroke);
            } else {
                c.polygon_f(&positions, color);
            }
        }
    }
}
pub(super) fn category(d: &Device) -> &'static str {
    if d.kind != "音频" {
        return d.kind;
    }
    let name = d.name.to_ascii_lowercase();
    if [
        "xb13",
        "srs-",
        "speaker",
        "音响",
        "音箱",
        "jbl",
        "soundlink",
        "homepod",
    ]
    .iter()
    .any(|tag| name.contains(tag))
    {
        return "音箱";
    }
    if ["airpods", "buds", "redmibuds", "耳塞"]
        .iter()
        .any(|tag| name.contains(tag))
    {
        return "耳塞";
    }
    if [
        "headset",
        "headphone",
        "cloud",
        "arctis",
        "耳机",
        "wh-",
        "blackshark",
    ]
    .iter()
    .any(|tag| name.contains(tag))
    {
        return "耳机";
    }
    "音箱"
}
pub(super) fn device(c: &Canvas, d: &Device, r: BoxRect, color: Color) {
    let category = category(d);
    let size = r.w.min(r.h);
    let key = format!("device/{category}");
    let key = if shape(&key).is_some() {
        key.as_str()
    } else {
        "device/其他"
    };
    color_shape(
        c,
        key,
        r,
        56.0,
        color,
        (size > 0).then_some((size as f32 * 3.5 / 56.0).max(1.2)),
    );
}
pub(super) fn connection(c: &Canvas, r: BoxRect, link: &str) {
    let key = match link {
        "2.4G" => "link/2.4G",
        "蓝牙" => "link/蓝牙",
        "USB" => "link/USB",
        _ => return,
    };
    color_shape(
        c,
        key,
        r,
        24.0,
        c.look.accent,
        Some((r.w as f32 * 2.0 / 24.0).max(1.4)),
    );
    if link == "2.4G" {
        c.rounded(
            rect(r.x + r.w / 2 - 1, r.y + 4 * r.h / 5 - 1, 3, 3),
            2,
            c.look.accent,
            None,
        );
    }
}
pub(super) fn brand(c: &Canvas, brand: &str, r: BoxRect) -> bool {
    if brand.eq_ignore_ascii_case("Everglide") {
        let side = r.h.min(r.w);
        let bounds = rect(r.x, r.y + (r.h - side) / 2, side, side);
        return everglide(c, bounds);
    }
    let key = format!("brand/{}", brand.to_ascii_uppercase());
    let Some(paths) = shape(&key) else {
        return false;
    };
    let (left, top, right, bottom) = paths.iter().flatten().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(l, t, r, b), &(x, y)| (l.min(x), t.min(y), r.max(x), b.max(y)),
    );
    let w = (right - left).max(1.0);
    let h = (bottom - top).max(1.0);
    let scale = (r.w as f32 / w).min(r.h as f32 / h);
    let y = r.y as f32 + (r.h as f32 - h * scale) * 0.5;
    let scaled = paths
        .iter()
        .map(|contour| {
            contour
                .iter()
                .map(|&(px, py)| (r.x as f32 + (px - left) * scale, y + (py - top) * scale))
                .collect()
        })
        .collect::<Vec<_>>();
    c.fill_paths(&scaled, c.look.ink);
    true
}

fn everglide(c: &Canvas, bounds: BoxRect) -> bool {
    static PIXELS: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    let pixels = PIXELS.get_or_init(|| {
        // The official favicon contains one 32-bit 32×32 ICO frame.
        let icon = include_bytes!("everglide.ico");
        let dib_offset = u32::from_le_bytes(icon[18..22].try_into().unwrap()) as usize;
        let header_size =
            u32::from_le_bytes(icon[dib_offset..dib_offset + 4].try_into().unwrap()) as usize;
        let start = dib_offset + header_size;
        icon[start..start + 32 * 32 * 4]
            .chunks_exact(32 * 4)
            .rev()
            .flat_map(|row| row.chunks_exact(4))
            .map(|bgra| {
                let alpha = u32::from(bgra[3]);
                let premultiply = |channel: u8| (u32::from(channel) * alpha + 127) / 255;
                alpha << 24
                    | premultiply(bgra[2]) << 16
                    | premultiply(bgra[1]) << 8
                    | premultiply(bgra[0])
            })
            .collect()
    });
    c.bitmap_blend(bounds, 32, 32, pixels, 1.0);
    true
}
pub(super) fn battery(c: &Canvas, r: BoxRect, seconds: f64) {
    let hue = c.look.hue;
    let paint = |key: &str, color| color_shape(c, key, r, 32.0, color, None);
    let tile = |x: f32, y: f32, w: f32, h: f32, fill| {
        let p = transformed(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], r, 32.0);
        c.polygon_f(&p, fill);
    };
    let outline = rgb(32, 42, 44);
    let plate = rgb(131, 144, 135);
    let light = rgb(222, 236, 216);
    let dark = rgb(24, 44, 46);
    paint("battery/Case", outline);
    paint("battery/Top", plate);
    paint("battery/Side", rgb(74, 87, 81));
    tile(11.0, 2.0, 12.0, 3.0, rgb(166, 174, 141));
    tile(12.0, 1.0, 8.0, 3.0, rgb(214, 223, 191));
    tile(12.0, 1.0, 6.0, 1.0, light);
    tile(3.0, 9.0, 19.0, 21.0, plate);
    tile(4.0, 10.0, 18.0, 19.0, outline);
    paint("battery/Interior", mix(hue, dark, 0.67));
    if let Some(tank) = shape("battery/Interior").and_then(|paths| paths.first()) {
        let tank = transformed(tank, r, 32.0);
        c.clip_shape(&tank, r, || {
            for (offset, level, color) in [
                (3.0 - 6.0 * seconds, 13.0, mix(hue, WHITE, 0.48)),
                (8.0 + 9.0 * seconds, 15.0, mix(hue, WHITE, 0.12)),
            ] {
                let mut wave = (0..32)
                    .map(|i| {
                        (
                            i as f32,
                            level
                                + ((f64::from(i) + offset).rem_euclid(16.0) / 4.0 - 2.0)
                                    .abs()
                                    .floor() as f32,
                        )
                    })
                    .collect::<Vec<_>>();
                wave.extend([(32.0, 32.0), (0.0, 32.0)]);
                c.polygon_f(&transformed(&wave, r, 32.0), color);
            }
        });
    }
    tile(24.0, 10.0, 2.0, 12.0, mix(hue, WHITE, 0.38));
    tile(27.0, 8.0, 2.0, 14.0, mix(hue, dark, 0.52));
    tile(4.0, 29.0, 17.0, 2.0, rgb(89, 102, 94));
    tile(6.0, 8.0, 13.0, 1.0, light);
    tile(3.0, 11.0, 1.0, 15.0, light);
    tile(5.0, 12.0, 2.0, 4.0, mix(hue, WHITE, 0.56));
    tile(7.0, 11.0, 4.0, 1.0, mix(hue, WHITE, 0.76));
    tile(13.0, 23.0, 2.0, 2.0, mix(hue, WHITE, 0.65));
    tile(17.0, 20.0, 2.0, 1.0, mix(hue, WHITE, 0.55));
    tile(7.0, 27.0, 12.0, 1.0, mix(hue, WHITE, 0.42));
}
pub(super) fn power_width(label: &str, scale: i32) -> i32 {
    (label.chars().count() as i32 * 6 - 1) * scale
}
pub(super) fn power(c: &Canvas, x: i32, y: i32, label: &str, color: Color, scale: i32) {
    const GLYPHS: [[u8; 7]; 12] = [
        [14, 27, 25, 25, 25, 27, 14],
        [6, 14, 6, 6, 6, 6, 15],
        [14, 27, 3, 6, 12, 24, 31],
        [30, 3, 3, 14, 3, 3, 30],
        [6, 14, 22, 22, 31, 6, 6],
        [31, 24, 24, 30, 3, 27, 14],
        [14, 24, 24, 30, 27, 27, 14],
        [31, 3, 6, 6, 12, 12, 12],
        [14, 27, 27, 14, 27, 27, 14],
        [14, 27, 27, 15, 3, 3, 14],
        [25, 26, 4, 4, 4, 11, 19],
        [0, 0, 0, 31, 31, 0, 0],
    ];
    for (i, glyph) in label.chars().enumerate() {
        let index = match glyph {
            '0'..='9' => glyph as usize - '0' as usize,
            '%' => 10,
            '—' => 11,
            _ => continue,
        };
        for (row, mask) in GLYPHS[index].iter().copied().enumerate() {
            for col in 0..5 {
                if mask & (16 >> col) != 0 {
                    c.rounded(
                        rect(
                            x + (i as i32 * 6 + col) * scale,
                            y + row as i32 * scale,
                            scale,
                            scale,
                        ),
                        0,
                        color,
                        None,
                    );
                }
            }
        }
    }
}
