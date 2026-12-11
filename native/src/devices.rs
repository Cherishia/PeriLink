pub mod hid;
pub mod keymap;
pub mod lighting;
pub mod peripherals;
mod wireless;
pub use peripherals::{keyboard, mouse, Dpi, MouseChange};

use crate::{audio, settings};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub enum Controls {
    Audio {
        output: Option<audio::Endpoint>,
        input: Option<audio::Endpoint>,
    },
    Mouse {
        pairing: String,
        path: String,
    },
    Keyboard {
        path: String,
    },
    RogKeyboard {
        path: String,
        report: u8,
        size: usize,
        pairing: Option<String>,
        product: u16,
    },
    DynamicLighting {
        path: String,
    },
    None,
}

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub aliases: Vec<String>,
    pub name: String,
    pub kind: &'static str,
    pub link: &'static str,
    pub battery: Option<u8>,
    pub connected: bool,
    pub charging: bool,
    pub retained: bool,
    pub last_read: Option<u64>,
    pub recent_battery: Vec<(u64, u8)>,
    pub controls: Controls,
}

impl Device {
    pub fn new(
        id: String,
        name: impl Into<String>,
        kind: &'static str,
        link: &'static str,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            link,
            battery: None,
            connected: true,
            charging: false,
            retained: false,
            last_read: None,
            recent_battery: Vec::new(),
            aliases: Vec::new(),
            controls: Controls::None,
        }
    }
    pub fn pin(&self) -> String {
        settings::hash(&self.id, 16)
    }
    pub fn matches_pin(&self, key: &str) -> bool {
        self.pin() == key || self.aliases.iter().any(|id| settings::hash(id, 16) == key)
    }
}

fn equivalent_name(a: &str, b: &str) -> bool {
    let normalize = |s: &str| s.trim().trim_start_matches("SRS-").to_ascii_lowercase();
    normalize(a) == normalize(b)
}

fn with_audio(devices: &mut Vec<Device>, endpoints: Vec<audio::Endpoint>) {
    let mut used = BTreeSet::new();
    for output in endpoints.iter().filter(|d| !d.capture) {
        let name = output.device_name();
        let matching = devices
            .iter()
            .position(|d| d.kind == "音频" && d.link == "蓝牙" && equivalent_name(&d.name, name));
        let mut candidates = endpoints
            .iter()
            .filter(|d| d.capture && equivalent_name(d.device_name(), name));
        let first = candidates.next();
        let mic = first.filter(|_| candidates.next().is_none()).cloned();
        if let Some(mic) = &mic {
            used.insert(mic.id.clone());
        }
        let controls = Controls::Audio {
            output: Some(output.clone()),
            input: mic,
        };
        if let Some(index) = matching {
            if let Controls::Audio {
                output: Some(ref current),
                ..
            } = devices[index].controls
            {
                if current.default || !output.default {
                    continue;
                }
            }
            devices[index].connected = true;
            devices[index].controls = controls;
            continue;
        }
        let link = if name.contains("HyperX Cloud III") {
            "USB"
        } else if name.contains("NVIDIA") || name.contains("Display Audio") {
            "显示器音频"
        } else {
            "Windows"
        };
        let mut device = Device::new(format!("AUDIO:{}", output.id), name, "音频", link);
        device.controls = controls;
        devices.push(device);
    }
    for input in endpoints
        .into_iter()
        .filter(|d| d.capture && !used.contains(&d.id))
    {
        let mut device = Device::new(
            format!("AUDIO:{}", input.id),
            input.name.clone(),
            "音频",
            "输入",
        );
        device.controls = Controls::Audio {
            output: None,
            input: Some(input),
        };
        devices.push(device);
    }
}

pub fn scan(previous: &BTreeMap<String, u8>) -> Vec<Device> {
    let ports = hid::interfaces();
    let mut devices = peripherals::scan(&ports);
    devices.extend(wireless::scan());
    lighting::match_keyboards(&mut devices);
    if let Ok(endpoints) = audio::endpoints() {
        with_audio(&mut devices, endpoints);
    }
    for device in &mut devices {
        if device.battery.is_some() {
            continue;
        }
        device.battery = std::iter::once(&device.id)
            .chain(device.aliases.iter())
            .find_map(|id| previous.get(&settings::hash(id, 32)).copied());
        device.retained = device.battery.is_some();
    }
    devices.sort_by_key(|d| {
        (
            !d.connected,
            d.battery.is_none(),
            match d.kind {
                "鼠标" => 0,
                "音频" => 1,
                "键盘" => 2,
                _ => 3,
            },
        )
    });
    devices
}
