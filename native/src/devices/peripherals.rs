use super::{hid, keymap, Controls, Device};
use std::collections::{BTreeMap, BTreeSet};

pub mod ae64;

const HARPE: u16 = 0x1b65;
const AZOTH: u16 = 0x1a85;

fn paired(data: &[u8], model: u16) -> bool {
    data.get(5..)
        .unwrap_or(&[])
        .chunks_exact(4)
        .map(|slot| u16::from_le_bytes([slot[0], slot[1]]))
        .take_while(|id| *id != 0)
        .any(|id| id == model)
}

fn pair(path: &str) -> Option<Vec<u8>> {
    let handle = hid::command(path).ok()?;
    hid::exchange(&handle, 64, &[1, 0xa0, 0], &[1, 0xa0, 0])
}

pub fn scan(ports: &[hid::Interface]) -> Vec<Device> {
    let mut groups = BTreeMap::<&str, Vec<&hid::Interface>>::new();
    for port in ports {
        groups.entry(&port.group).or_default().push(port);
    }
    let mut devices = Vec::new();
    let mut seen_serials = BTreeMap::new();
    let mut repeats = BTreeSet::new();
    for group in groups.values() {
        if let Some(port) = group
            .iter()
            .find(|d| matches!(d.model.as_str(), "0B05:1ACE" | "0B05:1ACF") && d.page == 0xff02)
        {
            if let Some(serial) = hid::serial(&port.path) {
                if seen_serials.values().any(|previous| *previous == serial) {
                    repeats.insert(serial.clone());
                }
                seen_serials.insert(port.group.as_str(), serial);
            }
        }
    }
    for (id, ports) in groups {
        let model = ports[0].model.as_str();
        if matches!(model, "0B05:1ACE" | "0B05:1ACF") {
            let Some(pairing) = ports
                .iter()
                .find(|d| d.page == 0xff02 && d.input == 64 && d.output == 64)
            else {
                continue;
            };
            let Some(info) = pair(&pairing.path) else {
                continue;
            };
            let serial = seen_serials.get(id).filter(|s| !repeats.contains(*s));
            for (pid, model_id, kind, name, page) in [
                (HARPE, "0B05:1B65", "鼠标", "ROG 龙鳞 Ace Mini", 0xff01),
                (AZOTH, "0B05:1A83", "键盘", "ROG Azoth 夜魔", 0xff00),
            ] {
                if !paired(&info, pid) {
                    continue;
                }
                let slot = format!("{id}/{kind}");
                let stable = serial
                    .map(|s| format!("ROG OMNI/{s}/{model_id}"))
                    .unwrap_or_else(|| slot.clone());
                let mut device = Device::new(stable, name, kind, "2.4G");
                device.aliases.push(slot);
                if let Some(port) = ports
                    .iter()
                    .find(|p| p.page == page && p.input == 64 && p.output == 64)
                {
                    if kind == "鼠标" {
                        device.controls = Controls::Mouse {
                            pairing: pairing.path.clone(),
                            path: port.path.clone(),
                        };
                    } else {
                        device.controls = Controls::RogKeyboard {
                            path: port.path.clone(),
                            report: 2,
                            size: 64,
                            pairing: Some(pairing.path.clone()),
                            product: pid,
                        };
                    }
                    let request = if kind == "鼠标" {
                        [3, 0x12, 7]
                    } else {
                        [2, 0x12, 1]
                    };
                    if let Some(frame) = hid::command(&port.path)
                        .ok()
                        .and_then(|h| hid::exchange(&h, 64, &request, &request))
                    {
                        let (level, charge) = if kind == "鼠标" { (5, 10) } else { (6, 9) };
                        if frame.len() > charge
                            && frame[level] <= 100
                            && (frame[level] > 0 || frame[charge] != 0)
                        {
                            device.battery = Some(frame[level]);
                            device.charging = frame[charge] != 0;
                        }
                    }
                }
                devices.push(device);
            }
        } else if matches!(model, "0B05:1A83" | "0B05:1A85" | "0B05:1C24" | "0B05:1C25") {
            let wired = matches!(model, "0B05:1A83" | "0B05:1C24");
            let product = if matches!(model, "0B05:1A83" | "0B05:1A85") {
                0x1a85
            } else {
                0x1c25
            };
            let name = if product == 0x1a85 {
                "ROG Azoth 夜魔"
            } else {
                "ROG Azoth X"
            };
            let mut d = Device::new(
                format!("{id}/键盘"),
                name,
                "键盘",
                if wired { "USB" } else { "2.4G" },
            );
            if let Some(port) = ports.iter().find(|p| {
                p.page == 0xff00
                    && p.usage == 1
                    && p.input == p.output
                    && matches!(p.input, 64 | 65)
            }) {
                let report = if port.input == 65 { 0 } else { 2 };
                d.controls = Controls::RogKeyboard {
                    path: port.path.clone(),
                    report,
                    size: port.input.into(),
                    pairing: None,
                    product,
                };
                let packet = [report, 0x12, 1];
                if let Some(reply) = hid::command(&port.path)
                    .ok()
                    .and_then(|h| hid::exchange(&h, port.input.into(), &packet, &packet))
                {
                    if let (Some(&level), Some(&charge)) = (reply.get(6), reply.get(9)) {
                        d.battery = (level <= 100 && (level > 0 || charge != 0)).then_some(level);
                        d.charging = charge == 1;
                    }
                }
            }
            devices.push(d);
        } else if model.starts_with("373E:") {
            let radio = matches!(model, "373E:0033" | "373E:0084");
            let name = if matches!(model, "373E:0032" | "373E:0033") {
                "LunaFury LUNA33"
            } else {
                "LunaFury TYPE33"
            };
            let mut device = Device::new(
                format!("{id}/鼠标"),
                name,
                "鼠标",
                if radio { "2.4G" } else { "USB" },
            );
            if let Some((value, charging)) = ports
                .iter()
                .filter(|p| p.page >= 0xff00 && p.feature == 65)
                .find_map(|p| hid::luna(&p.path, radio))
            {
                device.battery = Some(value);
                device.charging = charging;
            }
            devices.push(device);
        } else if model == "1CA6:300A" {
            if let Some(port) = ports.iter().find(|p| {
                p.page >= 0xff00
                    && p.input == 65
                    && p.output == 65
                    && p.path.to_ascii_lowercase().contains("&mi_02")
            }) {
                let mut device =
                    Device::new(format!("{id}/键盘"), "Everglide AE64 Pro", "键盘", "USB");
                device.controls = Controls::Keyboard {
                    path: port.path.clone(),
                };
                devices.push(device);
            }
        } else if let Some((name, kind, level)) = ports.iter().find_map(|p| p.standard.as_ref()) {
            let mut device = Device::new(format!("{id}/{kind}"), name.clone(), kind, "USB");
            device.battery = Some(*level);
            devices.push(device);
        } else if let Some(port) = ports
            .iter()
            .find(|p| p.model == "3537:100F" && p.page == 0xff7a && p.input == 65 && p.output == 65)
        {
            let mut device =
                Device::new(format!("{id}/手柄"), "GameSir Nova 2 Lite", "手柄", "USB");
            if let Some(response) = hid::command(&port.path)
                .ok()
                .and_then(|h| hid::exchange(&h, 65, &[0, 1, 1], &[0, 1]))
            {
                match response.get(19).copied() {
                    Some(n @ 0..=100) => device.battery = Some(n),
                    Some(255) => device.charging = true,
                    _ => {}
                }
            }
            devices.push(device);
        } else if let Some((_, (name, kind))) = ports
            .iter()
            .filter_map(|port| port.input_device.as_ref().map(|input| (&port.path, input)))
            .min_by_key(|(path, (name, kind))| {
                let lower = name.to_ascii_lowercase();
                let explicit = if *kind == "鼠标" {
                    lower.contains("mouse") || lower.contains("鼠标")
                } else {
                    lower.contains("keyboard") || lower.contains("键盘")
                };
                let generic = name.starts_with("USB ") && name.ends_with(model);
                let path = path.to_ascii_lowercase();
                let index = |prefix| {
                    path.split_once(prefix)
                        .and_then(|(_, value)| value.get(..2))
                        .and_then(|value| u8::from_str_radix(value, 16).ok())
                        .unwrap_or(0)
                };
                (!explicit || generic, generic, index("&mi_"), index("&col"))
            })
        {
            // A single USB peripheral may expose both input usages for its macro keys.
            devices.push(Device::new(format!("{id}/{kind}"), name, kind, "USB"));
        }
    }
    devices
}

