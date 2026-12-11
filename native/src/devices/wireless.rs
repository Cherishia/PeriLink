use super::{hid, Device};
use std::{
    collections::BTreeMap,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, RuntimeType, GUID, HSTRING},
    Devices::{
        Bluetooth::{
            BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEAppearanceCategories,
            BluetoothLEAppearanceSubcategories, BluetoothLEDevice,
        },
        Enumeration::DeviceInformation,
    },
    Foundation::{AsyncStatus, Collections::IIterable, IAsyncOperation, IPropertyValue},
    Storage::Streams::DataReader,
};
use windows_sys::Win32::Devices::{Bluetooth::*, DeviceAndDriverInstallation::*};

const BATTERY_SERVICE: GUID = GUID::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb);
const BATTERY_LEVEL: GUID = GUID::from_u128(0x00002a19_0000_1000_8000_00805f9b34fb);

pub(super) fn wait<T: RuntimeType>(operation: IAsyncOperation<T>, deadline: Instant) -> Option<T> {
    while Instant::now() < deadline {
        match operation.Status().ok()? {
            AsyncStatus::Completed => return operation.GetResults().ok(),
            AsyncStatus::Started => thread::sleep(Duration::from_millis(20)),
            _ => return None,
        }
    }
    let _ = operation.Cancel();
    None
}

fn cached_gatt(address: u64) -> Option<u8> {
    let deadline = Instant::now() + Duration::from_millis(900);
    let device = wait(
        BluetoothLEDevice::FromBluetoothAddressAsync(address).ok()?,
        deadline,
    )?;
    let services = wait(
        device
            .GetGattServicesForUuidWithCacheModeAsync(BATTERY_SERVICE, BluetoothCacheMode::Cached)
            .ok()?,
        deadline,
    )?
    .Services()
    .ok()?;
    let service = services.GetAt(0).ok()?;
    let characteristics = wait(
        service
            .GetCharacteristicsForUuidWithCacheModeAsync(BATTERY_LEVEL, BluetoothCacheMode::Cached)
            .ok()?,
        deadline,
    )?
    .Characteristics()
    .ok()?;
    let characteristic = characteristics.GetAt(0).ok()?;
    let result = wait(
        characteristic
            .ReadValueWithCacheModeAsync(BluetoothCacheMode::Cached)
            .ok()?,
        deadline,
    )?;
    let level = DataReader::FromBuffer(&result.Value().ok()?)
        .ok()?
        .ReadByte()
        .ok()?;
    (level <= 100).then_some(level)
}

fn add_ble(devices: &mut BTreeMap<u64, Device>) -> Option<()> {
    let deadline = Instant::now() + Duration::from_millis(950);
    let selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true).ok()?;
    let category = HSTRING::from("System.Devices.Aep.Bluetooth.Le.Appearance.Category");
    let subcategory = HSTRING::from("System.Devices.Aep.Bluetooth.Le.Appearance.Subcategory");
    let keys = IIterable::try_from(vec![category.clone(), subcategory.clone()]).ok()?;
    let listed = wait(
        DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&selector, &keys)
            .or_else(|_| DeviceInformation::FindAllAsyncAqsFilter(&selector))
            .ok()?,
        deadline,
    )?;
    let hid_category = BluetoothLEAppearanceCategories::HumanInterfaceDevice().ok();
    let mouse = BluetoothLEAppearanceSubcategories::Mouse().ok();
    let keyboard = BluetoothLEAppearanceSubcategories::Keyboard().ok();
    for i in 0..listed.Size().ok()?.min(24) {
        let Ok(item) = listed.GetAt(i) else { continue };
        let Ok(name) = item.Name() else { continue };
        let name = name.to_string_lossy();
        let from_appearance = || {
            let properties = item.Properties().ok()?;
            let value = |key: &HSTRING| {
                properties
                    .Lookup(key)
                    .ok()?
                    .cast::<IPropertyValue>()
                    .ok()?
                    .GetUInt16()
                    .ok()
            };
            let code = value(&subcategory)?;
            if Some(value(&category)?) != hid_category {
                return None;
            }
            if Some(code) == keyboard {
                Some("键盘")
            } else if Some(code) == mouse {
                Some("鼠标")
            } else {
                None
            }
        };
        let Some(kind) = from_appearance().or_else(|| kind(0, &name)) else {
            continue;
        };
        if devices.values().any(|d| d.name.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let Ok(id) = item.Id() else { continue };
        let Some(device) = BluetoothLEDevice::FromIdAsync(&id)
            .ok()
            .and_then(|op| wait(op, deadline))
        else {
            continue;
        };
        let Ok(address) = device.BluetoothAddress() else {
            continue;
        };
        let mut row = Device::new(format!("BT:{address:012X}"), name, kind, "蓝牙");
        row.aliases.push(format!("{}/{}", row.id, kind));
        row.connected =
            device.ConnectionStatus().ok() == Some(BluetoothConnectionStatus::Connected);
        devices.entry(address).or_insert(row);
    }
    Some(())
}

