use super::*;
use devices::keymap::{self, MOUSE_BUTTONS};

pub(super) mod boards;
use boards::{ae_board, azoth_board, mouse_board};

mod editor;
mod keyboard;
pub(super) use editor::{Command, Editor, KeySection, Method, Source};

pub(super) fn storage_key(device: &Device, profile: u8, source: u8) -> String {
    format!("rog-bind-{}-{profile}-{source}", device.pin())
}

fn source_name(source: Source) -> &'static str {
    match source {
        Source::Mouse(i) => MOUSE_BUTTONS[i].1,
        Source::Ae(..) => "键帽",
        Source::Rog(code) => keymap::binding_name(true, u16::from(code)).unwrap_or("键帽"),
    }
}

fn group_select(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    text: &str,
    active: bool,
    action: Action,
) {
    let p = c.look;
    let hot = c.pointer.is_some_and(|(x, y)| r.contains(x, y));
    let down = c.pressed.is_some_and(|(x, y)| r.contains(x, y));
    let fill = if down {
        mix(p.tint, p.accent, 0.38)
    } else if active {
        p.accent
    } else if hot {
        p.tint
    } else {
        p.sheet
    };
    c.rounded(r, 10, fill, (!active).then_some(p.line));
    let ink = if down {
        p.ink
    } else if active && !p.dark {
        WHITE
    } else if active {
        p.shell
    } else {
        p.ink
    };
    c.center(r, text, if r.h <= 25 { 1 } else { 2 }, ink);
    hits.push((r, action));
}

fn key_label(code: u8) -> &'static str {
    match code {
        42 => "⌫",
        44 => "Space",
        224 | 228 => "Ctrl",
        225 | 229 => "Shift",
        226 | 230 => "Alt",
        227 | 231 => "Win",
        _ => keymap::keyboard(code).map_or("", |key| key.name),
    }
}

