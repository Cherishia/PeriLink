use std::{
    io,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*},
    Foundation::{
        CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE,
        INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    },
    Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    },
    System::{
        Threading::{CreateEventW, WaitForSingleObject},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn text(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|v| *v == 0).unwrap_or(s.len())])
}

pub struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub fn open(path: &str, access: u32, asynchronous: bool) -> io::Result<Handle> {
    let h = unsafe {
        CreateFileW(
            wide(path).as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            if asynchronous {
                FILE_FLAG_OVERLAPPED
            } else {
                0
            },
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(Handle(h))
    }
}
pub fn command(path: &str) -> io::Result<Handle> {
    open(path, GENERIC_READ | GENERIC_WRITE, true)
}

struct DeviceSet(HDEVINFO);
impl Drop for DeviceSet {
    fn drop(&mut self) {
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

pub struct Interface {
    pub path: String,
    pub group: String,
    pub model: String,
    pub page: u16,
    pub usage: u16,
    pub input_device: Option<(String, &'static str)>,
    pub input: u16,
    pub output: u16,
    pub feature: u16,
    pub standard: Option<(String, &'static str, u8)>,
}

pub fn model(id: &str) -> Option<String> {
    let id = id.to_ascii_uppercase();
    let (_, vid) = id.split_once("VID_")?;
    let (_, pid) = id.split_once("PID_")?;
    Some(format!("{}:{}", vid.get(..4)?, pid.get(..4)?))
}

fn group(mut node: u32, model_id: &str) -> Option<String> {
    let mut selected = None;
    for _ in 0..12 {
        let mut id = [0u16; 512];
        if unsafe { CM_Get_Device_IDW(node, id.as_mut_ptr(), id.len() as u32, 0) } != 0 {
            break;
        }
        let id = text(&id);
        if id.starts_with(r"USB\VID_") {
            if model(&id).as_deref() == Some(model_id) {
                if !id.split('\\').nth(1).unwrap_or("").contains("&MI_") {
                    selected = Some(id);
                }
            } else if selected.is_some() {
                break;
            }
        }
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != 0 {
            break;
        }
        node = parent;
    }
    selected
}

pub fn interfaces() -> Vec<Interface> {
    unsafe {
        let mut guid = zeroed();
        HidD_GetHidGuid(&mut guid);
        let set = DeviceSet(SetupDiGetClassDevsW(
            &guid,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        ));
        if set.0 == -1 {
            return Vec::new();
        }
        let mut interfaces = Vec::new();
        for index in 0.. {
            let mut info = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..zeroed()
            };
            if SetupDiEnumDeviceInterfaces(set.0, null(), &guid, index, &mut info) == 0 {
                break;
            }
            let mut required = 0;
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &info,
                null_mut(),
                0,
                &mut required,
                null_mut(),
            );
            if !(8..=16384).contains(&required) {
                continue;
            }
            let mut data = vec![0u64; (required as usize).div_ceil(8)];
            let detail = data
                .as_mut_ptr()
                .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut device = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..zeroed()
            };
            if SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &info,
                detail,
                required,
                null_mut(),
                &mut device,
            ) == 0
            {
                continue;
            }
            let path = text(std::slice::from_raw_parts(
                data.as_ptr().cast::<u16>().add(2),
                (required as usize - 4) / 2,
            ));
            let Some(id) = model(&path) else { continue };
            let known = matches!(
                id.as_str(),
                "0B05:1ACE"
                    | "0B05:1ACF"
                    | "0B05:1A83"
                    | "0B05:1A85"
                    | "0B05:1C24"
                    | "0B05:1C25"
                    | "373E:0032"
                    | "373E:0033"
                    | "373E:0054"
                    | "373E:0084"
                    | "1CA6:300A"
                    | "3537:100F"
            );
            let Some(group) = group(device.DevInst, &id) else {
                continue;
            };
            let Ok(handle) = open(&path, 0, false) else {
                continue;
            };
            let mut data = 0;
            if HidD_GetPreparsedData(handle.0, &mut data) == 0 {
                continue;
            }
            let mut caps: HIDP_CAPS = zeroed();
            let ok = HidP_GetCaps(data, &mut caps) == 0x110000;
            let standard = if ok && !known {
                standard_battery(&handle, data, &caps)
            } else {
                None
            };
            let input_device = (ok && !known)
                .then(|| input_kind(caps.UsagePage, caps.Usage))
                .flatten()
                .and_then(|kind| {
                    let name = product(&handle).unwrap_or_else(|| format!("USB {kind} {id}"));
                    (!receiver_name(&name)).then_some((name, kind))
                });
            HidD_FreePreparsedData(data);
            if ok && (known || standard.is_some() || input_device.is_some()) {
                interfaces.push(Interface {
                    path,
                    group,
                    model: id,
                    page: caps.UsagePage,
                    usage: caps.Usage,
                    input_device,
                    input: caps.InputReportByteLength,
                    output: caps.OutputReportByteLength,
                    feature: caps.FeatureReportByteLength,
                    standard,
                });
            }
        }
        interfaces
    }
}

fn input_kind(page: u16, usage: u16) -> Option<&'static str> {
    match (page, usage) {
        (1, 2) => Some("鼠标"),
        (1, 6) => Some("键盘"),
        _ => None,
    }
}

pub(super) fn receiver_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["receiver", "dongle", "transceiver", "接收器", "收发器"]
        .iter()
        .any(|tag| name.contains(tag))
}

fn product(handle: &Handle) -> Option<String> {
    let mut data = [0u16; 128];
    if unsafe { HidD_GetProductString(handle.0, data.as_mut_ptr().cast(), 256) } == 0 {
        return None;
    }
    let result = text(&data);
    (!result.trim().is_empty()).then(|| result.trim().to_string())
}

