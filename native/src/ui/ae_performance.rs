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
    PresetMode(Field),
    Preset(Field, usize),
    Set(Field, u16),
    Live,
    Apply,
    Reset,
}

struct Input {
    field: Field,
    slot: Option<usize>,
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
    preset_mode: Option<Field>,
    requested: Option<Key>,
    error: Option<String>,
    triggers: Vec<(Key, u16)>,
    live_paused: bool,
    last_request: Option<Instant>,
    refresh_on_return: bool,
    live: LiveTravel,
}

const TAP_HOLD: Duration = Duration::from_millis(230);

#[derive(Clone, Copy, Default)]
struct LiveKey {
    sample: ae64::Travel,
    peak: u16,
    released: Option<Instant>,
}

struct LiveTravel {
    keys: [LiveKey; ae64::KEY_SLOTS],
    last: Option<Key>,
    available: bool,
}

impl Default for LiveTravel {
    fn default() -> Self {
        Self {
            keys: [LiveKey::default(); ae64::KEY_SLOTS],
            last: None,
            available: false,
        }
    }
}

impl LiveTravel {
    fn stop(&mut self) -> bool {
        if !self.available {
            return false;
        }
        self.available = false;
        for key in &mut self.keys {
            key.sample = ae64::Travel::default();
            key.released = None;
        }
        true
    }

