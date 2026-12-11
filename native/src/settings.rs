use crate::devices::Device;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub fn directory() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_owned()))
        .unwrap_or_default()
}

pub fn hash(id: &str, count: usize) -> String {
    Sha256::digest(id.to_uppercase().as_bytes())[..count]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

const STARTUP_VALUE: &str = "LinkScope";
const STARTUP_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn startup_command() -> Option<String> {
    Some(format!(
        "\"{}\" --startup",
        std::env::current_exe().ok()?.display()
    ))
}

pub fn startup_enabled() -> bool {
    use crate::devices::hid::{text, wide};
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let Some(command) = startup_command() else {
        return false;
    };
    let mut data = [0u16; 512];
    let mut bytes = (data.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(STARTUP_KEY).as_ptr(),
            wide(STARTUP_VALUE).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    result == 0 && text(&data).eq_ignore_ascii_case(&command)
}

pub fn set_startup(enabled: bool) -> io::Result<()> {
    use crate::devices::hid::wide;
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    };
    let key = wide(STARTUP_KEY);
    let name = wide(STARTUP_VALUE);
    let result = if enabled {
        let command = wide(&startup_command().ok_or_else(|| io::Error::other("找不到程序路径。"))?);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        }
    } else if startup_enabled() {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
    } else {
        0
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(result as i32))
    }
}

pub struct Settings {
    path: PathBuf,
    values: BTreeMap<String, String>,
    pub pins: Option<Vec<String>>,
    pub limit: usize,
    pub seconds: u32,
}

impl Settings {
    pub fn load() -> Self {
        let path = directory().join("LinkScope.ui");
        let values: BTreeMap<_, _> = fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.trim_start_matches('\u{feff}').split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let pins = values.get("pins").map(|pins| {
            pins.split(',')
                .filter(|p| p.len() == 32)
                .map(str::to_owned)
                .take(8)
                .collect()
        });
        let limit = values
            .get("tray-limit")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(4)
            .clamp(1, 8);
        let seconds = fs::read_to_string(directory().join("LinkScope.refresh"))
            .ok()
            .and_then(|s| s.trim_start_matches('\u{feff}').trim().parse().ok())
            .filter(|n| [15, 30, 60].contains(n))
            .unwrap_or(30);
        Self {
            path,
            values,
            pins,
            limit,
            seconds,
        }
    }