#[cfg(test)]
mod recognition_tests {
    use super::*;

    #[test]
    fn generic_usb_uses_the_primary_input_and_keeps_physical_devices_separate() {
        let port = |group: &str, name: &str, kind, interface: u8| hid::Interface {
            path: format!("usb&mi_{interface:02x}"),
            group: group.into(),
            model: "1234:5678".into(),
            page: 1,
            usage: if kind == "鼠标" { 2 } else { 6 },
            input_device: Some((name.into(), kind)),
            input: 8,
            output: 0,
            feature: 0,
            standard: None,
        };
        let devices = scan(&[
            port("pointer", "Input Model A", "键盘", 1),
            port("pointer", "Input Model A", "鼠标", 0),
            port("keyboard", "Input Model B Keyboard", "鼠标", 0),
            port("keyboard", "Input Model B Keyboard", "键盘", 1),
        ]);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].id, "keyboard/键盘");
        assert_eq!(devices[1].id, "pointer/鼠标");
        assert!(devices
            .iter()
            .all(|device| device.battery.is_none() && matches!(device.controls, Controls::None)));
    }
}

#[derive(Clone, Debug)]
pub struct Dpi {
    pub stage: usize,
    pub levels: Vec<(u32, u32)>,
    pub colors: Vec<(u8, u8, u8)>,
    pub rate: Option<usize>,
    pub snapping: Option<bool>,
    pub angle: Option<i16>,
    pub buttons: Option<[u16; 8]>,
}