    fn update(&mut self, layout: &AeLayout, frame: &ae64::TravelFrame, now: Instant) -> bool {
        let mut changed = !self.available;
        self.available = true;
        let mut newest = None;
        let mut deepest = None;
        for entry in layout.keys.iter().filter(|entry| entry.base < 0xf100) {
            let pos = Key(entry.row, entry.col);
            let key = &mut self.keys[pos.slot()];
            let sample = frame.key(pos);
            changed |= key.sample != sample;
            if sample.active() {
                if !key.sample.active() {
                    if newest.is_none_or(|(_, distance)| sample.distance > distance) {
                        newest = Some((pos, sample.distance));
                    }
                    key.peak = sample.distance;
                }
                key.peak = key.peak.max(sample.distance);
                key.released = None;
                if deepest.is_none_or(|(_, distance)| sample.distance > distance) {
                    deepest = Some((pos, sample.distance));
                }
            } else if key.sample.active() {
                key.released = Some(now);
            } else if key
                .released
                .is_some_and(|at| now.duration_since(at) >= TAP_HOLD)
            {
                key.released = None;
                changed = true;
            }
            key.sample = sample;
        }
        if let Some((pos, _)) = newest.or_else(|| {
            let last_is_down = self
                .last
                .is_some_and(|key| self.keys[key.slot()].sample.active());
            deepest.filter(|_| !last_is_down)
        }) {
            self.last = Some(pos);
        }
        changed
    }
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
                self.reading = Some(snapshot.reading);
                self.draft = Some(snapshot.reading.values);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        self.requested = None;
    }

    pub fn leave_foreground(&mut self) -> bool {
        self.refresh_on_return |= self.reading.is_some();
        self.live.stop()
    }

    pub fn sync_on_return(&mut self) -> Option<Operation> {
        if !self.refresh_on_return || self.has_draft() {
            return None;
        }
        self.refresh_on_return = false;
        self.reading.map(|reading| Operation::Reload(reading.key))
    }

    pub fn should_sample(&mut self, id: &str, now: Instant, eco: bool) -> bool {
        if self.id != id
            || self.live_paused
            || self.layout.is_none()
            || self.last_request.is_some_and(|last| {
                now.duration_since(last) < Duration::from_millis(if eco { 95 } else { 28 })
            })
        {
            return false;
        }
        self.last_request = Some(now);
        true
    }

    pub fn receive_sample(
        &mut self,
        id: &str,
        frame: Result<Box<ae64::TravelFrame>, String>,
    ) -> bool {
        if self.id != id || self.live_paused {
            return false;
        }
        match (self.layout.as_ref(), frame) {
            (Some(layout), Ok(frame)) => self.live.update(layout, &frame, Instant::now()),
            _ => self.live.stop(),
        }
    }

    fn has_draft(&self) -> bool {
        self.editing()
            || self
                .reading
                .zip(self.draft)
                .is_some_and(|(reading, draft)| reading.values != draft)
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

    pub fn commit_text(&mut self, settings: &mut Settings) -> bool {
        let Some(input) = self.input.as_ref() else {
            return true;
        };
        let (Some(reading), Some(draft)) = (self.reading, self.draft.as_mut()) else {
            return false;
        };
        let (min, max) = reading.limits(input.field);
        if let Some(value) = parse_value(&input.value).filter(|value| (min..=max).contains(value)) {
            if let Some(index) = input.slot {
                let mut values = presets(settings, reading, input.field);
                values[index] = value;
                let serialized = values.map(|value| value.to_string()).join(",");
                if settings
                    .set(preset_defaults(input.field).0, serialized)
                    .is_err()
                {
                    self.error = Some("保存预设失败，请重试".into());
                    return false;
                }
            } else {
                draft.set(input.field, value);
            }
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

    pub fn command(&mut self, command: Command, settings: &mut Settings) -> Option<Operation> {
        match command {
            Command::Reload => {
                self.refresh_on_return = false;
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
                if self.has_draft() {
                    self.error = Some("请先应用或撤销当前按键的修改".into());
                    return None;
                }
                self.error = None;
                self.requested = Some(key);
                self.preset_mode = None;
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
                self.live = LiveTravel::default();
                self.last_request = None;
                None
            }
            _ if !self.commit_text(settings) => None,
            Command::Section(section) => {
                self.section = section;
                self.preset_mode = None;
                None
            }
            Command::Edit(field) => {
                if let Some(draft) = self.draft {
                    self.input = Some(Input {
                        field,
                        slot: None,
                        value: mm(draft.value(field)),
                        replace: true,
                    });
                }
                None
            }
            Command::PresetMode(field) => {
                self.preset_mode = (self.preset_mode != Some(field)).then_some(field);
                None
            }
            Command::Preset(field, slot) => {
                if let (Some(reading), Some(draft)) = (self.reading, self.draft.as_mut()) {
                    let value = presets(settings, reading, field)[slot];
                    if self.preset_mode == Some(field) {
                        self.input = Some(Input {
                            field,
                            slot: Some(slot),
                            value: mm(value),
                            replace: true,
                        });
                    } else {
                        draft.set(field, value);
                    }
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

const FIELD_HEIGHT: i32 = 110;

fn preset_defaults(field: Field) -> (&'static str, [u16; 4]) {
    match field {
        Field::Actuation => ("ae-trigger-presets", [200, 1000, 1500, 2000]),
        Field::FirstTouch => ("ae-first-touch-presets", [200, 500, 1000, 1500]),
        Field::Press => ("ae-press-presets", [100, 200, 300, 500]),
        Field::Release => ("ae-release-presets", [100, 200, 300, 500]),
        Field::TopDeadZone => ("ae-top-dead-zone-presets", [0, 100, 200, 300]),
        Field::BottomDeadZone => ("ae-bottom-dead-zone-presets", [0, 100, 200, 300]),
    }
}

fn presets(settings: &Settings, reading: Reading, field: Field) -> [u16; 4] {
    let (key, mut defaults) = preset_defaults(field);
    let (min, max) = reading.limits(field);
    for (slot, value) in defaults
        .iter_mut()
        .zip(settings.value(key).unwrap_or("").split(','))
    {
        if let Some(value) = value
            .parse()
            .ok()
            .filter(|value| (min..=max).contains(value))
        {
            *slot = value;
        }
    }
    defaults.map(|value| value.clamp(min, max))
}

fn short_mm(value: u16) -> String {
    let magnitude = mm(value);
    let trimmed = magnitude.trim_end_matches('0');
    if trimmed.ends_with('.') {
        format!("{trimmed}0")
    } else {
        trimmed.to_owned()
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
    let changed = editor.has_draft();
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
        success.unwrap_or("板载配置 · 切回此窗口同步")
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
    let bed = mix(rgb(17, 25, 31), p.accent, 0.10);
    let selection = mix(rgb(158, 182, 232), p.hue, 0.30);
    let glow = rgb(125, 236, 182);
    c.rounded(area, 16, bed, Some(mix(bed, WHITE, 0.13)));
    let grid = rect(area.x + 10, area.y + 11, area.w - 20, area.h - 22);
    for (key, item) in mapping::boards::ae_key_rects(grid, layout) {
        let pos = Key(key.row, key.col);
        let is_selected = pos == selected;
        let hot = c.pointer.is_some_and(|(x, y)| item.contains(x, y));
        let editable = key.base < 0xf100;
        let live = editor.live.keys[pos.slot()];
        let down = editable && live.sample.active();
        let show_travel = editable && (down || live.released.is_some());
        let base = mix(bed, WHITE, if hot && editable { 0.17 } else { 0.08 });
        let fill = if down && live.sample.pressed == Some(true) {
            mix(base, glow, 0.28)
        } else if show_travel {
            mix(base, glow, if down { 0.18 } else { 0.10 })
        } else if is_selected {
            mix(base, selection, 0.17)
        } else {
            base
        };
        let border = if is_selected {
            selection
        } else if show_travel {
            mix(base, glow, if down { 0.80 } else { 0.34 })
        } else {
            mix(bed, WHITE, 0.16)
        };
        c.rounded(item, 5, fill, Some(border));
        if down && item.w > 17 {
            let w = (item.w - 10) * i32::from(live.sample.distance.min(reading.max_travel))
                / i32::from(reading.max_travel);
            if w > 0 {
                c.rounded(rect(item.x + 5, item.y + item.h - 4, w, 2), 1, glow, None);
            }
        }
        let label = mapping::boards::ae_cap_label(key, true);
        let value = if show_travel {
            Some(if down {
                live.sample.distance
            } else {
                live.peak
            })
        } else if pos == reading.key {
            Some(draft.trigger())
        } else {
            editor
                .triggers
                .iter()
                .find_map(|(key, value)| (*key == pos).then_some(*value))
        };
        let compact = item.w < 29;
        let value = value.filter(|_| item.h >= 26 && (!compact || show_travel));
        let cap_ink = if editable {
            WHITE
        } else {
            mix(bed, WHITE, 0.44)
        };
        if let Some(value) = value {
            let value = if compact {
                format!("{:.2}", f32::from(value) / 1000.0)
            } else {
                mm(value)
            };
            c.center(rect(item.x, item.y, item.w, item.h / 2), &label, 1, cap_ink);
            c.center(
                rect(item.x, item.y + item.h / 2 - 1, item.w, item.h / 2 - 1),
                &value,
                usize::from(show_travel && !compact),
                if show_travel {
                    glow
                } else if is_selected {
                    selection
                } else {
                    mix(bed, WHITE, 0.59)
                },
            );
        } else {
            c.center(item, &label, 0, if show_travel { glow } else { cap_ink });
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
    layout: &AeLayout,
    reading: Reading,
) {
    let p = c.look;
    let last = editor.live.last.and_then(|pos| {
        layout
            .keys
            .iter()
            .find(|key| Key(key.row, key.col) == pos)
            .map(|key| {
                (
                    mapping::boards::ae_cap_label(key, true),
                    editor.live.keys[pos.slot()],
                )
            })
    });
    let sample = last
        .as_ref()
        .filter(|_| editor.live.available)
        .map(|(_, key)| key.sample);
    let (label, distance, peak) = last.as_ref().map_or(
        ("等待实体按键".to_owned(), "—".to_owned(), "—".to_owned()),
        |(key, state)| {
            (
                format!("{key} · 最近按键"),
                sample.map_or_else(
                    || "—".to_owned(),
                    |sample| format!("{} mm", mm(sample.distance)),
                ),
                format!("{} mm", mm(state.peak)),
            )
        },
    );
    let accent = p.energy(100).0;
    let status = match (editor.live_paused, editor.live.available, sample) {
        (true, _, _) => "已暂停",
        (_, false, _) => "等待键盘",
        (_, _, Some(travel)) if travel.pressed == Some(true) => "已触发",
        (_, _, Some(travel)) if travel.active() => "按压中",
        (_, _, Some(_)) => "已松开",
        _ => "检测中",
    };
    let meter = rect(r.x + 13, r.y + 67, r.w - 26, 6);
    let bar_w = sample.map_or(0, |sample| {
        meter.w * i32::from(sample.distance.min(reading.max_travel)) / i32::from(reading.max_travel)
    });
    c.text(
        rect(r.x + 13, r.y + 2, r.w - 191, 24),
        &label,
        2,
        p.ink,
        false,
    );
    c.text(
        rect(r.x + 13, r.y + 29, r.w / 2, 32),
        &distance,
        3,
        p.ink,
        false,
    );
    c.text(
        rect(r.x + r.w / 2, r.y + 29, r.w / 2 - 13, 32),
        &format!("峰值  {peak}"),
        1,
        p.muted,
        true,
    );
    c.text(
        rect(r.x + r.w - 170, r.y + 3, 72, 24),
        status,
        1,
        if editor.live.available {
            accent
        } else {
            p.muted
        },
        true,
    );
    dashboard::chip(
        c,
        hits,
        rect(r.x + r.w - 84, r.y + 3, 71, 24),
        if editor.live_paused {
            "继续检测"
        } else {
            "暂停检测"
        },
        0,
        Action::AePerformance(Command::Live),
    );
    c.rounded(meter, 3, p.line, None);
    if bar_w > 0 {
        c.rounded(rect(meter.x, meter.y, bar_w, meter.h), 3, accent, None);
    }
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
    presets: [u16; 4],
) {
    let p = c.look;
    let (min, max) = reading.limits(field);
    let value = draft.value(field);
    let editing = editor.input.as_ref().filter(|input| input.field == field);
    let editing_value = editing.filter(|input| input.slot.is_none());
    let text = editing_value.map_or_else(|| mm(value), |input| input.value.clone());
    let input = rect(r.x + r.w - 85, r.y, 85, 27);
    c.text(rect(r.x, r.y, r.w - 92, 27), label, 2, p.ink, false);
    c.rounded(
        input,
        8,
        if editing_value.is_some() {
            p.tint
        } else {
            p.sheet
        },
        Some(if editing_value.is_some() {
            p.accent
        } else {
            p.line
        }),
    );
    let value_text = if editing_value.is_some() {
        format!("{text}│")
    } else {
        format!("{text} mm")
    };
    c.center(input, &value_text, 1, p.ink);
    let hit = rect(r.x, r.y + 29, r.w, 21);
    let bar = rect(hit.x + 7, hit.y + 8, hit.w - 14, 5);
    let position =
        |v: u16| bar.w * i32::from(v.clamp(min, max) - min) / i32::from(max - min).max(1);
    let distance = position(value);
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
    let selected = presets.iter().position(|&preset| preset == value);
    for (index, preset) in presets.into_iter().enumerate() {
        let x = bar.x + position(preset);
        let active = selected == Some(index);
        c.rounded(
            rect(x - 1, bar.y + 8, 2, if active { 5 } else { 3 }),
            1,
            if active { p.accent } else { p.line },
            None,
        );
    }
    c.text(rect(r.x, r.y + 49, r.w, 19), &mm(min), 0, p.muted, false);
    c.text(
        rect(r.x, r.y + 49, r.w, 19),
        &format!("{} mm", mm(max)),
        0,
        p.muted,
        true,
    );
    let mode = editor.preset_mode == Some(field);
    let edit = rect(r.x + (r.w - 93) / 2, r.y + 49, 93, 21);
    if enabled {
        hits.push((input, Action::AePerformance(Command::Edit(field))));
        hits.push((hit, Action::AeSlider(field, min, max)));
        dashboard::chip(
            c,
            hits,
            edit,
            if mode { "完成编辑" } else { "编辑预设" },
            if mode { 1 } else { 0 },
            Action::AePerformance(Command::PresetMode(field)),
        );
    }
    let span = r.w + 5;
    for (i, preset) in presets.into_iter().enumerate() {
        let left = r.x + span * i as i32 / 4;
        let right = r.x + span * (i + 1) as i32 / 4 - 5;
        let area = rect(left, r.y + 74, right - left, 29);
        let edited = editing.filter(|input| input.slot == Some(i));
        let label = edited.map_or_else(|| short_mm(preset), |input| format!("{}│", input.value));
        if enabled {
            dashboard::choice(
                c,
                hits,
                area,
                &label,
                if mode {
                    edited.is_some()
                } else {
                    selected == Some(i)
                },
                Action::AePerformance(Command::Preset(field, i)),
            );
        } else {
            c.center(area, &label, 0, p.muted);
        }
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
    let board_h = (board_w * 30 / 100).clamp(169, 265);
    let visual = rect(r.x, r.y, board_w, board_h + 149);
    pane(visual);
    c.text(
        rect(visual.x + 13, visual.y + 4, board_w - 191, 27),
        "实时键盘",
        3,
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
    c.text(
        rect(visual.x + 13, visual.y + 30, board_w - 26, 19),
        "亮色读数是实时行程，灰色读数是设定触发点（mm）",
        0,
        p.muted,
        false,
    );
    if unsafe { IsZoomed(app.main) } == 0 {
        dashboard::chip(
            c,
            hits,
            rect(visual.x + board_w - 80, visual.y + 6, 71, 25),
            if app.editor_restore.is_some() {
                "退出放大"
            } else {
                "放大编辑"
            },
            0,
            Action::ExpandEditor,
        );
    }
    let board = rect(visual.x + 9, visual.y + 53, board_w - 18, board_h);
    key_grid(c, hits, board, layout, editor, reading, draft, busy);
    live_meter(
        c,
        hits,
        rect(visual.x, board.y + board.h + 7, board_w, 82),
        editor,
        layout,
        reading,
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
    let panel_h = (102 + fields.len() as i32 * FIELD_HEIGHT + if rt { 38 } else { 0 })
        .max(if side { visual.h } else { 0 });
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
        &format!("按键调校  ·  {label}"),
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
            rect(panel_x + 13, y, panel_w - 26, FIELD_HEIGHT),
            editor,
            reading,
            draft,
            field,
            label,
            !busy,
            presets(&app.settings, reading, field),
        );
        y += FIELD_HEIGHT;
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
