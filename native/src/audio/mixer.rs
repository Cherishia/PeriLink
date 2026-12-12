use super::{com_string, endpoints, enumerator, Endpoint};
use std::{collections::BTreeMap, ffi::c_void, mem::MaybeUninit, path::Path, ptr::null};
use windows::{
    core::{
        Error, IInspectable, IInspectable_Vtbl, Interface, Param, Result, GUID, HRESULT, HSTRING,
    },
    Win32::{
        Media::Audio::{
            eCapture, eCommunications, eConsole, eMultimedia, eRender, AudioSessionStateActive,
            AudioSessionStateExpired, EDataFlow, ERole, IAudioSessionControl2,
            IAudioSessionManager2, ISimpleAudioVolume, DEVINTERFACE_AUDIO_CAPTURE,
            DEVINTERFACE_AUDIO_RENDER,
        },
        System::Com::CLSCTX_ALL,
    },
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

#[derive(Debug)]
pub struct Application {
    pub key: String,
    pub name: String,
    pub volume: u8,
    pub muted: bool,
    pub can_route: bool,
    pub output: Option<String>,
    pub input: Option<String>,
}

#[derive(Debug)]
pub struct Mix {
    pub applications: Vec<Application>,
    pub endpoints: Vec<Endpoint>,
    pub feedback: Option<String>,
}

#[derive(Clone)]
pub enum MixAction {
    Read,
    Volume(String, u8),
    Mute(String, bool),
    Route {
        app: String,
        capture: bool,
        endpoint: Option<String>,
    },
}

struct Session {
    pid: u32,
    active: bool,
    default_device: bool,
    control: ISimpleAudioVolume,
}

#[derive(Default)]
struct Group {
    name: String,
    sessions: Vec<Session>,
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buffer = [0; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) != 0;
        CloseHandle(handle);
        ok.then(|| String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

fn application_name(path: &str, display: Option<String>, pid: u32) -> String {
    let stem = Path::new(path).file_stem().and_then(|s| s.to_str());
    match stem.map(str::to_ascii_lowercase).as_deref() {
        Some("steam" | "steamwebhelper") => "Steam".into(),
        Some("msedge") => "Microsoft Edge".into(),
        Some("cloudmusic") => "网易云音乐".into(),
        Some("oopz") => "Oopz".into(),
        _ => display
            .filter(|name| !name.trim().is_empty() && !name.starts_with('@'))
            .or_else(|| stem.map(str::to_owned))
            .unwrap_or_else(|| format!("应用 {pid}")),
    }
}

pub fn mix(action: MixAction) -> Result<Mix> {
    let endpoints = endpoints()?;
    let source = enumerator()?;
    let policy = Policy::open().ok();
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let mut paths = BTreeMap::new();
    for output in endpoints.iter().filter(|endpoint| !endpoint.capture) {
        let sessions = unsafe {
            source
                .GetDevice(&HSTRING::from(&output.id))
                .and_then(|device| device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                .and_then(|manager| manager.GetSessionEnumerator())
        };
        let Ok(sessions) = sessions else { continue };
        for index in 0..unsafe { sessions.GetCount().unwrap_or_default() } {
            let Some((session, state, control)) = (|| unsafe {
                let session = sessions
                    .GetSession(index)?
                    .cast::<IAudioSessionControl2>()?;
                let state = session.GetState()?;
                let control = session.cast::<ISimpleAudioVolume>()?;
                Ok::<_, Error>((session, state, control))
            })()
            .ok() else {
                continue;
            };
            if state == AudioSessionStateExpired {
                continue;
            }
            let system = unsafe { session.IsSystemSoundsSession().0 == 0 };
            let pid = if system {
                0
            } else {
                unsafe { session.GetProcessId().unwrap_or_default() }
            };
            if !system && pid == 0 {
                continue;
            }
            let path = paths.entry(pid).or_insert_with(|| process_path(pid));
            let key = if system {
                "system".into()
            } else if let Some(path) = path {
                path.to_lowercase()
            } else {
                format!("pid:{pid}")
            };
            let group = groups.entry(key).or_default();
            if group.name.is_empty() {
                group.name = if system {
                    "系统声音".into()
                } else {
                    let display = unsafe { session.GetDisplayName() }
                        .ok()
                        .and_then(|s| com_string(s).ok());
                    application_name(path.as_deref().unwrap_or_default(), display, pid)
                };
            }
            group.sessions.push(Session {
                pid,
                active: state == AudioSessionStateActive,
                default_device: output.default,
                control,
            });
        }
    }
    let feedback = apply(&groups, &endpoints, policy.as_ref(), action);
    let mut applications: Vec<_> = groups
        .into_iter()
        .filter_map(|(key, group)| unsafe {
            let session = group
                .sessions
                .iter()
                .max_by_key(|s| (s.active, s.default_device))?;
            let volume = (session.control.GetMasterVolume().ok()? * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8;
            let muted = group
                .sessions
                .iter()
                .all(|s| s.control.GetMute().is_ok_and(|value| value.as_bool()));
            let route = |flow| {
                policy
                    .as_ref()?
                    .get(session.pid, flow, eMultimedia)
                    .ok()
                    .and_then(|id| endpoint_from_policy(&id))
            };
            Some(Application {
                key,
                name: group.name,
                volume,
                muted,
                can_route: session.pid != 0 && policy.is_some(),
                output: (session.pid != 0).then(|| route(eRender)).flatten(),
                input: (session.pid != 0).then(|| route(eCapture)).flatten(),
            })
        })
        .collect();
    applications.sort_by_cached_key(|app| {
        (
            app.key != "system",
            app.name.to_lowercase(),
            app.key.clone(),
        )
    });
    Ok(Mix {
        applications,
        endpoints,
        feedback,
    })
}

fn apply(
    groups: &BTreeMap<String, Group>,
    endpoints: &[Endpoint],
    policy: Option<&Policy>,
    action: MixAction,
) -> Option<String> {
    let key = match &action {
        MixAction::Read => return None,
        MixAction::Volume(key, _) | MixAction::Mute(key, _) | MixAction::Route { app: key, .. } => {
            key
        }
    };
    let Some(group) = groups.get(key) else {
        return Some("应用的音频会话已结束".into());
    };
    if let MixAction::Route {
        capture, endpoint, ..
    } = action
    {
        let Some(policy) = policy else {
            return Some("请在 Windows 音量混合器切换设备".into());
        };
        if endpoint.as_ref().is_some_and(|id| {
            !endpoints
                .iter()
                .any(|item| item.capture == capture && item.id == *id)
        }) {
            return Some("所选音频设备已断开".into());
        }
        let flow = if capture { eCapture } else { eRender };
        let id = endpoint.map_or_else(HSTRING::new, |id| policy_endpoint(&id, capture));
        let mut pids: Vec<_> = group
            .sessions
            .iter()
            .map(|session| session.pid)
            .filter(|&pid| pid != 0)
            .collect();
        pids.sort_unstable();
        pids.dedup();
        return match policy.route(&pids, flow, &id) {
            Ok(()) => Some("已保存 · 重新打开音频时生效".into()),
            Err(_) => Some("切换未完成 · 可在 Windows 音量混合器中重试".into()),
        };
    }
    let failures = group
        .sessions
        .iter()
        .filter(|session| unsafe {
            match action {
                MixAction::Volume(_, value) => session
                    .control
                    .SetMasterVolume(f32::from(value.min(100)) / 100.0, null()),
                MixAction::Mute(_, muted) => session.control.SetMute(muted, null()),
                _ => unreachable!(),
            }
            .is_err()
        })
        .count();
    (failures != 0).then(|| "部分音频会话已结束，请重试".into())
}

const POLICY_PREFIX: &str = r"\\?\SWD#MMDEVAPI#";

fn policy_endpoint(id: &str, capture: bool) -> HSTRING {
    let interface = if capture {
        DEVINTERFACE_AUDIO_CAPTURE
    } else {
        DEVINTERFACE_AUDIO_RENDER
    };
    HSTRING::from(format!("{POLICY_PREFIX}{id}#{{{interface:?}}}"))
}

fn endpoint_from_policy(value: &HSTRING) -> Option<String> {
    let value = value.to_string_lossy();
    (!value.is_empty()).then(|| {
        if value
            .get(..POLICY_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(POLICY_PREFIX))
        {
            value[POLICY_PREFIX.len()..]
                .split('#')
                .next()
                .unwrap_or_default()
                .to_owned()
        } else {
            value
        }
    })
}

// AudioPolicyConfig is a private WinRT interface. Activate only its known IIDs.
// ABI slot layout is documented in EarTrumpet's MMDeviceAPI interop definitions.
#[repr(C)]
struct PolicyVtable {
    base: IInspectable_Vtbl,
    preceding_methods: [usize; 19],
    set: unsafe extern "system" fn(
        *mut c_void,
        u32,
        EDataFlow,
        ERole,
        MaybeUninit<HSTRING>,
    ) -> HRESULT,
    get: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut HSTRING) -> HRESULT,
}

type ActivateFactory = unsafe extern "system" fn(
    class: MaybeUninit<HSTRING>,
    iid: *const GUID,
    factory: *mut *mut c_void,
) -> HRESULT;

struct Policy(IInspectable);

impl Policy {
    fn open() -> Result<Self> {
        let class = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        let get_factory: ActivateFactory = unsafe {
            let dll = GetModuleHandleW(windows::core::w!("combase.dll").as_ptr());
            if dll.is_null() {
                return Err(Error::from_win32());
            }
            let address = GetProcAddress(dll, c"RoGetActivationFactory".as_ptr().cast())
                .ok_or_else(Error::from_win32)?;
            std::mem::transmute(address)
        };
        let activate = |iid| unsafe {
            let mut factory = std::ptr::null_mut();
            get_factory(Param::<HSTRING>::param(&class).abi(), &iid, &mut factory).ok()?;
            Ok(Self(IInspectable::from_raw(factory)))
        };
        activate(GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324))
            .or_else(|_| activate(GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258)))
    }

    fn vtable(&self) -> &PolicyVtable {
        unsafe { &**self.0.as_raw().cast::<*const PolicyVtable>() }
    }

    fn get(&self, pid: u32, flow: EDataFlow, role: ERole) -> Result<HSTRING> {
        let mut value = HSTRING::new();
        let result = unsafe { (self.vtable().get)(self.0.as_raw(), pid, flow, role, &mut value) };
        if result.0 == 0x80070490u32 as i32 {
            return Ok(HSTRING::new());
        }
        result.ok()?;
        Ok(value)
    }

    fn set(&self, pid: u32, flow: EDataFlow, role: ERole, value: &HSTRING) -> Result<()> {
        unsafe {
            (self.vtable().set)(
                self.0.as_raw(),
                pid,
                flow,
                role,
                Param::<HSTRING>::param(value).abi(),
            )
            .ok()
        }
    }

    fn route(&self, pids: &[u32], flow: EDataFlow, endpoint: &HSTRING) -> Result<()> {
        let mut changes = Vec::new();
        for &pid in pids {
            for role in [eMultimedia, eConsole, eCommunications] {
                let previous = self.get(pid, flow, role)?;
                if previous != *endpoint {
                    changes.push((pid, role, previous));
                }
            }
        }
        for (index, &(pid, role, _)) in changes.iter().enumerate() {
            if let Err(error) = self.set(pid, flow, role, endpoint) {
                for (pid, role, previous) in &changes[..index] {
                    let _ = self.set(*pid, flow, *role, previous);
                }
                return Err(error);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn policy_endpoint_round_trip() {
    let id = "{0.0.0.00000000}.{abcd}";
    let render = policy_endpoint(id, false);
    assert!(render
        .to_string_lossy()
        .to_lowercase()
        .ends_with("#{e6327cad-dcec-4949-ae8a-991e976a79d2}"));
    assert_eq!(endpoint_from_policy(&render).as_deref(), Some(id));
    let capture = policy_endpoint(id, true);
    assert!(capture
        .to_string_lossy()
        .to_lowercase()
        .ends_with("#{2eef81be-33fa-4800-9670-1cd474972c3f}"));
    assert_eq!(endpoint_from_policy(&HSTRING::new()), None);
}

#[cfg(test)]
#[test]
#[ignore = "requires a real Windows playback endpoint"]
fn live_mix_round_trip_with_a_silent_test_session() -> Result<()> {
    use super::Apartment;
    use windows::Win32::{
        Media::Audio::{
            IAudioClient, IAudioRenderClient, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        },
        System::Com::CoTaskMemFree,
    };

    let _apartment = Apartment::enter()?;
    let pid = std::process::id();
    let key = process_path(pid).unwrap().to_lowercase();
    let device = unsafe { enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole)? };
    let endpoint = super::device_id(&device)?;
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
    unsafe {
        let format = client.GetMixFormat()?;
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, format, None);
        CoTaskMemFree(Some(format.cast()));
        init?;
        let render: IAudioRenderClient = client.GetService()?;
        let frames = client.GetBufferSize()?;
        render.GetBuffer(frames)?;
        render.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
        client.Start()?;
    }
    let result = |action| -> Result<Application> {
        let mix = mix(action)?;
        if let Some(error) = mix.feedback.filter(|text| !text.starts_with("已保存")) {
            return Err(Error::new(HRESULT(0x80004005u32 as i32), error));
        }
        Ok(mix
            .applications
            .into_iter()
            .find(|item| item.key == key)
            .expect("test audio session missing"))
    };
    let initial = result(MixAction::Read)?;
    let volume = result(MixAction::Volume(key.clone(), 23));
    let muted = result(MixAction::Mute(key.clone(), !initial.muted));
    let restored_volume = result(MixAction::Volume(key.clone(), initial.volume));
    let restored_mute = result(MixAction::Mute(key.clone(), initial.muted));
    assert_eq!(volume?.volume, 23);
    assert_ne!(muted?.muted, initial.muted);
    assert_eq!(restored_volume?.volume, initial.volume);
    assert_eq!(restored_mute?.muted, initial.muted);

    let policy = Policy::open()?;
    let inputs = endpoints()?;
    let test_input = inputs.iter().find(|item| item.capture && item.default);
    let test_devices = std::iter::once((eRender, endpoint.as_str()))
        .chain(test_input.map(|item| (eCapture, item.id.as_str())));
    for (flow, endpoint) in test_devices {
        let roles = [eMultimedia, eConsole, eCommunications];
        let previous = roles
            .map(|role| policy.get(pid, flow, role))
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        let routed = result(MixAction::Route {
            app: key.clone(),
            capture: flow == eCapture,
            endpoint: Some(endpoint.into()),
        });
        for (role, value) in roles.into_iter().zip(&previous) {
            policy.set(pid, flow, role, value)?;
        }
        let routed = routed?;
        let selection = if flow == eCapture {
            routed.input
        } else {
            routed.output
        };
        assert!(selection.is_some_and(|id| id.eq_ignore_ascii_case(endpoint)));
        assert_eq!(policy.get(pid, flow, eMultimedia)?, previous[0]);
    }
    unsafe { client.Stop()? };
    Ok(())
}