fn cached_properties(addresses: &BTreeMap<u64, Device>) -> BTreeMap<u64, u8> {
    unsafe {
        let set =
            SetupDiGetClassDevsW(null(), null(), null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES);
        if set == -1 {
            return BTreeMap::new();
        }
        let mut levels = BTreeMap::new();
        let address_tokens = addresses
            .keys()
            .map(|a| (a, format!("{a:012X}")))
            .collect::<Vec<_>>();
        for i in 0.. {
            let mut data = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..zeroed()
            };
            if SetupDiEnumDeviceInfo(set, i, &mut data) == 0 {
                break;
            }
            let mut id = [0u16; 512];
            if SetupDiGetDeviceInstanceIdW(set, &data, id.as_mut_ptr(), 512, null_mut()) == 0 {
                continue;
            }
            let id = hid::text(&id).to_ascii_uppercase();
            if !id.starts_with("BTH") {
                continue;
            }
            let Some((address, _)) = address_tokens.iter().find(|(_, token)| id.contains(token))
            else {
                continue;
            };
            let keys = [
                (0x49cd1f76_5626_4b17_a4e8_18b4aa1a2213_u128, 10),
                (0x104ea319_6ee2_4701_bd47_8ddbf425bbe5_u128, 2),
            ];
            for (raw, pid) in keys {
                let guid = GUID::from_u128(raw);
                let key = windows_sys::Win32::Devices::Properties::DEVPROPKEY {
                    fmtid: windows_sys::core::GUID {
                        data1: guid.data1,
                        data2: guid.data2,
                        data3: guid.data3,
                        data4: guid.data4,
                    },
                    pid,
                };
                let mut bytes = [0u8; 8];
                let mut typ = 0;
                let mut size = bytes.len() as u32;
                if CM_Get_DevNode_PropertyW(
                    data.DevInst,
                    &key,
                    &mut typ,
                    bytes.as_mut_ptr(),
                    &mut size,
                    0,
                ) != 0
                {
                    continue;
                }
                let val = match (typ, size) {
                    (3, 1) => u32::from(bytes[0]),
                    (7, 4) => u32::from_le_bytes(bytes[..4].try_into().unwrap()),
                    _ => 101,
                };
                if val <= 100 {
                    levels.insert(**address, val as u8);
                    break;
                }
            }
        }
        SetupDiDestroyDeviceInfoList(set);
        levels
    }
}

fn kind(code: u32, name: &str) -> Option<&'static str> {
    let major = (code >> 8) & 31;
    let minor = (code >> 2) & 63;
    let name = name.to_ascii_lowercase();
    if major == 4
        || ["headphone", "headset", "speaker", "earbud", "xb13"]
            .iter()
            .any(|x| name.contains(x))
    {
        return Some("音频");
    }
    if major == 5 && minor & 16 != 0 || name.contains("keyboard") {
        return Some("键盘");
    }
    if major == 5 && minor & 32 != 0 || name.contains("mouse") {
        return Some("鼠标");
    }
    if major == 5 && [1, 2].contains(&(minor & 15))
        || name.contains("controller")
        || name.contains("gamepad")
    {
        return Some("手柄");
    }
    if name.contains("watch") {
        return Some("手表");
    }
    None
}

pub fn scan() -> Vec<Device> {
    let mut devices = BTreeMap::new();
    unsafe {
        let search = BLUETOOTH_DEVICE_SEARCH_PARAMS {
            dwSize: size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
            fReturnAuthenticated: 1,
            fReturnRemembered: 1,
            fReturnConnected: 1,
            ..zeroed()
        };
        let mut info = BLUETOOTH_DEVICE_INFO {
            dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
            ..zeroed()
        };
        let iterator = BluetoothFindFirstDevice(&search, &mut info);
        if !iterator.is_null() {
            loop {
                let address = info.Address.Anonymous.ullLong;
                let name = hid::text(&info.szName);
                if let Some(kind) = kind(info.ulClassofDevice, &name) {
                    let mut device = Device::new(format!("BT:{address:012X}"), name, kind, "蓝牙");
                    device.aliases.push(format!("{}/{}", device.id, kind));
                    device.connected = info.fConnected != 0;
                    devices.insert(address, device);
                }
                if BluetoothFindNextDevice(iterator, &mut info) == 0 {
                    break;
                }
            }
            BluetoothFindDeviceClose(iterator);
        }
    }
    let _ = add_ble(&mut devices);
    let levels = cached_properties(&devices);
    let mut gatt_budget = 2;
    for (address, device) in &mut devices {
        device.battery = levels.get(address).copied();
        if device.battery.is_none() && device.connected && device.kind != "手柄" && gatt_budget > 0
        {
            gatt_budget -= 1;
            device.battery = cached_gatt(*address);
        }
    }
    devices.into_values().collect()
}
