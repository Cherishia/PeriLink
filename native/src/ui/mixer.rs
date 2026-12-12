use super::*;

#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    pub reading: bool,
    pub writing: bool,
    pub data: Option<audio::Mix>,
    pub error: Option<String>,
    pub feedback: Option<(String, Instant)>,
    pub picker: Option<(String, bool)>,
    pub list_scroll: i32,
    pub motion: Option<Transition>,
    pub backdrop_time: f64,
}

#[derive(Clone)]
pub(super) enum Command {
    Open,
    Back,
    Pick(String, bool),
    Change(audio::MixAction),
}

pub(super) fn draw(app: &App, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>) -> i32 {
    let p = c.look;
    let panel = &app.mixer;
    let command = |command| Action::Mixer(command);
    let picker = panel.picker.as_ref().and_then(|(key, capture)| {
        let mix = panel.data.as_ref()?;
        mix.applications
            .iter()
            .find(|item| &item.key == key)
            .map(|item| (mix, item, *capture))
    });
    dashboard::chip(
        c,
        hits,
        rect(16, 16, 67, 32),
        "‹ 返回",
        1,
        command(Command::Back),
    );
    c.text(
        rect(96, 10, c.width - 110, 40),
        picker.map_or("应用混音", |(_, item, _)| &item.name),
        3,
        p.ink,
        false,
    );
    let top = if picker.is_some() { 94 } else { 58 };
    let viewport = rect(16, top, c.width - 32, (c.height - top - 47).max(0));
    let output_count = picker.map_or(0, |(mix, _, capture)| {
        mix.endpoints
            .iter()
            .filter(|item| item.capture == capture)
            .count() as i32
            + 1
    });
    let content_height = if picker.is_some() {
        output_count * 47
    } else {
        panel
            .data
            .as_ref()
            .map_or(0, |mix| mix.applications.len() as i32 * 69)
    };
    let max = (content_height - viewport.h).max(0);
    let scroll = app.views[1].scroll.clamp(0, max);
    let shift = panel
        .motion
        .as_ref()
        .map_or(0, |motion| motion.value(Instant::now()).round() as i32);
    let row = |index, height| {
        rect(
            viewport.x,
            viewport.y + index * height - scroll + shift,
            viewport.w - 8,
            height - 6,
        )
    };
    let feedback = panel
        .feedback
        .as_ref()
        .filter(|(_, start)| start.elapsed() < Duration::from_secs(5));
    if let Some((_, item, capture)) = picker {
        let tab_w = (c.width - 39) / 2;
        for (index, (target, label)) in [(false, "输出设备"), (true, "输入设备")]
            .into_iter()
            .enumerate()
        {
            let area = rect(16 + index as i32 * (tab_w + 7), 52, tab_w, 32);
            c.rounded(
                area,
                10,
                if target == capture { p.accent } else { p.card },
                Some(p.line),
            );
            c.center(
                area,
                label,
                1,
                if target == capture { p.card } else { p.ink },
            );
            hits.push((area, command(Command::Pick(item.key.clone(), target))));
        }
    }
    let list_start = hits.len();
    c.clip(viewport, || {
        if let Some((mix, item, capture)) = picker {
            let selected = if capture { &item.input } else { &item.output };
            let options = std::iter::once((None, "跟随 Windows 默认")).chain(
                mix.endpoints
                    .iter()
                    .filter(|item| item.capture == capture)
                    .map(|item| (Some(&item.id), item.name.as_str())),
            );
            for (index, (id, label)) in options.enumerate() {
                let area = row(index as i32, 47);
                if area.y + area.h <= viewport.y || area.y >= viewport.y + viewport.h {
                    continue;
                }
                let checked = match (selected.as_ref(), id) {
                    (None, None) => true,
                    (Some(one), Some(other)) => one.eq_ignore_ascii_case(other),
                    _ => false,
                };
                c.rounded(
                    area,
                    11,
                    if checked { p.tint } else { p.card },
                    Some(p.line),
                );
                c.text(
                    rect(area.x + 13, area.y, area.w - 56, area.h),
                    label,
                    1,
                    p.ink,
                    false,
                );
                if checked {
                    c.center(
                        rect(area.x + area.w - 36, area.y, 25, area.h),
                        "✓",
                        2,
                        p.accent,
                    );
                } else if !panel.writing {
                    hits.push((
                        area,
                        command(Command::Change(audio::MixAction::Route {
                            app: item.key.clone(),
                            capture,
                            endpoint: id.cloned(),
                        })),
                    ));
                }
            }
        } else if let Some(mix) = panel
            .data
            .as_ref()
            .filter(|mix| !mix.applications.is_empty())
        {
            for (index, item) in mix.applications.iter().enumerate() {
                let area = row(index as i32, 69);
                if area.y + area.h <= viewport.y || area.y >= viewport.y + viewport.h {
                    continue;
                }
                c.rounded(area, 13, p.card, Some(p.line));
                c.text(
                    rect(area.x + 12, area.y + 3, area.w - 95, 26),
                    &item.name,
                    2,
                    p.ink,
                    false,
                );
                if item.can_route {
                    dashboard::chip(
                        c,
                        hits,
                        rect(area.x + area.w - 77, area.y + 4, 67, 24),
                        "设备 ›",
                        0,
                        command(Command::Pick(item.key.clone(), false)),
                    );
                }
                let value = app
                    .drag
                    .as_ref()
                    .filter(|drag| drag.control == RangeControl::MixVolume && drag.id == item.key)
                    .map_or(item.volume, |drag| drag.value);
                let speaker = rect(area.x + 8, area.y + 29, 67, 27);
                let ink = if item.muted { p.muted } else { p.accent };
                c.rounded(speaker, 8, p.tint, None);
                c.center(speaker, if item.muted { "已静音" } else { "静音" }, 0, ink);
                let slider = rect(area.x + 84, area.y + 30, area.w - 139, 26);
                let center = slider.y + 13;
                let amount = slider.w * i32::from(value) / 100;
                c.rounded(rect(slider.x, center - 2, slider.w, 4), 2, p.line, None);
                c.rounded(rect(slider.x, center - 2, amount, 4), 2, ink, None);
                c.rounded(
                    rect(slider.x + amount - 6, center - 6, 12, 12),
                    6,
                    p.card,
                    Some(ink),
                );
                c.text(
                    rect(area.x + area.w - 45, slider.y, 34, slider.h),
                    &format!("{value}%"),
                    0,
                    ink,
                    true,
                );
                if !panel.writing {
                    hits.push((
                        speaker,
                        command(Command::Change(audio::MixAction::Mute(
                            item.key.clone(),
                            !item.muted,
                        ))),
                    ));
                    hits.push((
                        slider,
                        Action::Range(item.key.clone(), RangeControl::MixVolume),
                    ));
                }
            }
        } else {
            c.center(
                rect(viewport.x, viewport.y + 7, viewport.w, 42),
                panel.error.as_deref().unwrap_or(if panel.reading {
                    "正在读取应用音频…"
                } else {
                    "播放声音后，应用会出现在这里"
                }),
                1,
                p.muted,
            );
        }
    });
    let mut list = hits.split_off(list_start);
    list.retain(|(area, _)| area.y >= viewport.y && area.y + area.h <= viewport.y + viewport.h);
    hits.extend(list);
    if max > 0 {
        let travel = viewport.h.max(1);
        let height = (travel * travel / (travel + max))
            .clamp(1, travel)
            .max(16)
            .min(travel);
        c.rounded(
            rect(
                c.width - 13,
                viewport.y + (travel - height) * scroll / max,
                3,
                height,
            ),
            2,
            p.muted,
            None,
        );
    }
    let footer = c.height - 38;
    if let Some((message, _)) = feedback {
        c.text(
            rect(16, footer, c.width - 149, 27),
            message,
            0,
            p.muted,
            false,
        );
    } else if let Some(data) = &panel.data {
        c.text(
            rect(16, footer, c.width - 149, 27),
            &format!("{} 个应用", data.applications.len()),
            0,
            p.muted,
            false,
        );
    }
    dashboard::chip(
        c,
        hits,
        rect(c.width - 137, footer, 121, 28),
        "Windows 混音器 ↗",
        0,
        Action::WebDriver("ms-settings:apps-volume"),
    );
    max
}
