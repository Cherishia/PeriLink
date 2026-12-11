use super::{hid, wireless::wait, Controls, Device};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Devices::{Enumeration::DeviceInformation, Lights::LampArray},
    UI::Color,
};

pub(super) fn match_keyboards(devices: &mut [Device]) {
    let selector = LampArray::GetDeviceSelector().ok();
    let Some(results) = selector
        .and_then(|selector| DeviceInformation::FindAllAsyncAqsFilter(&selector).ok())
        .and_then(|result| wait(result, Instant::now() + Duration::from_millis(230)))
    else {
        return;
    };
    let mut lights: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for info in results {
        let Ok(path) = info.Id() else {
            continue;
        };
        let path = path.to_string_lossy();
        if let Some(model) = hid::model(&path) {
            lights.entry(model).or_default().push(path);
        }
    }
    let mut keyboards: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, d) in devices
        .iter()
        .enumerate()
        .filter(|(_, d)| d.kind == "键盘" && d.link == "USB")
    {
        if let Some(model) = hid::model(&d.id) {
            keyboards.entry(model).or_default().push(i);
        }
    }
    for (model, indices) in keyboards {
        if let ([index], Some([path])) = (indices.as_slice(), lights.get(&model).map(Vec::as_slice))
        {
            if matches!(devices[*index].controls, Controls::None) {
                devices[*index].controls = Controls::DynamicLighting { path: path.clone() };
            }
        }
    }
}

pub fn set(path: &str, color: Option<(u8, u8, u8)>) -> Result<i32, String> {
    let operation =
        LampArray::FromIdAsync(&HSTRING::from(path)).map_err(|_| "系统未提供这个灯光设备。")?;
    let array = wait(operation, Instant::now() + Duration::from_millis(740))
        .ok_or("Windows 动态灯光没有响应。")?;
    let count = array
        .LampCount()
        .ok()
        .filter(|n| *n > 0)
        .ok_or("设备未报告可控灯光。")?;
    if let Some((r, g, b)) = color {
        if array.IsAvailable().ok() != Some(true) || array.IsEnabled().ok() != Some(true) {
            return Err("请在 Windows 动态灯光中开启该设备并允许应用控制。".into());
        }
        array
            .SetColor(Color {
                A: 255,
                R: r,
                G: g,
                B: b,
            })
            .map_err(|_| "设备没有接受灯光设置。")?;
    }
    Ok(count)
}
