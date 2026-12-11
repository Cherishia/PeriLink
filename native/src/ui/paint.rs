use std::{
    cell::RefCell,
    collections::HashMap,
    ptr::{null, null_mut},
    rc::Rc,
    time::Instant,
};
use windows::{
    core::w,
    Foundation::Numerics::Matrix3x2,
    Win32::{
        Foundation::RECT as WinRect,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::HDC as WinDc,
        },
    },
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            CreateIconIndirect, GetClientRect, IsIconic, UpdateLayeredWindowIndirect, HICON,
            ICONINFO, ULW_ALPHA, ULW_EX_NORESIZE, UPDATELAYEREDWINDOWINFO,
        },
    },
};

pub type Color = u32;
pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
pub const WHITE: Color = rgb(255, 255, 255);

pub fn mix(a: Color, b: Color, t: f64) -> Color {
    let channel = |shift| {
        let a = f64::from((a >> shift) & 255u32);
        let b = f64::from((b >> shift) & 255u32);
        (a + (b - a) * t.clamp(0.0, 1.0)).round() as u8
    };
    rgb(channel(0), channel(8), channel(16))
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub shell: Color,
    pub sheet: Color,
    pub card: Color,
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    pub accent: Color,
    pub tint: Color,
    pub hue: Color,
    pub dark: bool,
}

impl Palette {
    pub fn new(dark: bool, hue: Color) -> Self {
        let (paper, ink) = if dark {
            (rgb(28, 32, 44), rgb(238, 243, 253))
        } else {
            (rgb(244, 246, 252), rgb(29, 37, 53))
        };
        let shell = mix(paper, hue, if dark { 0.23 } else { 0.24 });
        let sheet = mix(paper, hue, if dark { 0.13 } else { 0.07 });
        let card = mix(
            paper,
            if dark { hue } else { WHITE },
            if dark { 0.17 } else { 0.34 },
        );
        Self {
            shell,
            sheet,
            card,
            ink,
            muted: mix(ink, paper, 0.37),
            line: mix(sheet, hue, if dark { 0.42 } else { 0.34 }),
            accent: mix(hue, ink, if dark { 0.50 } else { 0.63 }),
            tint: mix(sheet, hue, if dark { 0.33 } else { 0.24 }),
            hue,
            dark,
        }
    }
    pub fn energy(self, value: u8) -> (Color, Color) {
        if value <= 20 {
            (
                if self.dark {
                    rgb(255, 161, 172)
                } else {
                    rgb(166, 57, 73)
                },
                rgb(227, 116, 130),
            )
        } else if value < 50 {
            (
                if self.dark {
                    rgb(255, 212, 122)
                } else {
                    rgb(130, 89, 17)
                },
                rgb(225, 178, 71),
            )
        } else {
            (
                if self.dark {
                    rgb(145, 230, 180)
                } else {
                    rgb(21, 102, 66)
                },
                rgb(87, 193, 145),
            )
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BoxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl BoxRect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}
pub const fn rect(x: i32, y: i32, w: i32, h: i32) -> BoxRect {
    BoxRect { x, y, w, h }
}

struct Graphics {
    factory: ID2D1Factory,
    text: IDWriteFactory,
    formats: [IDWriteTextFormat; 6],
    target: ID2D1DCRenderTarget,
    stroke: ID2D1StrokeStyle,
    layouts: RefCell<HashMap<TextKey, IDWriteTextLayout>>,
    brushes: RefCell<HashMap<(Color, u8), ID2D1SolidColorBrush>>,
}

#[derive(Hash, PartialEq, Eq)]
struct TextKey {
    text: String,
    width: i32,
    height: i32,
    font: usize,
    align: i32,
}
impl Graphics {
    unsafe fn create() -> windows::core::Result<Self> {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let text: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let format = |size, weight| -> windows::core::Result<_> {
            let base = text.CreateTextFormat(
                w!("Microsoft YaHei"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            base.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            base.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let ellipsis = text.CreateEllipsisTrimmingSign(&base)?;
            base.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                },
                &ellipsis,
            )?;
            Ok(base)
        };
        let normal = DWRITE_FONT_WEIGHT_MEDIUM;
        let strong = DWRITE_FONT_WEIGHT_BOLD;
        let formats = [
            format(11.5, normal)?,
            format(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            format(15.0, strong)?,
            format(18.0, strong)?,
            format(27.0, DWRITE_FONT_WEIGHT_EXTRA_BOLD)?,
            format(32.0, strong)?,
        ];
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: pixel_format(),
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        })?;
        let stroke = factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            },
            None,
        )?;
        Ok(Self {
            factory,
            text,
            formats,
            target,
            stroke,
            layouts: RefCell::new(HashMap::new()),
            brushes: RefCell::new(HashMap::new()),
        })
    }
}
fn pixel_format() -> D2D1_PIXEL_FORMAT {
    D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    }
}
fn rgba(c: Color, opacity: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (c & 255) as f32 / 255.0,
        g: ((c >> 8) & 255) as f32 / 255.0,
        b: ((c >> 16) & 255) as f32 / 255.0,
        a: f32::from(opacity) / 255.0,
    }
}
fn point(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}
fn bounds(r: BoxRect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x as f32,
        top: r.y as f32,
        right: (r.x + r.w) as f32,
        bottom: (r.y + r.h) as f32,
    }
}
fn round(r: BoxRect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: bounds(r),
        radiusX: radius,
        radiusY: radius,
    }
}
const IDENTITY: Matrix3x2 = Matrix3x2 {
    M11: 1.0,
    M12: 0.0,
    M21: 0.0,
    M22: 1.0,
    M31: 0.0,
    M32: 0.0,
};
thread_local! {
    static GRAPHICS: RefCell<Option<Rc<Graphics>>> = const { RefCell::new(None) };
    static SURFACES: RefCell<HashMap<HWND, Surface>> = RefCell::new(HashMap::new());
    static FRAME_PROBE: RefCell<Option<FrameProbe>> = const { RefCell::new(None) };
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    size: SIZE,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            release_dib(self.dc, self.bitmap, self.old);
        }
    }
}