pub const RATES: [u16; 4] = [125, 250, 500, 1000];

#[derive(Clone, Copy, Debug)]
pub enum MouseChange {
    Stage(usize),
    Level(usize, u32),
    Rate(usize),
    Snapping(bool),
    Angle(i16),
    Bind(usize, u16),
}

fn mouse_buttons(handle: &hid::Handle) -> Option<[u16; 8]> {
    let query = [3, 0x12, 5, 0];
    let bytes = hid::exchange(handle, 64, &query, &query)?;
    let data = bytes.get(5..21)?;
    let bindings = std::array::from_fn(|i| u16::from_le_bytes([data[2 * i], data[2 * i + 1]]));
    (bindings[0] == keymap::MOUSE_BUTTONS[0].0).then_some(bindings)
}

pub const ROG_EFFECT_SPEEDS: [[u8; 3]; 10] = [
    [255, 255, 255],
    [42, 30, 15],
    [62, 31, 18],
    [22, 15, 8],
    [85, 62, 35],
    [120, 100, 80],
    [25, 15, 10],
    [20, 15, 12],
    [12, 10, 7],
    [27, 20, 14],
];

#[derive(Clone, Copy, Debug)]
pub enum RogChange {
    Preview(u8),
    Effect {
        mode: u8,
        color: Option<[u8; 3]>,
        brightness: u8,
        speed: u8,
    },
    Debounce {
        ms: u8,
        profile: u8,
    },
    Bind {
        source: u8,
        target: u16,
        profile: u8,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct RogEffect {
    pub mode: u8,
    pub color: [u8; 3],
    pub brightness: u8,
    pub speed: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct RogState {
    pub profile: u8,
    pub mode: u8,
    pub effect: Option<RogEffect>,
}

pub fn rog_keyboard(device: &Controls, change: Option<RogChange>) -> Result<RogState, String> {
    let Controls::RogKeyboard {
        path,
        report,
        size,
        pairing,
        product,
    } = device
    else {
        return Err("无法识别要设置的键盘。".into());
    };
    if let Some(path) = pairing {
        if !pair(path).is_some_and(|response| paired(&response, *product)) {
            return Err("键盘配对已改变，请刷新设备。".into());
        }
    }
    let handle = hid::command(path).map_err(|_| "键盘暂时无法访问，请重新连接。")?;
    let exchange = |payload: &[u8], header: usize| {
        let command = std::iter::once(*report)
            .chain(payload.iter().copied())
            .collect::<Vec<_>>();
        hid::exchange(&handle, *size, &command, &command[..header])
    };
    let inspect = || {
        let response = exchange(&[0x12, 0x00], 3)?;
        let profile = *response.get(11)?;
        let mode = *response.get(10)?;
        (profile > 0 && profile <= 6).then_some(RogState {
            profile,
            mode,
            effect: None,
        })
    };
    let read_preset = |mode: u8| {
        let lengths: &[usize] = match mode {
            4 | 5 => &[14, 16, 7],
            7 => &[14, 12],
            0..=9 => &[14],
            _ => return None,
        };
        lengths
            .iter()
            .enumerate()
            .map(|(index, &len)| {
                let tag = (lengths.len() - index - 1) as u8;
                exchange(&[0x25, 0x0e, mode, tag], 5)?
                    .get(5..5 + len)
                    .map(<[u8]>::to_vec)
            })
            .collect::<Option<Vec<_>>>()
    };
    let describe = |mode: u8, payload: &[u8]| {
        (payload[1] <= 100).then(|| RogEffect {
            mode,
            speed: payload[0],
            brightness: payload[1],
            color: if matches!(mode, 4 | 5) {
                [payload[7], payload[8], payload[9]]
            } else {
                [payload[5], payload[6], payload[7]]
            },
        })
    };
    let mut original = inspect().ok_or("未读到夜魔的板载配置，请唤醒键盘。")?;
    if change.is_none() || matches!(change, Some(RogChange::Preview(_))) {
        let requested = match change {
            Some(RogChange::Preview(mode)) => mode,
            _ => original.mode,
        };
        if *product == AZOTH {
            original.effect =
                read_preset(requested).and_then(|preset| describe(requested, &preset[0]));
        }
        if matches!(change, Some(RogChange::Preview(_))) && original.effect.is_none() {
            return Err("夜魔未返回所选灯效。".into());
        }
        return Ok(original);
    }
    let change = change.unwrap();
    let write_preset = |mode, preset: &[Vec<u8>]| {
        preset.iter().enumerate().all(|(index, data)| {
            let tag = (preset.len() - index - 1) as u8;
            let mut payload = vec![0x51, 0x2c, mode, tag];
            payload.extend_from_slice(data);
            exchange(&payload, 3).is_some()
        })
    };
    let mut verified = None;
    match change {
        RogChange::Effect {
            mode,
            color,
            brightness,
            speed,
        } if *product == AZOTH && mode < 10 && brightness <= 100 => {
            let previous = read_preset(mode).ok_or("未读到所选的灯效，无法安全应用。")?;
            let mut payload = previous.clone();
            payload[0][0] = speed;
            payload[0][1] = brightness;
            if let Some(color) = color.filter(|_| !matches!(mode, 2 | 4 | 5 | 7)) {
                payload[0][2] &= !1;
                payload[0][5..8].copy_from_slice(&color);
            }
            let active_before = if original.mode == mode {
                None
            } else {
                read_preset(original.mode)
            };
            let restore = || {
                if !inspect().is_some_and(|profile| profile.profile == original.profile) {
                    return;
                }
                write_preset(mode, &previous);
                if let Some(active) = &active_before {
                    write_preset(original.mode, active);
                }
            };
            if !write_preset(mode, &payload) {
                restore();
                return Err("键盘未确认这次灯效。".into());
            }
            let current = read_preset(mode).and_then(|preset| describe(mode, &preset[0]));
            if !current.is_some_and(|effect| {
                effect.brightness == brightness
                    && effect.speed == speed
                    && color
                        .filter(|_| !matches!(mode, 2 | 4 | 5 | 7))
                        .is_none_or(|rgb| effect.color == rgb)
            }) {
                restore();
                return Err("灯效参数读回不一致，已尝试恢复原参数。".into());
            }
            verified = current;
        }
        RogChange::Debounce { ms, profile }
            if *product == AZOTH
                && profile == original.profile
                && matches!(ms, 15 | 20 | 25 | 30 | 35 | 40) =>
        {
            exchange(&[0x6c, 0, 0, 0, ms], 3).ok_or("键盘未确认去抖档位。")?;
        }
        RogChange::Bind {
            source,
            target,
            profile,
        } if *product == AZOTH
            && profile == original.profile
            && source != 0
            && keymap::keyboard_keys().any(|key| key.rog == source)
            && keymap::binding_name(true, target).is_some() =>
        {
            let [low, high] = target.to_le_bytes();
            exchange(&[0x51, 0x20, source, 0, low, high], 3).ok_or("键盘未确认映射。")?;
        }
        RogChange::Bind { profile, .. } | RogChange::Debounce { profile, .. }
            if profile != original.profile =>
        {
            return Err("键盘的板载配置已改变，请刷新后再应用。".into());
        }
        _ => return Err("此键盘当前没有这项板载写入。".into()),
    }
    let mut state = inspect().ok_or("键盘没有返回板载状态。")?;
    if state.profile != original.profile {
        return Err("键盘的板载配置已切换，请重新读取。".into());
    }
    if let Some(preset) = verified {
        if state.mode != preset.mode {
            return Err("键盘未切换到所选灯效。".into());
        }
        state.effect = Some(preset);
    } else if *product == AZOTH {
        state.effect = read_preset(state.mode).and_then(|preset| describe(state.mode, &preset[0]));
    }
    exchange(&[0x50, 0x55], 3).ok_or("键盘未确认板载保存。")?;
    Ok(state)
}

fn mouse_status(handle: &hid::Handle) -> Option<Dpi> {
    let profile = hid::exchange(handle, 64, &[3, 0x12, 0, 0], &[3, 0x12, 0, 0])?;
    let axis = hid::exchange(handle, 64, &[3, 0x12, 4, 2], &[3, 0x12, 4, 2])?;
    let count = match *profile.get(19)? {
        0 => 4,
        n @ 1..=4 => usize::from(n),
        _ => return None,
    };
    let stage = usize::from(*profile.get(12)?).checked_sub(1)?;
    if stage >= count {
        return None;
    }
    let mut levels = Vec::new();
    for chunk in axis.get(5..5 + count * 4)?.chunks_exact(4) {
        let [a, b, c, d] = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let x = (u32::from(u16::from_le_bytes([a, b])) + 1) * 50;
        let y = (u32::from(u16::from_le_bytes([c, d])) + 1) * 50;
        if !(100..=42000).contains(&x) || !(100..=42000).contains(&y) {
            return None;
        }
        levels.push((x, y));
    }
    let base = hid::exchange(handle, 64, &[3, 0x12, 4, 0], &[3, 0x12, 4, 0]);
    let rate = base
        .as_ref()
        .and_then(|b| b.get(13))
        .map(|v| usize::from(v & 7))
        .filter(|v| *v < RATES.len());
    let snapping = base
        .as_ref()
        .and_then(|b| b.get(17))
        .filter(|b| **b <= 1)
        .map(|b| *b == 1);
    let angle = base
        .as_ref()
        .and_then(|b| b.get(19..21))
        .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]))
        .filter(|angle| (-20..=20).contains(angle) && angle % 5 == 0);
    let colors = hid::exchange(handle, 64, &[3, 0x12, 4, 3], &[3, 0x12, 4, 3])
        .and_then(|b| {
            b.get(5..5 + count * 3).map(|payload| {
                payload
                    .chunks_exact(3)
                    .map(|rgb| (rgb[0], rgb[1], rgb[2]))
                    .collect()
            })
        })
        .unwrap_or_default();
    Some(Dpi {
        stage,
        levels,
        colors,
        rate,
        snapping,
        angle,
        buttons: mouse_buttons(handle),
    })
}