    pub fn tray_candidates<'a>(
        &self,
        all: &'a [Device],
    ) -> impl Iterator<Item = &'a Device> + use<'a, '_> {
        all.iter().filter(|d| {
            d.link != "显示器音频" && (d.connected || d.battery.is_some() || self.is_pinned(d))
        })
    }

    pub fn tray<'a>(&self, all: &'a [Device]) -> Vec<&'a Device> {
        let mut devices = self.tray_candidates(all).collect::<Vec<_>>();
        if let Some(pins) = &self.pins {
            let selected = pins
                .iter()
                .filter_map(|key| {
                    let index = devices.iter().position(|d| d.matches_pin(key))?;
                    Some(devices.remove(index))
                })
                .take(self.limit);
            return self.ordered_by("tray-order", selected);
        }
        devices.sort_by_key(|device| {
            (
                !device.connected,
                device.battery.is_none() && !device.charging,
            )
        });
        devices.truncate(self.limit);
        self.ordered_by("tray-order", devices.into_iter())
    }

    pub fn option(&self, key: &str, count: usize, default: usize) -> usize {
        self.value(key)
            .and_then(|v| v.parse().ok())
            .filter(|n| *n < count)
            .unwrap_or(default)
    }

    pub fn value(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn set(&mut self, key: &str, value: impl ToString) -> io::Result<()> {
        let mut values = self.values.clone();
        values.insert(key.into(), value.to_string());
        self.save(&values)?;
        self.values = values;
        if key == "tray-limit" {
            self.limit = self.option(key, 9, self.limit).clamp(1, 8);
        }
        Ok(())
    }

    pub fn interval(&mut self, seconds: u32) -> io::Result<()> {
        replace(&directory().join("LinkScope.refresh"), &seconds.to_string())?;
        self.seconds = seconds;
        Ok(())
    }

    pub fn shows_card(&self, device: &Device) -> bool {
        !self
            .value("main-hidden")
            .is_some_and(|value| value.split(',').any(|key| device.matches_pin(key)))
    }

    pub fn set_visible(&mut self, device: &Device, visible: bool) -> io::Result<()> {
        let mut keys = self.keys("main-hidden");
        keys.retain(|key| !device.matches_pin(key));
        if !visible {
            keys.push(device.pin());
        }
        self.set("main-hidden", keys.join(","))
    }

    fn keys(&self, field: &str) -> Vec<String> {
        self.value(field)
            .unwrap_or_default()
            .split(',')
            .filter(|k| k.len() == 32)
            .map(str::to_owned)
            .collect()
    }

    pub fn card_order<'a>(&self, devices: impl Iterator<Item = &'a Device>) -> Vec<&'a Device> {
        self.ordered_by("main-order", devices)
    }

    fn ordered_by<'a>(
        &self,
        field: &str,
        devices: impl Iterator<Item = &'a Device>,
    ) -> Vec<&'a Device> {
        let keys = self.keys(field);
        let mut ordered: Vec<_> = devices.collect();
        ordered.sort_by_key(|device| {
            keys.iter()
                .position(|key| device.matches_pin(key))
                .unwrap_or(usize::MAX)
        });
        ordered
    }

    pub fn move_card(
        &mut self,
        source: &Device,
        target: &Device,
        after: bool,
        ordered: &[Device],
    ) -> io::Result<()> {
        self.move_in_order("main-order", source, target, after, ordered.iter())
    }

    pub fn move_tray_card(
        &mut self,
        source: &Device,
        target: &Device,
        after: bool,
        all: &[Device],
    ) -> io::Result<()> {
        let visible = self.tray(all);
        if !visible.iter().any(|d| d.id == source.id) || !visible.iter().any(|d| d.id == target.id)
        {
            return Ok(());
        }
        self.move_in_order("tray-order", source, target, after, visible.into_iter())
    }

    fn move_in_order<'a>(
        &mut self,
        field: &str,
        source: &Device,
        target: &Device,
        after: bool,
        ordered: impl Iterator<Item = &'a Device>,
    ) -> io::Result<()> {
        let mut keys = self.keys(field);
        for device in ordered {
            if !keys.iter().any(|key| device.matches_pin(key)) {
                keys.push(device.pin());
            }
        }
        keys.retain(|key| !source.matches_pin(key));
        if let Some(position) = keys.iter().position(|key| target.matches_pin(key)) {
            keys.insert(position + usize::from(after), source.pin());
        }
        self.set(field, keys.join(","))
    }

    pub fn is_pinned(&self, device: &Device) -> bool {
        self.pins
            .as_ref()
            .is_some_and(|pins| pins.iter().any(|key| device.matches_pin(key)))
    }

    pub fn toggle_pin(&mut self, device: &Device) -> io::Result<()> {
        let mut next = self.pins.clone().unwrap_or_default();
        if next.iter().any(|k| device.matches_pin(k)) {
            next.retain(|key| !device.matches_pin(key));
        } else if next.len() == 8 {
            return Err(io::Error::other("托盘最多固定 8 台设备。"));
        } else {
            next.push(device.pin());
        }
        let mut values = self.values.clone();
        values.insert("pins".into(), next.join(","));
        values.insert("tray-limit".into(), self.limit.to_string());
        self.save(&values)?;
        self.values = values;
        self.pins = Some(next);
        Ok(())
    }

    pub fn automatic_tray(&mut self) -> io::Result<()> {
        let mut values = self.values.clone();
        values.remove("pins");
        self.save(&values)?;
        self.values = values;
        self.pins = None;
        Ok(())
    }

    pub fn tray_position(&self) -> Option<(i32, i32)> {
        self.window_position("native-tray-position")
    }

    pub fn window_position(&self, key: &str) -> Option<(i32, i32)> {
        let (x, y) = self.values.get(key)?.split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    }

    pub fn legacy_tray_position(&self) -> Option<(f64, f64)> {
        let x = self.value("tray-x")?.parse().ok()?;
        let y = self.value("tray-y")?.parse().ok()?;
        ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some((x, y))
    }

    pub fn remember_position(&mut self, x: i32, y: i32) -> io::Result<()> {
        let mut values = self.values.clone();
        values.insert("native-tray-position".into(), format!("{x},{y}"));
        self.save(&values)?;
        self.values = values;
        Ok(())
    }

    pub fn reset_tray_position(&mut self) -> io::Result<()> {
        let mut values = self.values.clone();
        values.remove("native-tray-position");
        values.remove("tray-x");
        values.remove("tray-y");
        self.save(&values)?;
        self.values = values;
        Ok(())
    }

    fn save(&self, values: &BTreeMap<String, String>) -> io::Result<()> {
        let text = values
            .iter()
            .map(|(k, v)| format!("{k}={v}\n"))
            .collect::<String>();
        replace(&self.path, &text)
    }
}

