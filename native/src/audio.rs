use std::ptr::null;

mod mixer;
pub use mixer::{mix, Mix, MixAction};
use windows::{
    core::{Result, BSTR, HSTRING},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            eCapture, eConsole, eRender, Endpoints::IAudioEndpointVolume, IMMDevice,
            IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_MULTITHREADED, STGM_READ,
        },
    },
};

pub struct Apartment;

impl Apartment {
    pub fn enter() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[derive(Clone, Debug)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub capture: bool,
    pub default: bool,
}

impl Endpoint {
    pub fn device_name(&self) -> &str {
        self.name
            .split_once('(')
            .and_then(|(_, rest)| rest.strip_suffix(')'))
            .unwrap_or(&self.name)
            .trim()
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn device_id(device: &IMMDevice) -> Result<String> {
    com_string(unsafe { device.GetId()? })
}

fn com_string(value: windows::core::PWSTR) -> Result<String> {
    if value.is_null() {
        return Ok(String::new());
    }
    unsafe {
        let text = value.to_string();
        CoTaskMemFree(Some(value.0.cast()));
        text.map_err(Into::into)
    }
}

pub fn endpoints() -> Result<Vec<Endpoint>> {
    unsafe {
        let source = enumerator()?;
        let mut endpoints = Vec::new();
        for (flow, capture) in [(eRender, false), (eCapture, true)] {
            let default = source
                .GetDefaultAudioEndpoint(flow, eConsole)
                .and_then(|device| device_id(&device))
                .ok();
            let collection = source.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            for index in 0..collection.GetCount()? {
                let Ok(device) = collection.Item(index) else {
                    continue;
                };
                let Ok(id) = device_id(&device) else { continue };
                let name = device
                    .OpenPropertyStore(STGM_READ)
                    .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
                    .and_then(|value| BSTR::try_from(&value))
                    .map(|value| value.to_string())
                    .unwrap_or_else(|_| {
                        if capture {
                            "麦克风".into()
                        } else {
                            "音频输出".into()
                        }
                    });
                endpoints.push(Endpoint {
                    default: default.as_ref() == Some(&id),
                    id,
                    name,
                    capture,
                });
            }
        }
        Ok(endpoints)
    }
}

fn volume_interface(id: &str) -> Result<IAudioEndpointVolume> {
    unsafe {
        let device = enumerator()?.GetDevice(&HSTRING::from(id))?;
        if device.GetState()? != DEVICE_STATE_ACTIVE {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(0x8007048f_u32 as i32),
                "音频设备已断开",
            ));
        }
        device.Activate(CLSCTX_ALL, None)
    }
}

pub fn volume(id: &str, next: Option<u8>) -> Result<u8> {
    unsafe {
        let endpoint = volume_interface(id)?;
        if let Some(value) = next {
            endpoint.SetMasterVolumeLevelScalar(f32::from(value.min(100)) / 100.0, null())?;
        }
        Ok((endpoint.GetMasterVolumeLevelScalar()? * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8)
    }
}

pub fn microphone(id: &str, next: Option<bool>) -> Result<bool> {
    unsafe {
        let endpoint = volume_interface(id)?;
        if let Some(value) = next {
            endpoint.SetMute(value, null())?;
        }
        Ok(endpoint.GetMute()?.as_bool())
    }
}