pub fn mouse(pairing: &str, path: &str, change: Option<MouseChange>) -> Result<Dpi, String> {
    if !pair(pairing).is_some_and(|reply| paired(&reply, HARPE)) {
        return Err("鼠标配对已变化，请刷新设备。".into());
    }
    let handle = hid::command(path).map_err(|_| "无法打开鼠标，请重新连接。")?;
    let state = mouse_status(&handle).ok_or("没有读到板载性能设置，请唤醒鼠标。")?;
    let Some(change) = change else {
        return Ok(state);
    };

    let command = match change {
        MouseChange::Stage(n) if n == state.stage => return Ok(state),
        MouseChange::Stage(n) if n < state.levels.len() => vec![3, 0x51, 0x31, 9, 0, (n + 1) as u8],
        MouseChange::Level(n, value) if state.levels.get(n) == Some(&(value, value)) => {
            return Ok(state)
        }
        MouseChange::Level(n, value)
            if state.levels.get(n).is_some_and(|(x, y)| x == y)
                && (100..=42000).contains(&value)
                && value % 50 == 0 =>
        {
            let &(r, g, b) = state.colors.get(n).ok_or("没有读到原来的档位指示色。")?;
            let value = ((value / 50 - 1) as u16).to_le_bytes();
            vec![3, 0x51, 0x31, n as u8, 0, value[0], value[1], r, g, b]
        }
        MouseChange::Rate(n) if state.rate == Some(n) => return Ok(state),
        MouseChange::Rate(n) if state.rate.is_some() && n < RATES.len() => {
            vec![3, 0x51, 0x31, 4, 0, n as u8]
        }
        MouseChange::Snapping(value) if state.snapping == Some(value) => return Ok(state),
        MouseChange::Snapping(value) if state.snapping.is_some() => {
            vec![3, 0x51, 0x31, 6, 0, u8::from(value)]
        }
        MouseChange::Angle(value) if state.angle == Some(value) => return Ok(state),
        MouseChange::Angle(value)
            if state.angle.is_some() && (-20..=20).contains(&value) && value % 5 == 0 =>
        {
            let [low, high] = value.to_le_bytes();
            vec![3, 0x51, 0x31, 0x0b, 0, low, high]
        }
        MouseChange::Bind(slot, value)
            if state.buttons.and_then(|current| current.get(slot).copied()) == Some(value) =>
        {
            return Ok(state)
        }
        MouseChange::Bind(slot, value)
            if state.buttons.is_some()
                && (1..keymap::MOUSE_BUTTONS.len()).contains(&slot)
                && keymap::binding_name(false, value).is_some() =>
        {
            let [from0, from1] = keymap::MOUSE_BUTTONS[slot].0.to_le_bytes();
            let [to0, to1] = value.to_le_bytes();
            vec![3, 0x51, 0x21, 0, 0, from0, from1, to0, to1]
        }
        _ => return Err("当前设备没有报告该项设置。".into()),
    };
    let _ = hid::exchange(&handle, 64, &command, &command[..5]);
    let numeric = matches!(change, MouseChange::Level(..) | MouseChange::Bind(..));
    if numeric {
        hid::exchange(&handle, 64, &[3, 0x50, 3], &[3, 0x50, 3]).ok_or("鼠标未确认板载保存。")?;
    }
    let after = mouse_status(&handle).ok_or("鼠标没有返回新设置。")?;
    let confirmed = match change {
        MouseChange::Stage(n) => after.stage == n,
        MouseChange::Level(n, value) => {
            after.levels.get(n) == Some(&(value, value))
                && after.colors.get(n) == state.colors.get(n)
        }
        MouseChange::Rate(n) => after.rate == Some(n),
        MouseChange::Snapping(n) => after.snapping == Some(n),
        MouseChange::Angle(n) => after.angle == Some(n),
        MouseChange::Bind(slot, value) => {
            after.buttons.and_then(|n| n.get(slot).copied()) == Some(value)
        }
    };
    if !confirmed {
        if let MouseChange::Level(n, _) = change {
            if let Some((x, y)) = after.levels.get(n) {
                return Err(format!("鼠标读回 X {x} / Y {y} DPI，写入未确认。"));
            }
        }
        return Err("读回的设置与所选值不一致。".into());
    }
    if !numeric {
        hid::exchange(&handle, 64, &[3, 0x50, 3], &[3, 0x50, 3])
            .ok_or("设备已切换，但未确认板载保存。")?;
    }
    Ok(after)
}