fn replace(path: &std::path::Path, text: &str) -> io::Result<()> {
    let temp = path.with_extension(format!(
        "{}.tmp",
        path.extension().unwrap_or_default().to_string_lossy()
    ));
    fs::write(&temp, text)?;
    fs::rename(&temp, path)
}

pub struct History {
    path: PathBuf,
    entries: BTreeMap<String, (u64, String)>,
    curves: BTreeMap<String, Vec<(u64, u8)>>,
}

pub const SAMPLE_WINDOW: u64 = 48 * 3600;
const SAMPLE_PAUSE: u64 = 5 * 60;
pub fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

impl History {
    pub fn load() -> Self {
        let path = directory().join("LinkScope.readings");
        let entries = fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .take(256)
            .filter_map(|line| {
                let mut fields = line.trim_start_matches('\u{feff}').split('\t');
                let id = fields.next()?;
                let timestamp = fields.next()?.parse::<u64>().ok()?;
                let value = fields.next()?;
                (id.len() == 64).then(|| (id.to_owned(), (timestamp, value.to_owned())))
            })
            .collect();
        let now = unix_seconds();
        let mut curves: BTreeMap<String, Vec<_>> = BTreeMap::new();
        if let Ok(file) = fs::File::open(path.with_extension("curves")) {
            use std::io::BufRead;
            for line in io::BufReader::new(file)
                .lines()
                .take(16_384)
                .map_while(Result::ok)
            {
                let mut parts = line.split('\t');
                let (Some(key), Some(at), Some(level)) = (
                    parts.next(),
                    parts.next().and_then(|s| s.parse::<u64>().ok()),
                    parts.next().and_then(|s| s.parse::<u8>().ok()),
                ) else {
                    continue;
                };
                if key.len() == 64
                    && (now.saturating_sub(SAMPLE_WINDOW)..=now).contains(&at)
                    && level <= 100
                {
                    curves.entry(key.into()).or_default().push((at, level));
                }
            }
            for points in curves.values_mut() {
                points.sort_unstable_by_key(|point| point.0);
            }
        }
        Self {
            path,
            entries,
            curves,
        }
    }
    pub fn levels(&self) -> BTreeMap<String, u8> {
        self.entries
            .iter()
            .filter_map(|(key, (_, value))| {
                value
                    .parse::<u8>()
                    .ok()
                    .filter(|n| *n <= 100)
                    .map(|n| (key.clone(), n))
            })
            .collect()
    }
    pub fn annotate(&self, devices: &mut [Device]) {
        for device in devices.iter_mut().filter(|d| d.battery.is_some()) {
            device.last_read = std::iter::once(&device.id)
                .chain(&device.aliases)
                .filter_map(|id| self.entries.get(&hash(id, 32)).map(|r| r.0))
                .max();
            device.recent_battery = self
                .curves
                .get(&hash(&device.id, 32))
                .cloned()
                .unwrap_or_default();
        }
    }
    pub fn record(&mut self, devices: &[Device]) {
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return;
        };
        let at = 621_355_968_000_000_000
            + now.as_secs() * 10_000_000
            + u64::from(now.subsec_nanos() / 100);
        let mut changed = false;
        let mut curve_changed = false;
        for device in devices {
            if device.retained {
                continue;
            }
            if let Some(level) = device.battery {
                let key = hash(&device.id, 32);
                let points = self.curves.entry(key.clone()).or_default();
                let stamp = now.as_secs();
                if points.last().is_none_or(|&(time, old)| {
                    stamp >= time && (old != level || stamp - time >= SAMPLE_PAUSE)
                }) {
                    if points.last().is_some_and(|p| p.0 == stamp) {
                        points.pop();
                    }
                    points.push((stamp, level));
                    curve_changed = true;
                }
                self.entries.insert(key, (at, level.to_string()));
                changed = true;
            }
        }
        if curve_changed {
            let oldest = now.as_secs().saturating_sub(SAMPLE_WINDOW);
            self.curves.retain(|_, points| {
                let remove = points
                    .partition_point(|p| p.0 < oldest)
                    .max(points.len().saturating_sub(768));
                points.drain(..remove);
                !points.is_empty()
            });
            let mut curves = self
                .curves
                .iter()
                .flat_map(|(id, points)| points.iter().map(move |(t, level)| (id, *t, level)))
                .collect::<Vec<_>>();
            curves.sort_unstable_by_key(|(_, time, _)| std::cmp::Reverse(*time));
            let mut snapshot = String::new();
            use std::fmt::Write;
            for (id, time, level) in curves.into_iter().take(16_384) {
                let _ = writeln!(snapshot, "{id}\t{time}\t{level}");
            }
            let _ = replace(&self.path.with_extension("curves"), &snapshot);
        }
        if !changed {
            return;
        }
        let mut recent = self.entries.iter().collect::<Vec<_>>();
        recent.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.0));
        let text = recent
            .into_iter()
            .take(256)
            .map(|(key, (time, level))| format!("{key}\t{time}\t{level}\n"))
            .collect::<String>();
        let _ = replace(&self.path, &text);
        if self.entries.len() > 256 {
            let mut kept = self
                .entries
                .iter()
                .map(|(id, r)| (id.clone(), r.0))
                .collect::<Vec<_>>();
            kept.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
            for (id, _) in kept.into_iter().skip(256) {
                self.entries.remove(&id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_uses_the_configured_count_and_exact_manual_selection() {
        let mut devices = (0..7)
            .map(|i| Device::new(format!("device-{i}"), "设备", "鼠标", "2.4G"))
            .collect::<Vec<_>>();
        for device in &mut devices {
            device.connected = true;
        }
        let mut settings = Settings {
            path: PathBuf::new(),
            values: BTreeMap::new(),
            limit: 4,
            seconds: 30,
            pins: None,
        };
        assert_eq!(settings.tray(&devices).len(), 4);
        settings.limit = 6;
        assert_eq!(settings.tray(&devices).len(), 6);
        devices[4].aliases.push("old USB id".into());
        settings.pins = Some(vec![
            hash("old USB id", 16),
            hash("offline device", 16),
            devices[1].pin(),
        ]);
        let selected = settings.tray(&devices);
        assert_eq!(
            selected.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["device-4", "device-1"]
        );
        assert_eq!(settings.tray_candidates(&devices).count(), 7);
        settings.limit = 1;
        assert_eq!(settings.tray(&devices)[0].id, "device-4");
        settings.pins = Some(Vec::new());
        assert!(settings.tray(&devices).is_empty());
    }

    #[test]
    fn tray_reorder_preserves_membership_and_automatic_mode() {
        let devices = (0..3)
            .map(|i| Device::new(format!("device-{i}"), "设备", "鼠标", "2.4G"))
            .collect::<Vec<_>>();
        let path =
            std::env::temp_dir().join(format!("perilink-tray-order-{}.ui", std::process::id()));
        let mut settings = Settings {
            path: path.clone(),
            values: BTreeMap::new(),
            limit: 2,
            seconds: 30,
            pins: None,
        };
        settings
            .move_tray_card(&devices[1], &devices[0], false, &devices)
            .unwrap();
        let order = |settings: &Settings| {
            settings
                .tray(&devices)
                .iter()
                .map(|d| d.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&settings), ["device-1", "device-0"]);
        assert!(settings.pins.is_none());
        assert_eq!(
            settings.keys("tray-order"),
            [devices[1].pin(), devices[0].pin()]
        );
        let pins = vec![
            devices[0].pin(),
            hash("offline", 16),
            devices[1].pin(),
            devices[2].pin(),
        ];
        settings.pins = Some(pins.clone());
        assert_eq!(order(&settings), ["device-1", "device-0"]);
        assert_eq!(settings.pins.as_ref(), Some(&pins));
        let persisted = fs::read_to_string(&path).unwrap();
        assert!(persisted.contains(&format!(
            "tray-order={},{}",
            devices[1].pin(),
            devices[0].pin()
        )));
        fs::remove_file(path).unwrap();
    }
}