struct FrameProbe {
    hwnd: HWND,
    path: String,
    last: Option<Instant>,
    intervals: Vec<f64>,
    draws: Vec<f64>,
}

pub(super) fn probe_frames(hwnd: HWND, path: String) {
    FRAME_PROBE.with(|probe| {
        *probe.borrow_mut() = Some(FrameProbe {
            hwnd,
            path,
            last: None,
            intervals: Vec::new(),
            draws: Vec::new(),
        })
    });
}

fn record_frame(hwnd: HWND, start: Instant) {
    FRAME_PROBE.with(|cell| {
        let mut state = cell.borrow_mut();
        let Some(probe) = state.as_mut().filter(|probe| probe.hwnd == hwnd) else {
            return;
        };
        let now = Instant::now();
        if let Some(last) = probe.last.replace(now) {
            probe
                .intervals
                .push(now.duration_since(last).as_secs_f64() * 1000.0);
            probe
                .draws
                .push(now.duration_since(start).as_secs_f64() * 1000.0);
        }
        if probe.intervals.len() < 198 {
            return;
        }
        let intervals = &mut probe.intervals[18..];
        let fps = 1000.0 * intervals.len() as f64 / intervals.iter().sum::<f64>();
        intervals.sort_by(f64::total_cmp);
        let draws = &mut probe.draws[18..];
        draws.sort_by(f64::total_cmp);
        let report = format!(
            "{} frames · {:.1} FPS · frame p95 {:.2}ms · draw p95 {:.2}ms\n",
            intervals.len(),
            fps,
            intervals[intervals.len() * 95 / 100],
            draws[draws.len() * 95 / 100]
        );
        let _ = std::fs::write(&probe.path, report);
        *state = None;
    });
}

pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pub look: Palette,
    pub pointer: Option<(i32, i32)>,
    pub pressed: Option<(i32, i32)>,
    pub window_alpha: u8,
    hwnd: HWND,
    surface: Option<Surface>,
    paint: PAINTSTRUCT,
    graphics: Rc<Graphics>,
    start: Instant,
}