#[derive(Clone, Debug)]
pub struct LightZone {
    pub selected: usize,
    pub colors: Vec<(u8, u8, u8)>,
    pub zones: u8,
    pub mode: u8,
    pub brightness: u8,
    pub speed: u8,
}

#[derive(Clone, Debug)]
pub struct Lights {
    pub keys: LightZone,
    pub decoration: Option<LightZone>,
}

impl std::ops::Deref for Lights {
    type Target = LightZone;

    fn deref(&self) -> &LightZone {
        &self.keys
    }
}

pub fn keyboard(path: &str, selection: Option<usize>) -> Result<Lights, String> {
    keyboard_change(path, selection.map(LightChange::Select))
}

#[derive(Clone, Copy, Debug)]
pub enum LightChange {
    Select(usize),
    Color(usize, [u8; 3]),
    Brightness(u8),
    Speed(u8),
    Zone(u8, bool),
    Effect(u8),
}

pub fn keyboard_change(path: &str, change: Option<LightChange>) -> Result<Lights, String> {
    keyboard_area_change(path, 0, change)
}

fn ae64_handle(path: &str) -> Result<hid::Handle, String> {
    ae64_board(path).map(|(handle, _)| handle)
}

fn ae64_board(path: &str) -> Result<(hid::Handle, [u8; 4]), String> {
    let handle = hid::command(path).map_err(|_| "无法打开键盘，请重新连接。")?;
    let info =
        hid::exchange(&handle, 65, &[0, 1, 2], &[0, 1, 2]).ok_or("没有读到 AE64 Pro 板卡信息。")?;
    if info.get(5..9) != Some(&[0, 0x30, 0, 0x0a]) {
        return Err("键盘板卡不在此协议的适配范围。".into());
    }
    Ok((handle, info[9..13].try_into().unwrap()))
}