unsafe fn standard_battery(
    handle: &Handle,
    data: PHIDP_PREPARSED_DATA,
    caps: &HIDP_CAPS,
) -> Option<(String, &'static str, u8)> {
    let length = usize::from(caps.FeatureReportByteLength);
    if !(2..=1024).contains(&length) {
        return None;
    }
    let mut fields: [HIDP_VALUE_CAPS; 16] = zeroed();
    let mut count = 16;
    if HidP_GetSpecificValueCaps(
        HidP_Feature,
        6,
        0,
        0x20,
        fields.as_mut_ptr(),
        &mut count,
        data,
    ) != 0x110000
    {
        return None;
    }
    for field in fields.iter().take(usize::from(count)) {
        if field.LogicalMin < 0 || field.LogicalMax <= field.LogicalMin || field.ReportCount != 1 {
            continue;
        }
        let mut bytes = vec![0; length];
        bytes[0] = field.ReportID;
        let mut value = 0u32;
        if HidD_GetFeature(handle.0, bytes.as_mut_ptr().cast(), length as u32) == 0
            || HidP_GetUsageValue(
                HidP_Feature,
                6,
                field.LinkCollection,
                0x20,
                &mut value,
                data,
                bytes.as_ptr(),
                length as u32,
            ) != 0x110000
            || value < field.LogicalMin as u32
            || value > field.LogicalMax as u32
        {
            continue;
        }
        let mut name = [0u16; 128];
        if HidD_GetProductString(handle.0, name.as_mut_ptr().cast(), 256) == 0 {
            continue;
        }
        let name = text(&name);
        let lower = name.to_ascii_lowercase();
        if receiver_name(&name) {
            continue;
        }
        let kind = input_kind(caps.UsagePage, caps.Usage).unwrap_or_else(|| {
            match (caps.UsagePage, caps.Usage) {
                (1, 4 | 5) => "手柄",
                _ if lower.contains("mouse") => "鼠标",
                _ if lower.contains("keyboard") => "键盘",
                _ if lower.contains("headphone")
                    || lower.contains("headset")
                    || lower.contains("speaker") =>
                {
                    "音频"
                }
                _ => "外设",
            }
        });
        let min = field.LogicalMin as u32;
        let range = (field.LogicalMax - field.LogicalMin) as u64;
        let level = ((u64::from(value - min) * 100 + range / 2) / range) as u8;
        return Some((name, kind, level));
    }
    None
}

pub fn serial(path: &str) -> Option<String> {
    let handle = open(path, 0, false).ok()?;
    let mut buffer = [0u16; 128];
    if unsafe { HidD_GetSerialNumberString(handle.0, buffer.as_mut_ptr().cast(), 256) } == 0 {
        return None;
    }
    let serial = text(&buffer);
    let stable = serial.get(..12)?;
    (stable.bytes().all(|b| b.is_ascii_alphanumeric()) && stable.bytes().any(|b| b != b'0'))
        .then(|| stable.to_ascii_uppercase())
}

fn transfer(handle: &Handle, bytes: &mut [u8], write: bool, ms: u32) -> Option<usize> {
    unsafe {
        let event = Handle(CreateEventW(null(), 1, 0, null()));
        if event.0.is_null() {
            return None;
        }
        let mut operation: OVERLAPPED = zeroed();
        operation.hEvent = event.0;
        let mut count = 0;
        let result = if write {
            WriteFile(
                handle.0,
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut count,
                &mut operation,
            )
        } else {
            ReadFile(
                handle.0,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                &mut count,
                &mut operation,
            )
        };
        if result != 0 {
            return Some(count as usize);
        }
        if GetLastError() != ERROR_IO_PENDING {
            return None;
        }
        if WaitForSingleObject(event.0, ms) != WAIT_OBJECT_0 {
            CancelIoEx(handle.0, &operation);
            GetOverlappedResult(handle.0, &operation, &mut count, 1);
            return None;
        }
        (GetOverlappedResult(handle.0, &operation, &mut count, 0) != 0).then_some(count as usize)
    }
}

pub fn exchange(handle: &Handle, size: usize, command: &[u8], echo: &[u8]) -> Option<Vec<u8>> {
    let mut frame = vec![0; size];
    frame.get_mut(..command.len())?.copy_from_slice(command);
    if transfer(handle, &mut frame, true, 200)? != size {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(240);
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let mut frame = vec![0; size];
        let count = transfer(
            handle,
            &mut frame,
            false,
            (remaining.as_millis() as u32).max(1),
        )?;
        frame.truncate(count);
        if frame.starts_with(echo) {
            return Some(frame);
        }
    }
}

pub fn luna(path: &str, wireless: bool) -> Option<(u8, bool)> {
    let handle = open(path, GENERIC_READ | GENERIC_WRITE, false).ok()?;
    let mut frame = [0u8; 65];
    frame[3] = if wireless { 2 } else { 0 };
    frame[4] = 2;
    frame[6] = 0x83;
    if unsafe { HidD_SetFeature(handle.0, frame.as_ptr().cast(), 65) } == 0 {
        return None;
    }
    for round in 0..7 {
        thread::sleep(Duration::from_millis(if round < 3 { 30 } else { 95 }));
        frame.fill(0);
        if unsafe { HidD_GetFeature(handle.0, frame.as_mut_ptr().cast(), 65) } == 0
            || frame[1] == 0xa2
        {
            break;
        }
        if frame[0] == 0
            && frame[1] == 0xa1
            && frame[4] >= 2
            && frame[5] == 0
            && frame[6] == 0x83
            && frame[8] <= 100
        {
            return Some((frame[8], frame[7] == 1));
        }
    }
    None
}
