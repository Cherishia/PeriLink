use super::*;
use devices::peripherals::ae64::{Field, Key, Operation, Reading, Snapshot, Values};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Section {
    #[default]
    Travel,
    Rapid,
    DeadZone,
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Reload,
    Key(Key),
    Section(Section),
    Mode(u8),
    Edit(Field),
    Set(Field, u16),
    Live,
    Apply,
    Reset,
}

struct Input {
    field: Field,
    value: String,
    replace: bool,
}

#[derive(Default)]
pub(super) struct Editor {
    pub id: String,
    layout: Option<AeLayout>,
    reading: Option<Reading>,
    draft: Option<Values>,
    section: Section,
    input: Option<Input>,
    requested: Option<Key>,
    error: Option<String>,
    triggers: Vec<(Key, u16)>,
    live_paused: bool,
    last_request: Option<Instant>,
    sample: Option<(ae64::Travel, Instant)>,
    peak: u16,
}

pub(super) struct Slider {
    pub area: BoxRect,
    pub field: Field,
    pub min: u16,
    pub max: u16,
}

impl Slider {
    pub fn value(&self, x: i32) -> u16 {
        let pos = (x - self.area.x - 7).clamp(0, self.area.w - 14);
        let span = i32::from(self.max - self.min);
        self.min + ((span * pos + (self.area.w - 14) / 2) / (self.area.w - 14)) as u16
    }
}