pub fn keyboard_area_change(
    path: &str,
    area: u8,
    change: Option<LightChange>,
) -> Result<Lights, String> {
    let handle = ae64_handle(path)?;
    let run = |cmd: &[u8], echo: usize| hid::exchange(&handle, 65, cmd, &cmd[..echo]);
    let has_decoration = run(&[0, 2, 8, 0], 4).is_some_and(|reply| {
        reply
            .get(4)
            .and_then(|n| reply.get(5..5 + 4 * usize::from((*n).min(6))))
            .is_some_and(|entries| {
                entries
                    .chunks_exact(4)
                    .any(|entry| entry[0] == 1 && entry[1] == 5)
            })
    });
    if area > 1 || (area == 1 && !has_decoration) {
        return Err("键盘未报告装饰灯 1。".into());
    }
    let keys = read_light_zone(&run, 0, if area == 0 { change } else { None })?;
    let decoration = if has_decoration {
        let read = read_light_zone(&run, 1, if area == 1 { change } else { None });
        if area == 1 {
            Some(read?)
        } else {
            read.ok()
        }
    } else {
        None
    };
    Ok(Lights { keys, decoration })
}

fn read_light_zone(
    run: &impl Fn(&[u8], usize) -> Option<Vec<u8>>,
    area: u8,
    change: Option<LightChange>,
) -> Result<LightZone, String> {
    let config = run(&[0, 5, 1, area, 0], 5)
        .filter(|b| b.len() >= 11 && b[5] <= if area == 0 { 3 } else { 1 } && b[10] <= 7)
        .ok_or(if area == 0 {
            "未读到主键区灯光。"
        } else {
            "未读到装饰灯 1。"
        })?;
    let palette = run(&[0, 5, 1, area, 1], 5)
        .filter(|b| b.len() >= 37)
        .ok_or("未读到键盘配色盘。")?;
    let mut state = config[5..11].to_vec();
    let mut colors = palette[5..37].to_vec();
    match change {
        Some(LightChange::Select(n)) if n < 8 => state[5] = n as u8,
        Some(LightChange::Color(n, [r, g, b])) if (1..8).contains(&n) => {
            colors[n * 4..n * 4 + 3].copy_from_slice(&[b, g, r]);
            state[5] = n as u8;
        }
        Some(LightChange::Brightness(n)) if n <= 100 => state[2] = n,
        Some(LightChange::Speed(n)) if n <= 100 => state[3] = n,
        Some(LightChange::Zone(zone, on)) if zone == 1 || (zone == 2 && area == 0) => {
            state[0] = if on {
                state[0] | zone
            } else {
                state[0] & !zone
            };
        }
        Some(LightChange::Effect(mode)) if mode < if area == 0 { 20 } else { 5 } => state[1] = mode,
        Some(_) => return Err("键盘灯光设置超出可用范围。".into()),
        None => {}
    }
    let palette_changed = colors != palette[5..37];
    let state_changed = state != config[5..11];
    if palette_changed {
        // The driver writes the full BGR palette. Keep the fourth byte of each slot.
        let mut packet = vec![0, 5, 2, area, 1];
        packet.extend_from_slice(&colors);
        let _ = run(&packet, 5);
        let read = run(&[0, 5, 1, area, 1], 5);
        if read.as_ref().and_then(|b| b.get(5..37)) != Some(colors.as_slice()) {
            packet[5..].copy_from_slice(&palette[5..37]);
            let _ = run(&packet, 5);
            return Err("键盘没有确认自定义配色。".into());
        }
    }
    if state_changed {
        let mut packet = vec![0, 5, 2, area, 0];
        packet.extend_from_slice(&state);
        let _ = run(&packet, 5);
        let read = run(&[0, 5, 1, area, 0], 5);
        if read.as_ref().and_then(|b| b.get(5..11)) != Some(state.as_slice()) {
            packet[5..].copy_from_slice(&config[5..11]);
            let _ = run(&packet, 5);
            if palette_changed {
                let mut original = vec![0, 5, 2, area, 1];
                original.extend_from_slice(&palette[5..37]);
                let _ = run(&original, 5);
            }
            return Err("读回的灯光设置与所选值不一致。".into());
        }
    }
    if palette_changed || state_changed {
        run(&[0, 2, 2, 3], 3).ok_or("灯效已更新，但未确认板载保存。")?;
    }
    let colors = colors.chunks_exact(4).map(|p| (p[2], p[1], p[0])).collect();
    Ok(LightZone {
        selected: usize::from(state[5]),
        colors,
        zones: state[0],
        mode: state[1],
        brightness: state[2],
        speed: state[3],
    })
}