impl Canvas {
    pub(super) fn icon(look: Palette, paint_art: impl FnOnce(&Canvas)) -> Option<HICON> {
        unsafe {
            let graphics = GRAPHICS.with(|slot| {
                let mut slot = slot.borrow_mut();
                if slot.is_none() {
                    *slot = Graphics::create().ok().map(Rc::new);
                }
                slot.clone()
            })?;
            let (dc, bitmap, old, _) = dib(null_mut(), 32, 32)?;
            let surface = Surface {
                dc,
                bitmap,
                old,
                size: SIZE { cx: 32, cy: 32 },
            };
            graphics
                .target
                .BindDC(
                    WinDc(dc),
                    &WinRect {
                        left: 0,
                        top: 0,
                        right: 32,
                        bottom: 32,
                    },
                )
                .ok()?;
            graphics.target.SetDpi(96.0, 96.0);
            graphics.target.SetTransform(&IDENTITY);
            graphics.target.BeginDraw();
            graphics.target.Clear(Some(&rgba(0, 0)));
            let canvas = Canvas {
                width: 32,
                height: 32,
                look,
                pointer: None,
                pressed: None,
                window_alpha: 255,
                hwnd: null_mut(),
                surface: None,
                paint: std::mem::zeroed(),
                graphics,
                start: Instant::now(),
            };
            paint_art(&canvas);
            canvas.graphics.target.EndDraw(None, None).ok()?;
            let mask = CreateBitmap(32, 32, 1, 1, [0u8; 128].as_ptr().cast());
            if mask.is_null() {
                return None;
            }
            SelectObject(dc, old);
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: surface.bitmap,
            });
            DeleteObject(mask);
            (!icon.is_null()).then_some(icon)
        }
    }

    pub unsafe fn start(hwnd: HWND, look: Palette) -> Option<Self> {
        let start = Instant::now();
        let mut paint = std::mem::zeroed();
        let screen = BeginPaint(hwnd, &mut paint);
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        let size = SIZE {
            cx: (r.right - r.left).max(1),
            cy: (r.bottom - r.top).max(1),
        };
        let graphics = GRAPHICS.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_none() {
                *slot = Graphics::create().ok().map(Rc::new);
            }
            slot.clone()
        });
        let Some(graphics) = graphics else {
            EndPaint(hwnd, &paint);
            return None;
        };
        let cached = SURFACES.with(|surfaces| surfaces.borrow_mut().remove(&hwnd));
        let surface = cached
            .filter(|s| s.size.cx == size.cx && s.size.cy == size.cy)
            .or_else(|| {
                let (dc, bitmap, old, _) = dib(screen, size.cx, size.cy)?;
                Some(Surface {
                    dc,
                    bitmap,
                    old,
                    size,
                })
            });
        let Some(surface) = surface else {
            EndPaint(hwnd, &paint);
            return None;
        };
        if graphics
            .target
            .BindDC(
                WinDc(surface.dc),
                &WinRect {
                    left: 0,
                    top: 0,
                    right: size.cx,
                    bottom: size.cy,
                },
            )
            .is_err()
        {
            EndPaint(hwnd, &paint);
            return None;
        }
        let dpi = GetDpiForWindow(hwnd).max(96) as f32;
        graphics.target.SetDpi(dpi, dpi);
        graphics.target.SetTransform(&IDENTITY);
        graphics
            .target
            .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        graphics.target.BeginDraw();
        graphics.target.Clear(Some(&rgba(0, 0)));
        Some(Self {
            width: (size.cx as f32 * 96.0 / dpi).round() as i32,
            height: (size.cy as f32 * 96.0 / dpi).round() as i32,
            look,
            pointer: None,
            pressed: None,
            window_alpha: 255,
            hwnd,
            surface: Some(surface),
            paint,
            graphics,
            start,
        })
    }
    fn brush(&self, color: Color, opacity: u8) -> Option<ID2D1SolidColorBrush> {
        let mut brushes = self.graphics.brushes.borrow_mut();
        let key = (color, opacity);
        if let Some(brush) = brushes.get(&key) {
            return Some(brush.clone());
        }
        let brush = unsafe {
            self.graphics
                .target
                .CreateSolidColorBrush(&rgba(color, opacity), None)
                .ok()?
        };
        if brushes.len() >= 256 {
            brushes.clear();
        }
        brushes.insert(key, brush.clone());
        Some(brush)
    }
    pub fn offset(&self, x: i32, y: i32, draw: impl FnOnce()) {
        unsafe {
            let mut old = IDENTITY;
            self.graphics.target.GetTransform(&mut old);
            self.graphics.target.SetTransform(&Matrix3x2 {
                M31: old.M31 + x as f32,
                M32: old.M32 + y as f32,
                ..old
            });
            draw();
            self.graphics.target.SetTransform(&old);
        }
    }
    pub fn rounded(&self, r: BoxRect, radius: i32, fill: Color, border: Option<Color>) {
        self.translucent(r, radius, fill, 255, border);
    }
    pub fn translucent(
        &self,
        r: BoxRect,
        radius: i32,
        fill: Color,
        alpha: u8,
        border: Option<Color>,
    ) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        if let Some(brush) = self.brush(fill, alpha) {
            unsafe {
                if radius == 0 {
                    self.graphics.target.FillRectangle(&bounds(r), &brush);
                } else {
                    self.graphics
                        .target
                        .FillRoundedRectangle(&round(r, radius as f32), &brush);
                }
            }
        }
        if let Some(color) = border {
            self.outline(r, radius, color, 1);
        }
    }
    pub fn outline(&self, r: BoxRect, radius: i32, color: Color, width: i32) {
        if let Some(brush) = self.brush(color, 255) {
            unsafe {
                self.graphics.target.DrawRoundedRectangle(
                    &round(r, radius as f32),
                    &brush,
                    width as f32,
                    None,
                );
            }
        }
    }
    pub fn text(&self, r: BoxRect, text: &str, font: usize, color: Color, right: bool) {
        self.text_align(
            r,
            text,
            font,
            color,
            if right {
                DWRITE_TEXT_ALIGNMENT_TRAILING
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            },
        );
    }
    pub fn center(&self, r: BoxRect, text: &str, font: usize, color: Color) {
        self.text_align(r, text, font, color, DWRITE_TEXT_ALIGNMENT_CENTER);
    }
    fn text_align(
        &self,
        r: BoxRect,
        text: &str,
        font: usize,
        color: Color,
        align: DWRITE_TEXT_ALIGNMENT,
    ) {
        if r.w <= 0 || r.h <= 0 || text.is_empty() {
            return;
        }
        if let Some(brush) = self.brush(color, 255) {
            unsafe {
                let key = TextKey {
                    text: text.to_owned(),
                    width: r.w,
                    height: r.h,
                    font,
                    align: align.0,
                };
                let mut layouts = self.graphics.layouts.borrow_mut();
                if !layouts.contains_key(&key) && layouts.len() >= 512 {
                    layouts.clear();
                }
                let layout = match layouts.entry(key) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let utf = text.encode_utf16().collect::<Vec<_>>();
                        let Ok(layout) = self.graphics.text.CreateTextLayout(
                            &utf,
                            &self.graphics.formats[font],
                            r.w as f32,
                            r.h as f32,
                        ) else {
                            return;
                        };
                        let _ = layout.SetTextAlignment(align);
                        entry.insert(layout)
                    }
                };
                self.graphics.target.DrawTextLayout(
                    point(r.x as f32, r.y as f32),
                    &*layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }
    pub fn clip(&self, r: BoxRect, draw: impl FnOnce()) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        unsafe {
            self.graphics
                .target
                .PushAxisAlignedClip(&bounds(r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            draw();
            self.graphics.target.PopAxisAlignedClip();
        }
    }
    pub fn fade(&self, r: BoxRect, opacity: f32, draw: impl FnOnce()) {
        if opacity >= 0.999 {
            draw();
        } else if r.w > 0 && r.h > 0 {
            unsafe {
                let layer = D2D1_LAYER_PARAMETERS {
                    contentBounds: bounds(r),
                    geometricMask: std::mem::ManuallyDrop::new(None),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: IDENTITY,
                    opacity,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                };
                self.graphics.target.PushLayer(&layer, None);
                draw();
                self.graphics.target.PopLayer();
            }
        }
    }
    pub fn clip_round(&self, r: BoxRect, radius: i32, draw: impl FnOnce()) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        unsafe {
            let Ok(shape) = self
                .graphics
                .factory
                .CreateRoundedRectangleGeometry(&round(r, radius as f32))
            else {
                return;
            };
            let Ok(mask) = windows::core::Interface::cast(&shape) else {
                return;
            };
            self.with_mask(mask, r, draw);
        }
    }
    fn with_mask(&self, mask: ID2D1Geometry, r: BoxRect, draw: impl FnOnce()) {
        unsafe {
            let layer = D2D1_LAYER_PARAMETERS {
                contentBounds: bounds(r),
                geometricMask: std::mem::ManuallyDrop::new(Some(mask.clone())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: IDENTITY,
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.graphics.target.PushLayer(&layer, None);
            draw();
            self.graphics.target.PopLayer();
            drop(std::mem::ManuallyDrop::into_inner(layer.geometricMask));
        }
    }
    pub fn clip_shape(&self, path: &[(f32, f32)], r: BoxRect, draw: impl FnOnce()) {
        if let Some(mask) = self
            .path(path, true)
            .and_then(|path| windows::core::Interface::cast(&path).ok())
        {
            self.with_mask(mask, r, draw);
        }
    }
    fn path(&self, path: &[(f32, f32)], closed: bool) -> Option<ID2D1PathGeometry> {
        let (&(x, y), rest) = path.split_first()?;
        unsafe {
            let geometry = self.graphics.factory.CreatePathGeometry().ok()?;
            let sink = geometry.Open().ok()?;
            sink.BeginFigure(
                point(x, y),
                if closed {
                    D2D1_FIGURE_BEGIN_FILLED
                } else {
                    D2D1_FIGURE_BEGIN_HOLLOW
                },
            );
            for &(x, y) in rest {
                sink.AddLine(point(x, y));
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            sink.Close().ok()?;
            Some(geometry)
        }
    }
    pub fn polygon(&self, path: &[(i32, i32)], color: Color) {
        let xy = path
            .iter()
            .map(|&(x, y)| (x as f32, y as f32))
            .collect::<Vec<_>>();
        self.polygon_f(&xy, color);
    }
    pub fn polygon_f(&self, path: &[(f32, f32)], color: Color) {
        if let (Some(geometry), Some(brush)) = (self.path(path, true), self.brush(color, 255)) {
            unsafe {
                self.graphics.target.FillGeometry(&geometry, &brush, None);
            }
        }
    }
    pub fn fill_paths(&self, paths: &[Vec<(f32, f32)>], color: Color) {
        let Some(brush) = self.brush(color, 255) else {
            return;
        };
        unsafe {
            let Ok(geometry) = self.graphics.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geometry.Open() else {
                return;
            };
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            for path in paths {
                if let Some((&(x, y), rest)) = path.split_first() {
                    sink.BeginFigure(point(x, y), D2D1_FIGURE_BEGIN_FILLED);
                    for &(x, y) in rest {
                        sink.AddLine(point(x, y));
                    }
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                }
            }
            if sink.Close().is_ok() {
                self.graphics.target.FillGeometry(&geometry, &brush, None);
            }
        }
    }
    pub fn line(&self, path: &[(i32, i32)], color: Color, width: i32) {
        let xy = path
            .iter()
            .map(|&(x, y)| (x as f32, y as f32))
            .collect::<Vec<_>>();
        self.line_f(&xy, color, width as f32);
    }
    pub fn line_f(&self, path: &[(f32, f32)], color: Color, width: f32) {
        if let (Some(geometry), Some(brush)) = (self.path(path, false), self.brush(color, 255)) {
            unsafe {
                self.graphics
                    .target
                    .DrawGeometry(&geometry, &brush, width, &self.graphics.stroke);
            }
        }
    }
    pub fn bitmap(&self, r: BoxRect, width: i32, height: i32, pixels: &[u32]) {
        let opaque = pixels.iter().map(|p| p | 0xff000000).collect::<Vec<_>>();
        self.bitmap_blend(r, width, height, &opaque, 1.0);
    }
    pub fn bitmap_blend(&self, r: BoxRect, width: i32, height: i32, pixels: &[u32], opacity: f32) {
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: pixel_format(),
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            if let Ok(bitmap) = self.graphics.target.CreateBitmap(
                D2D_SIZE_U {
                    width: width as u32,
                    height: height as u32,
                },
                Some(pixels.as_ptr().cast()),
                width as u32 * 4,
                &props,
            ) {
                self.graphics.target.DrawBitmap(
                    &bitmap,
                    Some(&bounds(r)),
                    opacity,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
    }
}
unsafe fn dib(screen: HDC, w: i32, h: i32) -> Option<(HDC, HBITMAP, HGDIOBJ, *mut u32)> {
    let dc = CreateCompatibleDC(screen);
    if dc.is_null() {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        },
        ..std::mem::zeroed()
    };
    let mut pixels = null_mut();
    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
    if bitmap.is_null() {
        DeleteDC(dc);
        return None;
    }
    let old = SelectObject(dc, bitmap);
    Some((dc, bitmap, old, pixels.cast()))
}
unsafe fn release_dib(dc: HDC, bitmap: HBITMAP, old: HGDIOBJ) {
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}
impl Drop for Canvas {
    fn drop(&mut self) {
        let Some(surface) = self.surface.take() else {
            return;
        };
        unsafe {
            if self.graphics.target.EndDraw(None, None).is_ok() {
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: self.window_alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let info = UPDATELAYEREDWINDOWINFO {
                    cbSize: std::mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    hdcDst: null_mut(),
                    pptDst: null(),
                    psize: &surface.size,
                    hdcSrc: surface.dc,
                    pptSrc: &POINT { x: 0, y: 0 },
                    crKey: 0,
                    pblend: &blend,
                    dwFlags: ULW_ALPHA | ULW_EX_NORESIZE,
                    prcDirty: null(),
                };
                if IsIconic(self.hwnd) == 0 && UpdateLayeredWindowIndirect(self.hwnd, &info) != 0 {
                    record_frame(self.hwnd, self.start);
                }
            } else {
                GRAPHICS.with(|slot| *slot.borrow_mut() = None);
            }
            EndPaint(self.hwnd, &self.paint);
        }
        SURFACES.with(|items| {
            items.borrow_mut().insert(self.hwnd, surface);
        });
    }
}