impl Editor {
    pub fn receive(&mut self, result: Result<Snapshot, String>) {
        match result {
            Ok(snapshot) => {
                if let Some(layout) = snapshot.layout {
                    self.layout = Some(layout);
                    self.triggers.clear();
                }
                if self
                    .reading
                    .is_some_and(|reading| reading.profile != snapshot.reading.profile)
                {
                    self.triggers.clear();
                }
                for (key, travel) in snapshot.triggers {
                    if let Some(entry) = self.triggers.iter_mut().find(|entry| entry.0 == key) {
                        entry.1 = travel;
                    } else {
                        self.triggers.push((key, travel));
                    }
                }
                if self
                    .reading
                    .is_none_or(|reading| reading.key != snapshot.reading.key)
                {
                    self.sample = None;
                    self.peak = 0;
                }
                self.reading = Some(snapshot.reading);
                self.draft = Some(snapshot.reading.values);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        self.requested = None;
    }

    pub fn sample_key(&mut self, id: &str, now: Instant) -> Option<Key> {
        if self.id != id
            || self.live_paused
            || self.requested.is_some()
            || self
                .last_request
                .is_some_and(|last| now.duration_since(last) < Duration::from_millis(48))
        {
            return None;
        }
        let key = self.reading?.key;
        self.last_request = Some(now);
        Some(key)
    }

    pub fn receive_sample(&mut self, id: &str, key: Key, sample: Result<ae64::Travel, String>) {
        if self.id == id
            && !self.live_paused
            && self.reading.is_some_and(|reading| reading.key == key)
        {
            self.sample = sample.ok().map(|sample| {
                self.peak = self.peak.max(sample.distance);
                (sample, Instant::now())
            });
        }
    }

    pub fn editing(&self) -> bool {
        self.input.is_some()
    }

    pub fn cancel_text(&mut self) {
        self.input = None;
    }

    pub fn character(&mut self, ch: char) {
        if let Some(input) = &mut self.input {
            if ch == '\u{8}' {
                input.replace = false;
                input.value.pop();
            } else if ch == '\u{1}' {
                input.replace = true;
            } else if ch.is_ascii_digit() || matches!(ch, '.' | ',') {
                if input.replace {
                    input.replace = false;
                    input.value.clear();
                }
                if input.value.len() < 7 {
                    input.value.push(if ch == ',' { '.' } else { ch });
                }
            }
        }
    }

    pub fn commit_text(&mut self) -> bool {
        let Some(input) = self.input.as_ref() else {
            return true;
        };
        let (Some(reading), Some(draft)) = (self.reading, self.draft.as_mut()) else {
            return false;
        };
        let (min, max) = reading.limits(input.field);
        if let Some(value) = parse_value(&input.value).filter(|value| (min..=max).contains(value)) {
            draft.set(input.field, value);
            self.input = None;
            self.error = None;
            true
        } else {
            self.error = Some(format!(
                "请输入 {} 至 {} mm，最多三位小数",
                mm(min),
                mm(max)
            ));
            false
        }
    }

    pub fn command(&mut self, command: Command) -> Option<Operation> {
        match command {
            Command::Reload => {
                self.cancel_text();
                self.error = None;
                Some(
                    self.reading
                        .map_or(Operation::Open, |reading| Operation::Reload(reading.key)),
                )
            }
            Command::Key(key) => {
                if self.reading.is_some_and(|reading| reading.key == key) {
                    return None;
                }
                if self
                    .reading
                    .zip(self.draft)
                    .is_some_and(|(reading, draft)| reading.values != draft)
                    || self.editing()
                {
                    self.error = Some("请先应用或撤销当前按键的修改".into());
                    return None;
                }
                self.error = None;
                self.requested = Some(key);
                Some(Operation::Read(key))
            }
            Command::Reset => {
                self.draft = self.reading.map(|reading| reading.values);
                self.error = None;
                self.cancel_text();
                None
            }
            Command::Live => {
                self.live_paused = !self.live_paused;
                self.sample = None;
                self.peak = 0;
                None
            }
            _ if !self.commit_text() => None,
            Command::Section(section) => {
                self.section = section;
                None
            }
            Command::Edit(field) => {
                if let Some(draft) = self.draft {
                    self.input = Some(Input {
                        field,
                        value: mm(draft.value(field)),
                        replace: true,
                    });
                }
                None
            }
            Command::Mode(mode) => {
                if let (Some(reading), Some(draft)) = (self.reading, self.draft.as_mut()) {
                    *draft = reading.with_mode(*draft, mode);
                }
                None
            }
            Command::Set(field, value) => {
                if let (Some(reading), Some(draft)) = (self.reading, self.draft.as_mut()) {
                    let (min, max) = reading.limits(field);
                    draft.set(field, value.clamp(min, max));
                }
                None
            }
            Command::Apply => {
                let (expected, values) = self.reading.zip(self.draft)?;
                (expected.values != values).then_some(Operation::Apply { expected, values })
            }
        }
    }
}

fn mm(n: u16) -> String {
    format!("{}.{:03}", n / 1000, n % 1000)
}

fn parse_value(s: &str) -> Option<u16> {
    let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
    if s.is_empty() || s == "." || fraction.len() > 3 {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<u16>().ok()?
    };
    let decimals = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u16>().ok()?
    };
    whole
        .checked_mul(1000)?
        .checked_add(decimals * 10u16.pow(3 - fraction.len() as u32))
}

fn editor(app: &App) -> Option<&Editor> {
    (app.views[0].selected.as_deref() == Some(&app.ae_performance.id))
        .then_some(&app.ae_performance)
}

pub(super) fn footer(app: &App, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>, r: BoxRect) {
    let p = c.look;
    c.translucent(r, 14, p.card, 245, Some(p.line));
    let Some(editor) = editor(app) else { return };
    let busy = app.pending.is_some();
    let changed = editor
        .reading
        .zip(editor.draft)
        .is_some_and(|(reading, draft)| reading.values != draft)
        || editor.editing();
    let success = app
        .control_reply
        .as_ref()
        .filter(|(id, _, ok)| *ok && id == &editor.id)
        .map(|(_, message, _)| message.as_str());
    let label = if busy {
        "正在和键盘通信…"
    } else if let Some(error) = &editor.error {
        error
    } else if changed {
        "有修改待应用"
    } else {
        success.unwrap_or("板载设置")
    };
    let label_w = r.w - 248;
    let ink = if editor.error.is_some() {
        p.energy(10).0
    } else {
        p.muted
    };
    c.text(
        rect(r.x + 12, r.y + 2, label_w, r.h - 4),
        label,
        1,
        ink,
        false,
    );
    for (cmd, label, width, right) in [
        (Command::Reload, "重新读取", 66, 223),
        (Command::Reset, "撤销", 43, 150),
        (Command::Apply, "应用到键盘", 92, 100),
    ] {
        let primary = matches!(cmd, Command::Apply);
        let item = rect(r.x + r.w - right, r.y + 6, width, r.h - 12);
        if (changed || matches!(cmd, Command::Reload)) && !busy {
            button(c, hits, item, label, primary, Action::AePerformance(cmd));
        } else {
            c.center(item, label, 0, p.muted);
        }
    }
}

fn key_grid(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    area: BoxRect,
    layout: &AeLayout,
    editor: &Editor,
    reading: Reading,
    draft: Values,
    busy: bool,
) {
    let p = c.look;
    let selected = editor.requested.unwrap_or(reading.key);
    let bed = mix(rgb(21, 31, 40), p.accent, 0.15);
    let active = mix(rgb(108, 226, 194), p.hue, 0.22);
    c.rounded(area, 15, bed, Some(mix(bed, WHITE, 0.10)));
    let grid = rect(area.x + 10, area.y + 10, area.w - 20, area.h - 20);
    for (key, item) in mapping::boards::ae_key_rects(grid, layout) {
        let pos = Key(key.row, key.col);
        let is_selected = pos == selected;
        let hot = c.pointer.is_some_and(|(x, y)| item.contains(x, y));
        let editable = key.base < 0xf100;
        let fill = if is_selected {
            mix(bed, active, 0.34)
        } else {
            mix(bed, WHITE, if hot && editable { 0.19 } else { 0.10 })
        };
        let border = if is_selected {
            active
        } else {
            mix(bed, WHITE, 0.20)
        };
        c.rounded(item, 5, fill, Some(border));
        let label = mapping::boards::ae_cap_label(key, true);
        let threshold = if pos == reading.key {
            Some(draft.trigger())
        } else {
            editor
                .triggers
                .iter()
                .find_map(|(key, value)| (*key == pos).then_some(*value))
        };
        let threshold = threshold.filter(|_| item.w >= 29 && item.h >= 27);
        let cap_ink = if editable {
            WHITE
        } else {
            mix(bed, WHITE, 0.44)
        };
        if let Some(threshold) = threshold {
            c.center(
                rect(item.x, item.y + 1, item.w, item.h / 2),
                &label,
                1,
                cap_ink,
            );
            c.center(
                rect(item.x, item.y + item.h / 2, item.w, item.h / 2 - 1),
                &mm(threshold),
                0,
                if is_selected {
                    active
                } else {
                    mix(bed, WHITE, 0.71)
                },
            );
        } else {
            c.center(item, &label, 0, cap_ink);
        }
        if !busy && editable {
            hits.push((item, Action::AePerformance(Command::Key(pos))));
        }
    }
}

fn live_meter(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    editor: &Editor,
    reading: Reading,
    draft: Values,
) {
    let p = c.look;
    let meter = rect(r.x + 12, r.y + 58, r.w - 24, 10);
    let live = editor
        .sample
        .filter(|(_, at)| at.elapsed() < Duration::from_millis(500))
        .map(|(sample, _)| sample);
    let status = match (editor.live_paused, live.and_then(|s| s.pressed)) {
        (true, _) => "实时检测已暂停",
        (_, Some(true)) => "已触发",
        (_, Some(false)) => "未触发",
        _ => "等待键盘读数",
    };
    let travel = live.map_or_else(|| "—".to_owned(), |s| format!("{} mm", mm(s.distance)));
    let level = live.map_or(0, |s| s.distance);
    let marker = |value: u16| {
        meter.x + meter.w * i32::from(value.min(reading.max_travel)) / i32::from(reading.max_travel)
    };
    let accent = if live.is_some_and(|sample| sample.pressed == Some(true)) {
        p.energy(100).0
    } else {
        p.accent
    };
    c.text(
        rect(r.x + 12, r.y + 2, r.w - 105, 22),
        "实时按压行程",
        1,
        p.muted,
        false,
    );
    c.text(
        rect(r.x + 12, r.y + 25, (r.w / 2).max(100), 28),
        &travel,
        3,
        p.ink,
        false,
    );
    c.text(
        rect(r.x + r.w / 2, r.y + 25, r.w / 2 - 12, 28),
        status,
        1,
        accent,
        true,
    );
    dashboard::chip(
        c,
        hits,
        rect(r.x + r.w - 82, r.y + 2, 70, 24),
        if editor.live_paused {
            "继续检测"
        } else {
            "暂停检测"
        },
        0,
        Action::AePerformance(Command::Live),
    );
    c.rounded(meter, 5, p.line, None);
    if level > 0 {
        c.rounded(
            rect(meter.x, meter.y, marker(level) - meter.x, meter.h),
            5,
            accent,
            None,
        );
    }
    let set = marker(draft.trigger());
    c.rounded(rect(set - 1, meter.y - 4, 2, meter.h + 8), 1, p.ink, None);
    c.text(
        rect(meter.x, r.y + 70, meter.w, 20),
        &format!(
            "设定 {} mm    峰值 {} mm",
            mm(draft.trigger()),
            mm(editor.peak)
        ),
        0,
        p.muted,
        false,
    );
    let end = format!("{} mm", mm(reading.max_travel));
    c.text(rect(meter.x, r.y + 70, meter.w, 20), &end, 0, p.muted, true);
}

fn settings_field(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    editor: &Editor,
    reading: Reading,
    draft: Values,
    field: Field,
    label: &str,
    enabled: bool,
) {
    let p = c.look;
    let (min, max) = reading.limits(field);
    let value = draft.value(field);
    let editing = editor.input.as_ref().filter(|input| input.field == field);
    let text = editing.map_or_else(|| mm(value), |input| input.value.clone());
    let input = rect(r.x + r.w - 85, r.y, 85, 27);
    c.text(rect(r.x, r.y, r.w - 92, 27), label, 2, p.ink, false);
    c.rounded(
        input,
        8,
        if editing.is_some() { p.tint } else { p.sheet },
        Some(if editing.is_some() { p.accent } else { p.line }),
    );
    c.center(input, &format!("{text} mm"), 1, p.ink);
    let hit = rect(r.x, r.y + 29, r.w, 21);
    let bar = rect(hit.x + 7, hit.y + 8, hit.w - 14, 5);
    let distance = bar.w * i32::from(value.clamp(min, max) - min) / i32::from(max - min).max(1);
    c.rounded(bar, 3, p.line, None);
    if distance > 0 {
        c.rounded(rect(bar.x, bar.y, distance, bar.h), 3, p.accent, None);
    }
    c.rounded(
        rect(bar.x + distance - 6, bar.y - 4, 13, 13),
        7,
        p.card,
        Some(p.accent),
    );
    c.text(rect(r.x, r.y + 49, r.w, 19), &mm(min), 0, p.muted, false);
    c.text(
        rect(r.x, r.y + 49, r.w, 19),
        &format!("{} mm", mm(max)),
        0,
        p.muted,
        true,
    );
    if enabled {
        hits.push((input, Action::AePerformance(Command::Edit(field))));
        hits.push((hit, Action::AeSlider(field, min, max)));
    }
}

pub(super) fn draw(app: &App, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>, r: BoxRect) -> i32 {
    let p = c.look;
    let busy = app.pending.is_some();
    let empty = Editor::default();
    let editor = editor(app).unwrap_or(&empty);
    let (Some(layout), Some(reading), Some(draft)) = (&editor.layout, editor.reading, editor.draft)
    else {
        c.translucent(rect(r.x, r.y, r.w, 72), 16, p.card, 241, Some(p.line));
        c.text(
            rect(r.x + 13, r.y + 8, r.w - 112, 50),
            editor.error.as_deref().unwrap_or(if busy {
                "正在读取键盘和逐键参数…"
            } else {
                "读取键盘后开始调校"
            }),
            1,
            p.ink,
            false,
        );
        if !busy {
            button(
                c,
                hits,
                rect(r.x + r.w - 89, r.y + 21, 76, 30),
                "读取设备",
                true,
                Action::AePerformance(Command::Reload),
            );
        }
        return r.y + 72;
    };
    let pane = |area| c.translucent(area, 16, p.card, 241, Some(p.line));
    let side = r.w >= 845;
    let panel_w = if side {
        (r.w * 34 / 100).clamp(300, 430)
    } else {
        r.w
    };
    let board_w = if side { r.w - panel_w - 12 } else { r.w };
    let board_h = (board_w * 30 / 100).clamp(145, 265);
    let visual = rect(r.x, r.y, board_w, board_h + 139);
    pane(visual);
    c.text(
        rect(visual.x + 13, visual.y + 3, board_w - 191, 33),
        "键位触发点 · mm",
        2,
        p.ink,
        false,
    );
    c.text(
        rect(visual.x + board_w - 169, visual.y + 4, 83, 29),
        &format!("板载配置 {}", reading.profile + 1),
        0,
        p.muted,
        true,
    );
    let expand = if unsafe { IsZoomed(app.main) } == 0 {
        "放大编辑"
    } else {
        "还原窗口"
    };
    dashboard::chip(
        c,
        hits,
        rect(visual.x + board_w - 80, visual.y + 6, 71, 25),
        expand,
        0,
        Action::Maximize,
    );
    let board = rect(visual.x + 9, visual.y + 39, board_w - 18, board_h);
    key_grid(c, hits, board, layout, editor, reading, draft, busy);
    live_meter(
        c,
        hits,
        rect(visual.x, board.y + board.h + 5, board_w, 91),
        editor,
        reading,
        draft,
    );

    let panel_x = if side { r.x + board_w + 12 } else { r.x };
    let panel_y = if side { r.y } else { r.y + visual.h + 11 };
    let fields: &[(Field, &str)] = match editor.section {
        Section::Travel => &[(Field::Actuation, "普通触发行程")],
        Section::Rapid => &[
            (Field::FirstTouch, "首次触发"),
            (Field::Press, "按下触发"),
            (Field::Release, "松开重置"),
        ],
        Section::DeadZone => &[
            (Field::TopDeadZone, "初始死区"),
            (Field::BottomDeadZone, "触底死区"),
        ],
    };
    let rt = editor.section == Section::Rapid;
    let panel_h = (119 + fields.len() as i32 * 73 + if rt { 38 } else { 0 }).max(if side {
        visual.h
    } else {
        0
    });
    pane(rect(panel_x, panel_y, panel_w, panel_h));
    let label = layout
        .keys
        .iter()
        .find(|key| Key(key.row, key.col) == editor.requested.unwrap_or(reading.key))
        .map_or_else(
            || "按键".into(),
            |key| mapping::boards::ae_cap_label(key, true),
        );
    c.text(
        rect(panel_x + 13, panel_y + 8, panel_w - 26, 28),
        &format!("{label} 键调校"),
        3,
        p.ink,
        false,
    );
    let step = (panel_w - 26) / 3;
    for (i, (section, label)) in [
        (Section::Travel, "触发"),
        (Section::Rapid, "快速触发"),
        (Section::DeadZone, "死区"),
    ]
    .into_iter()
    .enumerate()
    {
        let item = rect(panel_x + 13 + step * i as i32, panel_y + 44, step - 4, 29);
        dashboard::chip(
            c,
            hits,
            item,
            label,
            if section == editor.section { 1 } else { 0 },
            Action::AePerformance(Command::Section(section)),
        );
    }
    let mut y = panel_y + 93;
    if rt {
        c.text(
            rect(panel_x + 13, y, panel_w - 26, 28),
            "RT 模式",
            1,
            p.ink,
            false,
        );
        let options: &[(u8, &str)] = if reading.continuous_rt {
            &[(0, "关闭"), (1, "持续"), (2, "单次")]
        } else {
            &[(0, "关闭"), (1, "开启")]
        };
        for (i, &(mode, label)) in options.iter().enumerate() {
            let item = rect(
                panel_x + panel_w - 13 - (options.len() - i) as i32 * 55,
                y,
                51,
                27,
            );
            if !busy {
                button(
                    c,
                    hits,
                    item,
                    label,
                    mode == draft.mode(),
                    Action::AePerformance(Command::Mode(mode)),
                );
            } else {
                c.center(item, label, 0, p.muted);
            }
        }
        y += 37;
    }
    for &(field, label) in fields {
        settings_field(
            c,
            hits,
            rect(panel_x + 13, y, panel_w - 26, 67),
            editor,
            reading,
            draft,
            field,
            label,
            !busy,
        );
        y += 73;
    }
    if editor.section == Section::Travel && !busy {
        for (i, (value, label)) in [(200, "0.2"), (1000, "1.0"), (1500, "1.5"), (2000, "2.0")]
            .into_iter()
            .enumerate()
        {
            if value <= reading.max_travel {
                let step = (panel_w - 24) / 4;
                let item = rect(panel_x + 12 + i as i32 * step, y, step - 4, 23);
                dashboard::chip(
                    c,
                    hits,
                    item,
                    label,
                    if draft.value(Field::Actuation) == value {
                        1
                    } else {
                        0
                    },
                    Action::AePerformance(Command::Set(Field::Actuation, value)),
                );
            }
        }
    }
    (panel_y + panel_h).max(visual.y + visual.h)
}

#[cfg(test)]
mod tests {
    use super::parse_value;

    #[test]
    fn decimal_inputs_use_exact_thousandths() {
        for (input, expected) in [
            ("0.010", Some(10)),
            (".25", Some(250)),
            ("3.", Some(3000)),
            ("0", Some(0)),
            ("0.0005", None),
            ("99", None),
            (".", None),
        ] {
            assert_eq!(parse_value(input), expected, "{input}");
        }
    }
}