#[derive(Clone, Debug)]
pub struct AeKey {
    pub row: u8,
    pub col: u8,
    pub x: u8,
    pub y: u8,
    pub width: u8,
    pub base: u16,
    pub current: u16,
    pub default: u16,
}

#[derive(Clone, Debug)]
pub struct AeLayout {
    pub layer: u8,
    pub keys: Vec<AeKey>,
}

#[derive(Clone, Copy, Debug)]
pub enum AeMapping {
    Read(u8),
    Bind {
        layer: u8,
        row: u8,
        col: u8,
        target: u16,
    },
}

const AE_ROWS: u8 = 6;
const AE_COLS: usize = 21;

pub fn ae64_mapping(path: &str, action: AeMapping) -> Result<AeLayout, String> {
    ae64_layout(&ae64_handle(path)?, action)
}

fn ae64_layout(handle: &hid::Handle, action: AeMapping) -> Result<AeLayout, String> {
    let layer = match action {
        AeMapping::Read(layer) | AeMapping::Bind { layer, .. } => layer,
    };
    if layer > 3 {
        return Err("AE64 按键层无效。".into());
    }
    let run = |cmd: &[u8], echo: usize| hid::exchange(handle, 65, cmd, &cmd[..echo]);
    let read_rows = |mode: u8, layer: u8, row: u8| {
        run(&[0, 3, mode, layer, row], 5)
            .filter(|reply| reply.len() >= 5 + 2 * AE_COLS)
            .map(|reply| {
                std::array::from_fn::<_, AE_COLS, _>(|col| {
                    u16::from_le_bytes([reply[5 + 2 * col], reply[6 + 2 * col]])
                })
            })
    };
    let system = run(&[0, 2, 4, 1], 4)
        .and_then(|reply| reply.get(4).copied())
        .filter(|n| *n <= 1)
        .unwrap_or(0);
    let mut keys = Vec::new();
    for row in 0..AE_ROWS {
        let physical = read_rows(6, system << 4, row).ok_or("无法读取 AE64 实体键位。")?;
        let defaults = if layer == 0 {
            physical
        } else {
            read_rows(6, (system << 4) | layer, row).ok_or("无法读取 AE64 默认映射。")?
        };
        let values = read_rows(1, layer, row).ok_or("无法读取 AE64 当前按键层。")?;
        let geometry = run(&[0, 3, 5, row], 4)
            .filter(|reply| reply.len() >= 4 + 2 * AE_COLS)
            .ok_or("无法读取 AE64 键帽布局。")?;
        for col in 0..AE_COLS {
            let code = physical[col];
            if code == 0 {
                continue;
            }
            let style = u16::from_le_bytes([geometry[4 + col * 2], geometry[5 + col * 2]]);
            let width = style as u8 & 15;
            if width == 0 || width >= 12 {
                continue;
            }
            keys.push(AeKey {
                row,
                col: col as u8,
                x: ((style >> 4) & 127) as u8,
                y: (style >> 11) as u8,
                width,
                base: code,
                current: values[col],
                default: defaults[col],
            });
        }
    }
    if keys.is_empty() {
        return Err("AE64 未返回有效键帽。".into());
    }
    keys.sort_by_key(|key| (key.y, key.x));
    let edge = keys.iter().map(|key| key.x).max().unwrap_or(0) + 4;
    for i in 0..keys.len() {
        let key = &keys[i];
        let right = keys
            .get(i + 1)
            .filter(|next| next.y == key.y)
            .map_or(edge, |next| next.x);
        keys[i].width = right.saturating_sub(key.x).clamp(4, 26);
    }
    if let AeMapping::Bind {
        row, col, target, ..
    } = action
    {
        let key = keys
            .iter_mut()
            .find(|key| key.row == row && key.col == col)
            .ok_or("AE64 实体键位不存在。")?;
        let current = || {
            let reply = run(&[0, 3, 3, layer, row, col], 6)?;
            Some(u16::from_le_bytes(reply.get(6..8)?.try_into().ok()?))
        };
        let old = current().ok_or("AE64 未返回原映射。")?;
        if key.base >= 0xf100
            || key.current >= 0xf100
            || old >= 0xf100
            || (target != key.default
                && keymap::keyboard(target as u8).is_none_or(|k| u16::from(k.hid) != target))
        {
            return Err("此键位保留给 Fn 或高级功能。".into());
        }
        if old != target {
            let write = |value: u16| {
                let [low, high] = value.to_le_bytes();
                let packet = [0, 3, 4, layer, row, col, low, high];
                let _ = run(&packet, 6);
                current() == Some(value)
            };
            if !write(target) {
                write(old);
                return Err("AE64 按键读回不一致，已尝试恢复原映射。".into());
            }
            run(&[0, 2, 2, 3], 3).ok_or("按键已更新，但未确认板载保存。")?;
        }
        key.current = target;
    }
    Ok(AeLayout { layer, keys })
}