pub(super) fn ae_name(code: u16) -> String {
    match code {
        0 | 1 => "未单独设置".into(),
        0xf100..=0xf103 => format!("Fn{}", code & 15),
        _ => u8::try_from(code)
            .ok()
            .and_then(keymap::keyboard)
            .map_or_else(|| format!("0x{code:04X}"), |k| k.name.into()),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Surface<'a> {
    Mouse(Option<&'a [u16; 8]>),
    Rog(Option<u8>),
    Ae(Option<&'a AeLayout>),
}

struct Selection {
    source: Source,
    name: String,
    current: Option<u16>,
    default: u16,
}

impl Surface<'_> {
    fn rog(self) -> bool {
        matches!(self, Self::Rog(_))
    }
    fn ae(self) -> bool {
        matches!(self, Self::Ae(_))
    }
    fn available(self) -> bool {
        !matches!(self, Self::Mouse(None) | Self::Rog(None) | Self::Ae(None))
    }

    fn selected(self, app: &App, device: &Device) -> Option<Selection> {
        let source = app.binding.source()?;
        let (name, current, default) = match (self, source) {
            (Self::Mouse(Some(values)), Source::Mouse(i)) => (
                source_name(source).into(),
                values.get(i).copied(),
                MOUSE_BUTTONS[i].0,
            ),
            (Self::Rog(Some(profile)), Source::Rog(code)) => {
                let stored = app
                    .settings
                    .value(&storage_key(device, profile, code))
                    .and_then(|text| text.parse().ok());
                (source_name(source).into(), stored, u16::from(code))
            }
            (Self::Ae(Some(layout)), Source::Ae(row, col)) => {
                let key = layout
                    .keys
                    .iter()
                    .find(|key| key.row == row && key.col == col)?;
                (ae_name(key.base), Some(key.current), key.default)
            }
            _ => return None,
        };
        Some(Selection {
            source,
            name,
            current,
            default,
        })
    }

    fn name(self, code: u16) -> String {
        if self.ae() {
            ae_name(code)
        } else {
            keymap::binding_name(self.rog(), code)
                .map_or_else(|| format!("0x{code:04X}"), str::to_string)
        }
    }
}

pub(super) fn active(app: &App) -> Option<(&Device, Surface<'_>)> {
    if app.page != MainPage::Details {
        return None;
    }
    let id = app.views[0].selected.as_deref()?;
    let device = app.device(id)?;
    let detail = app.details.get(id).and_then(|result| result.as_ref().ok());
    let surface = match (&device.controls, app.detail_tab) {
        (Controls::Mouse { .. }, 1) => Surface::Mouse(match detail {
            Some(Detail::Dpi(state)) => state.buttons.as_ref(),
            _ => None,
        }),
        (
            Controls::RogKeyboard {
                product: 0x1a85, ..
            },
            0,
        ) => Surface::Rog(match detail {
            Some(Detail::Rog(state)) => Some(state.profile),
            _ => None,
        }),
        (Controls::Keyboard { .. }, 1) => Surface::Ae(
            app.ae_layout
                .as_ref()
                .filter(|(device, layout)| device == id && layout.layer == app.ae_layer)
                .map(|(_, layout)| layout),
        ),
        _ => return None,
    };
    Some((device, surface))
}

pub(super) fn apply(app: &App) -> Option<(String, Change)> {
    let (device, surface) = active(app)?;
    let selected = surface.selected(app, device)?;
    let target = app.binding.choice()?;
    if app.pending.is_some() || selected.current == Some(target) {
        return None;
    }
    let change = match (surface, selected.source) {
        (Surface::Mouse(_), Source::Mouse(i)) => Change::Mouse(MouseChange::Bind(i, target)),
        (Surface::Rog(Some(profile)), Source::Rog(source)) => Change::Rog(RogChange::Bind {
            source,
            target,
            profile,
        }),
        (Surface::Ae(Some(layout)), Source::Ae(row, col)) => Change::AeKeys(AeMapping::Bind {
            layer: layout.layer,
            row,
            col,
            target,
        }),
        _ => return None,
    };
    Some((device.id.clone(), change))
}

fn panel(c: &Canvas, r: BoxRect) {
    c.translucent(r, 20, c.look.card, 238, Some(c.look.line));
}

fn top_button(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    label: &str,
    action: Command,
) {
    dashboard::chip(c, hits, r, label, 2, Action::Mapping(action));
}

pub(super) fn draw(
    app: &App,
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    device: &Device,
    surface: Surface<'_>,
) -> i32 {
    let width = r.w.min(1170);
    let r = rect(r.x + (r.w - width) / 2, r.y, width, r.h);
    let editing = app
        .binding
        .editing()
        .then(|| surface.selected(app, device))
        .flatten();
    let motion = app.elapsed() > 0.0;
    let slide = app.binding.slide(motion);
    let split =
        matches!(surface, Surface::Mouse(Some(_))) && width >= 850 && !app.binding.focused();
    let mut end = r.y;
    if split || editing.is_none() {
        let source_w = if split {
            (r.w * 37 / 100).clamp(315, 355)
        } else {
            r.w
        };
        let source = rect(r.x, r.y, source_w, (r.h - 5).max(264));
        let shift = if split { 0 } else { slide };
        let start = hits.len();
        c.offset(shift, 0, || {
            end = draw_source(app, c, hits, source, device, surface)
        });
        for (hit, _) in &mut hits[start..] {
            hit.x += shift;
        }
    }
    if let Some(selected) = editing {
        let offset = if split {
            (r.w * 37 / 100).clamp(315, 355) + 11
        } else {
            0
        };
        let target = rect(r.x + offset, r.y, r.w - offset, (r.h - 5).max(352));
        draw_target(
            app, c, hits, target, device, surface, selected, slide, split,
        );
        end = end.max(target.y + target.h);
    } else if split {
        let offset = (r.w * 37 / 100).clamp(315, 355) + 11;
        let help = rect(r.x + offset, r.y, r.w - offset, 94);
        panel(c, help);
        c.text(
            rect(help.x + 14, help.y + 9, help.w - 28, 31),
            "鼠标按键映射",
            3,
            c.look.ink,
            false,
        );
        c.text(
            rect(help.x + 14, help.y + 45, help.w - 28, 30),
            "选择一个按键或滚轮方向来更改动作。",
            1,
            c.look.muted,
            false,
        );
        end = end.max(help.y + help.h);
    }
    end
}

fn draw_source(
    app: &App,
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    device: &Device,
    surface: Surface<'_>,
) -> i32 {
    let p = c.look;
    let x = r.x + 13;
    let w = r.w - 26;
    let title = if surface.ae() || surface.rog() {
        "选择要修改的键帽"
    } else {
        "选择要修改的鼠标按键"
    };
    let ae_strip = if surface.ae() { 38 } else { 0 };
    let offline = !surface.available();
    let bottom = if offline { 34 } else { 0 };
    let h = (r.h - 44 - ae_strip - bottom).clamp(177, 228);
    panel(c, rect(r.x, r.y, r.w, 44 + ae_strip + h + bottom));
    c.text(rect(x, r.y + 4, w - 98, 33), title, 3, p.ink, false);
    top_button(
        c,
        hits,
        rect(x + w - 87, r.y + 7, 87, 28),
        if app.binding.focused() {
            "退出放大"
        } else {
            "放大编辑"
        },
        Command::Focus,
    );
    if surface.ae() {
        let step = (w / 4).min(118);
        for (i, label) in ["基础层", "Fn1 层", "Fn2 层", "Fn3 层"]
            .into_iter()
            .enumerate()
        {
            group_select(
                c,
                hits,
                rect(x + i as i32 * step, r.y + 41, step - 5, 29),
                label,
                app.ae_layer as usize == i,
                Action::AeLayer(i as u8),
            );
        }
    }
    let area = rect(x, r.y + 40 + ae_strip, w, h - 7);
    let selected = app.binding.source();
    match surface {
        Surface::Mouse(Some(_)) => mouse_board(c, hits, area, selected),
        Surface::Mouse(None) => mouse_board(c, &mut Vec::new(), area, None),
        Surface::Rog(Some(_)) => azoth_board(c, hits, area, selected),
        Surface::Ae(Some(layout)) => ae_board(c, hits, area, layout, selected),
        Surface::Rog(None) => azoth_board(c, &mut Vec::new(), area, None),
        Surface::Ae(None) => {}
    }
    if offline {
        let status_y = r.y + 41 + ae_strip + h;
        let busy = app.pending.as_deref() == Some(device.id.as_str());
        let error = app
            .control_reply
            .as_ref()
            .filter(|(id, _, ok)| id == &device.id && !ok)
            .map(|(_, message, _)| message.as_str());
        let label = if busy {
            "正在读取板载按键…"
        } else {
            error.unwrap_or(if surface.ae() {
                "未读取到当前按键层"
            } else {
                "唤醒设备后再读取按键"
            })
        };
        c.text(rect(x, status_y, w - 96, 28), label, 1, p.muted, false);
        if !busy {
            let action = if surface.ae() {
                Action::AeLayer(app.ae_layer)
            } else {
                Action::Change(device.id.clone(), Change::Read)
            };
            dashboard::chip(
                c,
                hits,
                rect(x + w - 86, status_y, 86, 27),
                "重新读取",
                1,
                action,
            );
        }
    }
    r.y + 44 + ae_strip + h + bottom
}

fn draw_target(
    app: &App,
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    device: &Device,
    surface: Surface<'_>,
    selected: Selection,
    slide: i32,
    split: bool,
) {
    let p = c.look;
    let x = r.x + 12;
    let w = r.w - 24;
    let y = r.y;
    let choice = app.binding.choice();
    let busy = app.pending.as_deref() == Some(device.id.as_str());
    let apply = !busy && choice.is_some() && choice != selected.current;
    let draft = choice.map(|code| surface.name(code));
    let current = selected.current.map(|code| surface.name(code));
    let feedback = app
        .control_reply
        .as_ref()
        .filter(|(id, _, _)| id == &device.id);
    let pulse = app.binding.pulse(app.elapsed() > 0.0);

    panel(c, rect(r.x, y, r.w, 78));
    if !split {
        top_button(c, hits, rect(x, y + 7, 91, 27), "‹ 设备按键", Command::Back);
        top_button(
            c,
            hits,
            rect(x + w - 217, y + 7, 74, 27),
            if app.binding.focused() {
                "退出放大"
            } else {
                "放大编辑"
            },
            Command::Focus,
        );
    }
    top_button(
        c,
        hits,
        rect(x + w - 137, y + 7, 66, 27),
        "还原默认",
        Command::Restore(selected.default),
    );
    let button = rect(x + w - 65, y + 7, 65, 27);
    if apply {
        group_select(
            c,
            hits,
            button,
            "应用",
            true,
            Action::Mapping(Command::Apply),
        );
    } else {
        c.rounded(button, 10, mix(p.sheet, p.tint, 0.43), None);
        c.center(button, if busy { "写入中" } else { "应用" }, 1, p.muted);
    }

    let side = (w / 2 - 55).clamp(70, 260);
    let target_x = x + side + 45;
    c.text(
        rect(x + 2, y + 41, side, 28),
        &selected.name,
        3,
        p.ink,
        false,
    );
    let line = if draft.is_some() { p.accent } else { p.line };
    let end = x + side + 33;
    let left = end - 25;
    let progress = if draft.is_some() {
        1. - pulse * 0.76
    } else {
        1.
    };
    c.line(&[(left, y + 55), (end, y + 55)], p.line, 2);
    let travel = left + ((end - left) as f64 * progress) as i32;
    if draft.is_some() {
        c.line(&[(left, y + 55), (travel, y + 55)], line, 2);
    }
    c.line(
        &[(end - 4, y + 51), (end, y + 55), (end - 4, y + 59)],
        line,
        2,
    );
    let (label, ink) = if busy {
        ("正在写入…".into(), p.accent)
    } else if let Some((_, info, ok)) = feedback {
        (
            info.clone(),
            if *ok { p.energy(100).0 } else { p.energy(10).0 },
        )
    } else {
        let label = if let Some(draft) = &draft {
            if choice == selected.current {
                format!("当前 · {draft}")
            } else {
                format!("待应用 · {draft}")
            }
        } else if let Some(current) = current {
            format!("当前 · {current}")
        } else if surface.rog() {
            "选择目标 · 夜魔原映射无法读回".into()
        } else {
            "选择要映射的目标".into()
        };
        (label, if draft.is_some() { p.accent } else { p.muted })
    };
    c.text(
        rect(target_x, y + 41, x + w - target_x, 28),
        &label,
        2,
        ink,
        false,
    );

    let methods: &[(&str, Method)] = if surface.ae() {
        &[
            ("虚拟键盘", Method::Virtual),
            ("实体键盘", Method::Physical),
        ]
    } else {
        &[
            ("虚拟键盘", Method::Virtual),
            ("实体键盘", Method::Physical),
            ("鼠标动作", Method::Mouse),
            ("多媒体", Method::Media),
        ]
    };
    let mode = app.binding.method();
    let step = (w / methods.len() as i32).min(126);
    for (i, &(label, method)) in methods.iter().enumerate() {
        group_select(
            c,
            hits,
            rect(x + i as i32 * step, y + 85, step - 4, 28),
            label,
            mode == method,
            Action::Mapping(Command::Method(method)),
        );
    }

    let start_hits = hits.len();
    let top = y + 118;
    c.clip(rect(r.x, top, r.w, (r.y + r.h - top).max(1)), || {
        c.offset(slide, 0, || match mode {
            Method::Virtual => {
                let section = app.binding.section();
                let wide = r.w - 18 >= keyboard::WIDE_BOARD;
                let labels = [
                    (if wide { "标准键盘" } else { "主键区" }, KeySection::Main),
                    ("导航与数字区", KeySection::Extra),
                    ("扩展键", KeySection::Extended),
                ];
                let mut column = 0;
                for (label, key_section) in labels {
                    if key_section == KeySection::Extended && surface.rog() {
                        continue;
                    }
                    if key_section == KeySection::Extra && wide && section != KeySection::Extra {
                        continue;
                    }
                    let step = (w / 3).min(121);
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + column * step, top + 2, step - 4, 25),
                        label,
                        if section == key_section { 1 } else { 0 },
                        Action::Mapping(Command::Section(key_section)),
                    );
                    column += 1;
                }
                let board = rect(r.x, top + 32, r.w, (r.y + r.h - top - 33).max(1).min(329));
                keyboard::draw(
                    c,
                    hits,
                    board,
                    section,
                    surface.rog(),
                    choice,
                    selected.current,
                    pulse,
                );
            }
            Method::Physical => {
                let card = rect(r.x, top, r.w, 88);
                panel(c, card);
                c.text(
                    rect(x, top + 8, w - 102, 34),
                    if app.binding.listening() {
                        "按下实体键盘上的一个键"
                    } else {
                        "实体键盘录入"
                    },
                    3,
                    p.ink,
                    false,
                );
                c.text(
                    rect(x, top + 48, w, 24),
                    "录入后先确认目标，再点应用。Esc 退出录入。",
                    1,
                    p.muted,
                    false,
                );
                dashboard::chip(
                    c,
                    hits,
                    rect(x + w - 94, top + 10, 94, 29),
                    if app.binding.listening() {
                        "停止录入"
                    } else {
                        "录入按键"
                    },
                    1,
                    Action::Mapping(Command::Capture),
                );
            }
            Method::Mouse | Method::Media => {
                let options: Vec<_> = if mode == Method::Mouse {
                    keymap::mouse_actions(surface.rog()).collect()
                } else {
                    keymap::media_actions(surface.rog()).collect()
                };
                let cols = (w / 90).clamp(3, 7);
                let step = w / cols;
                let rows = options.len().div_ceil(cols as usize) as i32;
                let height = ((r.y + r.h - top - 14) / rows.max(1)).clamp(23, 37);
                panel(c, rect(r.x, top, r.w, 14 + rows * height));
                for (i, (code, label)) in options.into_iter().enumerate() {
                    let i = i as i32;
                    let hit = rect(
                        x + i % cols * step,
                        top + 7 + i / cols * height,
                        step - 5,
                        height - 4,
                    );
                    group_select(
                        c,
                        hits,
                        hit,
                        label,
                        choice == Some(code),
                        Action::Mapping(Command::Choose(code)),
                    );
                }
            }
        });
    });
    for (hit, _) in &mut hits[start_hits..] {
        hit.x += slide;
    }
}
