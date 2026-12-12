use super::{ae64_board, ae64_layout, hid, AeLayout, AeMapping, AE_COLS, AE_ROWS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key(pub u8, pub u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Actuation,
    FirstTouch,
    Press,
    Release,
    TopDeadZone,
    BottomDeadZone,
}

impl Field {
    fn offset(self) -> usize {
        match self {
            Self::Actuation => 1,
            Self::FirstTouch => 5,
            Self::Press => 7,
            Self::Release => 9,
            Self::TopDeadZone => 11,
            Self::BottomDeadZone => 13,
        }
    }
}

// The firmware uses thousandths of a millimeter. Keep other board data byte-for-byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Values([u8; 23]);

impl Values {
    pub fn mode(self) -> u8 {
        self.0[0]
    }
    pub fn trigger(self) -> u16 {
        self.value(if self.mode() == 0 {
            Field::Actuation
        } else {
            Field::FirstTouch
        })
    }
    pub fn value(self, field: Field) -> u16 {
        let at = field.offset();
        u16::from_le_bytes([self.0[at], self.0[at + 1]])
    }
    pub fn set(&mut self, field: Field, value: u16) {
        let at = field.offset();
        self.0[at..at + 2].copy_from_slice(&value.to_le_bytes());
        if field == Field::Actuation {
            // AE64 Pro uses the same normal threshold for pressing and releasing.
            self.0[3..5].copy_from_slice(&value.to_le_bytes());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub key: Key,
    pub profile: u8,
    pub values: Values,
    pub max_travel: u16,
    pub min_rt: u16,
    pub continuous_rt: bool,
}

impl Reading {
    pub fn limits(self, field: Field) -> (u16, u16) {
        match field {
            Field::Actuation => (1, self.max_travel),
            Field::TopDeadZone | Field::BottomDeadZone => (0, 1000),
            _ => (self.min_rt, self.max_travel),
        }
    }

    pub fn with_mode(self, mut values: Values, mode: u8) -> Values {
        values.0[0] = mode;
        if mode != 0 {
            for (field, fallback) in [
                (Field::FirstTouch, values.value(Field::Actuation)),
                (Field::Press, 200),
                (Field::Release, 200),
            ] {
                let (min, max) = self.limits(field);
                if !(min..=max).contains(&values.value(field)) {
                    values.set(field, fallback.clamp(min, max));
                }
            }
        }
        values
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Operation {
    Open,
    Reload(Key),
    Read(Key),
    Apply { expected: Reading, values: Values },
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub layout: Option<AeLayout>,
    pub reading: Reading,
    pub triggers: Vec<(Key, u16)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Travel {
    pub distance: u16,
    pub pressed: Option<bool>,
}

impl Travel {
    pub fn active(self) -> bool {
        self.distance != 0 || self.pressed == Some(true)
    }
}

pub const KEY_SLOTS: usize = AE_ROWS as usize * AE_COLS;

impl Key {
    pub fn slot(self) -> usize {
        usize::from(self.0) * AE_COLS + usize::from(self.1)
    }
}

pub struct TravelFrame([Travel; KEY_SLOTS]);

impl TravelFrame {
    pub fn key(&self, key: Key) -> Travel {
        self.0[key.slot()]
    }
}

fn row_travel(reply: &[u8]) -> Option<[u16; AE_COLS]> {
    let mut values = [0; AE_COLS];
    for (value, pair) in values
        .iter_mut()
        .zip(reply.get(5..5 + 2 * AE_COLS)?.chunks_exact(2))
    {
        *value = u16::from_le_bytes([pair[0], pair[1]]);
    }
    Some(values)
}

pub fn travel(path: &str) -> Result<TravelFrame, String> {
    let unavailable = "暂时读不到键盘行程。";
    let handle = hid::command(path).map_err(|_| unavailable)?;
    let row_report = |row, kind| {
        let request = [0, 4, 3, kind, row];
        row_travel(&hid::exchange(&handle, 65, &request, &request)?)
    };
    let mut keys = [Travel::default(); KEY_SLOTS];
    for row in 0..AE_ROWS {
        let distance = row_report(row, 1).ok_or(unavailable)?;
        // An idle row does not require another HID transaction for its flags.
        let state = if distance.iter().any(|value| (1..=10000).contains(value)) {
            row_report(row, 3)
        } else {
            Some([0; AE_COLS])
        };
        for col in 0..AE_COLS {
            if distance[col] <= 10000 {
                keys[Key(row, col as u8).slot()] = Travel {
                    distance: distance[col],
                    pressed: state.and_then(|flags| match flags[col] {
                        // The driver treats the low nonzero states as actuated.
                        0 | 8 => Some(false),
                        1..=7 => Some(true),
                        _ => None,
                    }),
                };
            }
        }
    }
    Ok(TravelFrame(keys))
}

fn key_offset(key: Key) -> Option<usize> {
    (key.0 < AE_ROWS && usize::from(key.1) < AE_COLS).then_some(5 + usize::from(key.1) * 2)
}

pub fn performance(path: &str, operation: Operation) -> Result<Snapshot, String> {
    let (handle, version) = ae64_board(path)?;
    let run = |packet: &[u8]| hid::exchange(&handle, 65, packet, packet);
    let profile = || {
        run(&[0, 2, 3, 1])
            .map(|reply| reply[4])
            .filter(|profile| *profile < 4)
            .ok_or("无法读取 AE64 当前板载配置。")
    };
    let current_profile = profile()?;
    let layout = if matches!(operation, Operation::Open | Operation::Reload(_)) {
        Some(ae64_layout(&handle, AeMapping::Read(0))?)
    } else {
        None
    };
    let key = match operation {
        Operation::Open => {
            let keys = &layout.as_ref().unwrap().keys;
            let key = keys
                .iter()
                .find(|key| key.base == 4)
                .or_else(|| keys.iter().find(|key| key.base < 0xf100))
                .ok_or("没有找到可调整的实体键。")?;
            Key(key.row, key.col)
        }
        Operation::Reload(key) | Operation::Read(key) => key,
        Operation::Apply { expected, .. } => expected.key,
    };
    if key_offset(key).is_none() {
        return Err("按键坐标无效。".into());
    }
    let read = |key: Key| -> Option<Values> {
        let reply = run(&[0, 4, 1, key.0, key.1])?;
        let values = Values(reply[5..28].try_into().ok()?);
        (values.mode() <= 2).then_some(values)
    };
    let read_key = || read(key);
    let original = read_key().ok_or("键盘没有返回此键的性能参数。")?;
    let axis_limit = u16::from_le_bytes([original.0[19], original.0[20]]);
    let mut reading = Reading {
        key,
        profile: current_profile,
        values: original,
        max_travel: if (1000..=10000).contains(&axis_limit) {
            axis_limit
        } else {
            3400
        },
        min_rt: run(&[0, 2, 12, 0]).map_or(1, |reply| u16::from(reply[4]).max(1)),
        continuous_rt: version >= [1, 3, 0, 0],
    };
    if let Operation::Apply { expected, values } = operation {
        if expected.profile != current_profile
            || expected.values != original
            || profile()? != current_profile
        {
            return Err("板载配置或按键参数已变化，请重新读取后再应用。".into());
        }
        let mut next = original;
        if values.mode() != original.mode() {
            if values.mode() > 2 || (values.mode() == 2 && !reading.continuous_rt) {
                return Err("当前固件不支持此 RT 模式。".into());
            }
            next.0[0] = values.mode();
        }
        for field in [
            Field::Actuation,
            Field::FirstTouch,
            Field::Press,
            Field::Release,
            Field::TopDeadZone,
            Field::BottomDeadZone,
        ] {
            let value = values.value(field);
            if value != original.value(field) {
                let (min, max) = reading.limits(field);
                if !(min..=max).contains(&value) {
                    return Err("有参数超出当前轴体允许的范围。".into());
                }
                next.set(field, value);
            }
        }
        if next != original {
            let write = |value: Values| {
                let mut packet = vec![0, 4, 2, key.0, key.1];
                packet.extend(value.0);
                // On a write this byte instructs the keyboard to recalibrate.
                // Its value in a read response describes the existing calibration.
                packet[21] = 0;
                let _ = hid::exchange(&handle, 65, &packet, &packet[..5]);
                read_key() == Some(value)
            };
            if !write(next) {
                let restored = profile().ok() == Some(current_profile) && write(original);
                return Err(if restored {
                    "参数读回不一致，已恢复原值。"
                } else {
                    "参数读回不一致，请重新读取键盘。"
                }
                .into());
            }
            if profile()? != current_profile
                || hid::exchange(&handle, 65, &[0, 2, 2, 2], &[0, 2, 2]).is_none()
            {
                return Err("参数已读回，但没有确认板载保存，请重新读取键盘。".into());
            }
            reading.values = read_key()
                .filter(|value| *value == next)
                .ok_or("保存后读回的参数不一致，请重新读取键盘。")?;
        }
    }
    let mut triggers = vec![(key, reading.values.trigger())];
    if let Some(layout) = &layout {
        for entry in layout.keys.iter().filter(|entry| entry.base < 0xf100) {
            let other = Key(entry.row, entry.col);
            if other != key {
                if let Some(values) = read(other) {
                    triggers.push((other, values.trigger()));
                } else {
                    break;
                }
            }
        }
        if profile()? != current_profile {
            return Err("读取期间板载配置已切换，请重新读取。".into());
        }
    }
    Ok(Snapshot {
        layout,
        reading,
        triggers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Controls;

    #[test]
    fn travel_reads_each_report_column() {
        let mut row = [0; 65];
        for (col, value) in [(0, 3200u16), (10, 526), (20, 1200)] {
            let offset = key_offset(Key(3, col)).unwrap();
            row[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        let decoded = row_travel(&row).unwrap();
        assert_eq!((decoded[0], decoded[10], decoded[20]), (3200, 526, 1200));
        assert_eq!(decoded.iter().filter(|&&value| value != 0).count(), 3);
        assert!(row_travel(&row[..46]).is_none());
    }

    #[test]
    fn travel_changes_keep_unrelated_board_fields() {
        let mut packet = [0; 23];
        packet[15..].copy_from_slice(&[7, 0, 81, 0, 72, 13, 188, 2]);
        let mut values = Values(packet);
        values.set(Field::Actuation, 1200);
        values.set(Field::BottomDeadZone, 90);
        assert_eq!(values.value(Field::Actuation), 1200);
        assert_eq!(values.value(Field::BottomDeadZone), 90);
        assert_eq!(&values.0[15..], &packet[15..]);
    }

    #[test]
    #[ignore = "requires a connected Everglide AE64 Pro"]
    fn connected_ae64_performance_reads() {
        let ports = hid::interfaces();
        let devices = super::super::scan(&ports);
        let path = devices
            .iter()
            .find_map(|device| match &device.controls {
                Controls::Keyboard { path } => Some(path),
                _ => None,
            })
            .expect("AE64 Pro not connected");
        let snapshot = performance(path, Operation::Open).unwrap();
        assert!(snapshot.layout.as_ref().unwrap().keys.len() >= 60);
        assert!(snapshot.triggers.len() >= 60);
        let start = std::time::Instant::now();
        for _ in 0..10 {
            let frame = travel(path).unwrap();
            for key in &snapshot.layout.as_ref().unwrap().keys {
                assert!(frame.key(Key(key.row, key.col)).distance <= 10000);
            }
        }
        println!("Ten full keyboard samples took {:?}", start.elapsed());
        println!("AE64 profile and parameters: {:?}", snapshot.reading);
    }

    #[test]
    #[ignore = "temporarily changes one key on a connected AE64 Pro and restores it"]
    fn connected_ae64_performance_round_trip() {
        let devices = super::super::scan(&hid::interfaces());
        let path = devices
            .iter()
            .find_map(|device| match &device.controls {
                Controls::Keyboard { path } => Some(path),
                _ => None,
            })
            .expect("AE64 Pro not connected");
        let initial = performance(path, Operation::Open).unwrap();
        let layout = initial.layout.unwrap();
        let key = layout.keys.iter().find(|key| key.base == 29).unwrap();
        let key = Key(key.row, key.col);
        let original = performance(path, Operation::Read(key)).unwrap().reading;
        let mut next = original.with_mode(original.values, 1);
        for (field, value) in [
            (Field::Actuation, 750),
            (Field::FirstTouch, 900),
            (Field::Press, 280),
            (Field::Release, 320),
            (Field::TopDeadZone, 110),
            (Field::BottomDeadZone, 130),
        ] {
            next.set(field, value);
        }
        let written = performance(
            path,
            Operation::Apply {
                expected: original,
                values: next,
            },
        );
        let fresh = performance(path, Operation::Read(key)).unwrap().reading;
        let restored = performance(
            path,
            Operation::Apply {
                expected: fresh,
                values: original.values,
            },
        );
        assert_eq!(restored.unwrap().reading.values, original.values);
        assert_eq!(written.unwrap().reading.values, next);
        println!("AE64 travel, RT and dead zones saved, read back and restored.");
    }
}
