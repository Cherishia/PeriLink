mod ae_performance;
mod art;
mod dashboard;
mod mapping;
mod mixer;
mod motion;
mod paint;
mod tray_order;
mod update;
use crate::{
    audio,
    devices::{self, Controls, Device, MouseChange},
    settings::{self, Settings},
};
use devices::peripherals::ae64;
use devices::peripherals::{AeLayout, AeMapping, LightChange, RogChange};
use motion::Transition;
use paint::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, RECT, WAIT_FAILED,
        WAIT_OBJECT_0, WPARAM,
    },
    Graphics::Gdi::{
        GetMonitorInfoW, InvalidateRect, MonitorFromPoint, UpdateWindow, ValidateRect, MONITORINFO,
        MONITOR_DEFAULTTONEAREST,
    },
    Media::{timeBeginPeriod, timeEndPeriod},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{
            CancelWaitableTimer, CreateMutexW, CreateWaitableTimerExW, SetWaitableTimer,
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
        },
    },
    UI::{
        HiDpi::{
            GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN,
            VK_ESCAPE, VK_RETURN, VK_TAB, VK_UP,
        },
        Shell::{
            Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
            NOTIFYICONDATAW,
        },
        WindowsAndMessaging::*,
    },
};

const TRAY_EVENT: u32 = WM_APP + 1;
const WORK_EVENT: u32 = WM_APP + 2;
const OPEN_EVENT: u32 = WM_APP + 3;
const OPEN_TRAY_EVENT: u32 = WM_APP + 4;
const MAIN_TITLE: &str = "PeriLink";
const MAIN_MIN_SIZE: (i32, i32) = (425, 448);
const PREFS_MIN_SIZE: (i32, i32) = (446, 423);
const TRAY_TITLE: &str = "PeriLink · 快速控制";
const TRAY_MENU_HEIGHT: i32 = 223;
const MIXER_REFRESH: usize = 26;

fn editor_window_bounds(current: RECT, work: RECT, minimum: (i32, i32), dpi: i32) -> Option<RECT> {
    let grow = |start: i32, end: i32, work_start: i32, work_end: i32, target: i32| {
        let previous = end - start;
        let available = work_end - work_start;
        let margin = 36 * dpi / 96;
        let size = previous.max((target * dpi / 96).min(available - 2 * margin));
        let spare = available - size;
        if spare < 0 {
            return (start, end);
        }
        let inset = margin.min(spare / 2);
        let start =
            (start - (size - previous) / 2).clamp(work_start + inset, work_end - inset - size);
        (start, start + size)
    };
    let (left, right) = grow(
        current.left,
        current.right,
        work.left,
        work.right,
        minimum.0,
    );
    let (top, bottom) = grow(
        current.top,
        current.bottom,
        work.top,
        work.bottom,
        minimum.1,
    );
    (right - left > current.right - current.left || bottom - top > current.bottom - current.top)
        .then_some(RECT {
            left,
            top,
            right,
            bottom,
        })
}

#[cfg(test)]
#[test]
fn editor_growth_leaves_room_around_the_window_at_high_dpi() {
    let work = RECT {
        left: -1280,
        top: 0,
        right: 0,
        bottom: 768,
    };
    let current = RECT {
        left: -800,
        top: 10,
        right: 0,
        bottom: 630,
    };
    let expanded = editor_window_bounds(current, work, (1160, 760), 120).unwrap();
    assert_eq!((expanded.left, expanded.top), (-1235, 45));
    assert_eq!((expanded.right, expanded.bottom), (-45, 723));
    assert!(editor_window_bounds(expanded, work, (1160, 760), 120).is_none());
}

#[derive(Debug, Clone)]
enum Detail {
    Sound {
        volume: Option<u8>,
        mute: Option<bool>,
    },
    Dpi(devices::Dpi),
    Light(devices::peripherals::Lights),
    AeKeys(AeLayout),
    AePerformance(ae64::Snapshot),
    Rog(devices::peripherals::RogState),
    DynamicLed(i32, bool),
    Summary,
}

#[derive(Clone, Debug)]
enum Change {
    Read,
    Volume(u8),
    Mute(bool),
    Mouse(MouseChange),
    Light(u8, LightChange),
    AeKeys(AeMapping),
    AePerformance(ae64::Operation),
    Rog(devices::peripherals::RogChange),
    Led(u8, u8, u8),
}

enum Work {
    Scan,
    Mix(audio::MixAction),
    Control(String, Controls, Change),
    AeTravel(String, String),
}
enum Reply {
    Inventory(Vec<Device>),
    Mix(bool, Result<audio::Mix, String>),
    Control(String, Result<Detail, String>),
    AeTravel(String, Result<Box<ae64::TravelFrame>, String>),
    Update(Result<Option<update::Release>, String>),
    UpdateStaged(Result<(), String>),
}

fn control(controls: Controls, change: Change) -> Result<Detail, String> {
    match controls {
        Controls::Audio { output, input } => {
            let volume = if let Change::Volume(value) = change {
                let endpoint = output.as_ref().ok_or("没有可用的播放端点。")?;
                Some(audio::volume(&endpoint.id, Some(value)).map_err(|e| e.to_string())?)
            } else {
                output.and_then(|endpoint| audio::volume(&endpoint.id, None).ok())
            };
            let mute = if let Change::Mute(muted) = change {
                let endpoint = input.as_ref().ok_or("没有可用的麦克风。")?;
                let actual =
                    audio::microphone(&endpoint.id, Some(muted)).map_err(|e| e.to_string())?;
                if actual != muted {
                    return Err("麦克风状态未能切换，请再试一次。".into());
                }
                Some(actual)
            } else {
                input.and_then(|endpoint| audio::microphone(&endpoint.id, None).ok())
            };
            Ok(Detail::Sound { volume, mute })
        }
        Controls::Mouse { pairing, path } => devices::mouse(
            &pairing,
            &path,
            match change {
                Change::Mouse(n) => Some(n),
                _ => None,
            },
        )
        .map(Detail::Dpi),
        Controls::Keyboard { path } => match change {
            Change::AePerformance(operation) => {
                ae64::performance(&path, operation).map(Detail::AePerformance)
            }
            Change::AeKeys(action) => {
                devices::peripherals::ae64_mapping(&path, action).map(Detail::AeKeys)
            }
            Change::Light(area, action) => {
                devices::peripherals::keyboard_area_change(&path, area, Some(action))
                    .map(Detail::Light)
            }
            _ => devices::peripherals::keyboard_change(&path, None).map(Detail::Light),
        },
        board @ Controls::RogKeyboard { .. } => {
            let action = if let Change::Rog(change) = change {
                Some(change)
            } else {
                None
            };
            devices::peripherals::rog_keyboard(&board, action).map(Detail::Rog)
        }
        Controls::DynamicLighting { path } => {
            let color = if let Change::Led(r, g, b) = change {
                Some((r, g, b))
            } else {
                None
            };
            devices::lighting::set(&path, color)
                .map(|count| Detail::DynamicLed(count, color.is_some()))
        }
        Controls::None => Ok(Detail::Summary),
    }
}

#[derive(Clone)]
enum Action {
    Refresh,
    Main(Option<String>),
    MainSettings,
    Collapse,
    Exit,
    Select(String),
    Pin(String),
    AutomaticTray,
    ResetTrayPosition,
    CheckUpdates,
    Change(String, Change),
    Range(String, RangeControl),
    EditDpi(String, usize),
    DpiValue(u32),
    SaveDpi,
    CancelDpi,
    DpiPresets(String, u8),
    HideDpi(String, usize),
    DetailTab(usize),
    Mapping(mapping::Command),
    Page(MainPage),
    OpenDevice(String),
    Interval(u32),
    HomeScrollTo(i32),
    Appearance(&'static str, usize),
    ThemeColor(Color),
    SettingsTab(usize),
    GitHub,
    ManageCard(String),
    TrayReorder(String, i32),
    OpenColor,
    OpenLightColor(String, u8, usize, Color),
    LightArea(u8),
    AeLayer(u8),
    AePerformance(ae_performance::Command),
    AeSlider(ae64::Field, u16, u16),
    RogLighting(RogLighting),
    RogPreview(String, u8),
    OpenRogColor(String),
    EditHex,
    SaveColor(Color),
    CancelColor,
    ColorArea(BoxRect, bool),
    Minimize,
    Maximize,
    ExpandEditor,
    Mixer(mixer::Command),
    WebDriver(&'static str),
    Startup(bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MainPage {
    Home,
    Details,
    Settings,
    Manage,
    Color,
}

struct DpiEdit {
    device: String,
    stage: usize,
    draft: String,
    replace: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RangeControl {
    Volume,
    MixVolume,
    Brightness(u8),
    Speed(u8),
    RogBrightness,
}

struct RangeDrag {
    id: String,
    area: BoxRect,
    control: RangeControl,
    value: u8,
}

impl RangeDrag {
    fn update(&mut self, x: i32) {
        self.value = ((x - self.area.x) * 100 / self.area.w.max(1)).clamp(0, 100) as u8;
    }
}

#[derive(Clone)]
enum ColorTarget {
    Theme,
    Keyboard(String, u8, usize),
    Rog(String),
}

#[derive(Default)]
struct View {
    selected: Option<String>,
    hits: Vec<(BoxRect, Action)>,
    focus: Option<usize>,
    scroll: i32,
    max_scroll: i32,
}

#[derive(Clone, Copy)]
struct RogLighting {
    mode: u8,
    color: [u8; 3],
    brightness: u8,
    speed: u8,
    changed_color: bool,
}

impl RogLighting {
    fn from_state(state: devices::peripherals::RogState) -> Self {
        let mode = state.mode.min(9);
        state.effect.map_or(
            Self {
                mode,
                color: [239, 245, 255],
                brightness: 50,
                speed: devices::peripherals::ROG_EFFECT_SPEEDS[mode as usize][1],
                changed_color: false,
            },
            |effect| Self {
                mode: effect.mode,
                color: effect.color,
                brightness: effect.brightness,
                speed: effect.speed,
                changed_color: false,
            },
        )
    }
}

struct App {
    main: HWND,
    tray: HWND,
    prefs: HWND,
    icon: HICON,
    icon_hue: Option<Color>,
    frame_timer: Cell<u32>,
    motion_timer: HANDLE,
    next_frame: Cell<Option<Instant>>,
    views: [View; 3],
    devices: Vec<Device>,
    settings: Settings,
    details: HashMap<String, Result<Detail, String>>,
    mic_motion: HashMap<String, (bool, Instant)>,
    pending: Option<String>,
    pending_change: Option<Change>,
    control_reply: Option<(String, String, bool)>,
    scanning: bool,
    tray_reveal_selection: bool,
    tray_menu: bool,
    tray_test_window: bool,
    mixer: mixer::Panel,
    sender: mpsc::Sender<Work>,
    results: mpsc::Receiver<Reply>,
    updates: mpsc::Sender<Reply>,
    available_update: Option<update::Release>,
    update_busy: bool,
    update_status: String,
    notice: String,
    drag: Option<RangeDrag>,
    tray_move: Option<(i32, i32, i32, i32)>,
    tray_drag: Option<tray_order::Drag>,
    tray_rows: tray_order::Rows,
    tray_drop_motion: Option<(usize, BoxRect, Instant)>,
    edit: Option<DpiEdit>,
    detail_tab: usize,
    detail_tab_motion: Option<Transition>,
    light_area: u8,
    ae_layer: u8,
    ae_layout: Option<(String, AeLayout)>,
    ae_performance: ae_performance::Editor,
    ae_slider: Option<ae_performance::Slider>,
    ae_sample_pending: bool,
    ae_workspace_sized: bool,
    editor_restore: Option<RECT>,
    rog_lighting: Option<RogLighting>,
    binding: mapping::Editor,
    main_detail_scroll: i32,
    main_detail_max_scroll: i32,
    ignore_tray_up: bool,
    page: MainPage,
    settings_tab: usize,
    prefs_motion: Option<Transition>,
    prefs_closing: bool,
    prefs_color: bool,
    prefs_placed: bool,
    home_offset: i32,
    home_target: i32,
    home_max: i32,
    carousel: Option<(BoxRect, i32, bool)>,
    moving_carousel: bool,
    card_drag: Option<(String, i32, i32)>,
    pointer: [Option<(i32, i32)>; 3],
    pressed: [Option<(i32, i32)>; 3],
    click_motion: [Option<(BoxRect, Instant)>; 3],
    clock: Instant,
    entered: Instant,
    expanded: Option<Instant>,
    last_scan: Option<String>,
    transitions: HashMap<String, (u8, Instant)>,
    custom_color: [f64; 3],
    color_target: ColorTarget,
    color_hex: Option<String>,
    color_drag: Option<(BoxRect, bool)>,
}

thread_local! {static APP:RefCell<Option<App>>=const {RefCell::new(None)};}

fn window_view(app: &App, window: HWND) -> usize {
    if window == app.prefs {
        2
    } else {
        usize::from(window == app.tray)
    }
}

fn local_time() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| dashboard::clock(621_355_968_000_000_000 + now.as_secs() * 10_000_000))
        .unwrap_or_default()
}

impl App {
    fn color_point(&mut self, r: BoxRect, hue: bool, x: i32, y: i32) {
        self.color_hex = None;
        let u = (f64::from(x - r.x) / f64::from(r.w - 1)).clamp(0.0, 1.0);
        if hue {
            self.custom_color[0] = u;
        } else {
            self.custom_color[1] = u;
            self.custom_color[2] = 1.0 - (f64::from(y - r.y) / f64::from(r.h - 1)).clamp(0.0, 1.0);
        }
        self.invalidate();
    }
    fn elapsed(&self) -> f64 {
        if self.settings.option("eco", 2, 0) == 1 {
            0.0
        } else {
            self.clock.elapsed().as_secs_f64()
        }
    }
    fn page(&mut self, page: MainPage) {
        if page == MainPage::Settings {
            self.open_settings();
            return;
        }
        self.exit_editor_focus();
        self.page = page;
        self.entered = Instant::now();
        self.views[0].scroll = 0;
        self.views[0].focus = None;
        self.notice.clear();
        self.edit = None;
        self.binding.change(mapping::Command::CancelCapture);
        self.ae_performance.cancel_text();
        self.main_detail_scroll = 0;
    }
    fn grow_editor_window(&self, minimum: (i32, i32)) -> Option<RECT> {
        unsafe {
            if IsZoomed(self.main) != 0 {
                return None;
            }
            let mut current: RECT = zeroed();
            if GetWindowRect(self.main, &mut current) == 0 {
                return None;
            }
            let monitor = windows_sys::Win32::Graphics::Gdi::MonitorFromWindow(
                self.main,
                MONITOR_DEFAULTTONEAREST,
            );
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..zeroed()
            };
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return None;
            }
            let dpi = GetDpiForWindow(self.main).max(96) as i32;
            let expanded = editor_window_bounds(current, info.rcWork, minimum, dpi)?;
            self.set_main_bounds(expanded).then_some(current)
        }
    }

    fn set_main_bounds(&self, bounds: RECT) -> bool {
        unsafe {
            SetWindowPos(
                self.main,
                null_mut(),
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) != 0
        }
    }

    fn open_settings(&mut self) {
        unsafe {
            let visible = IsWindowVisible(self.prefs) != 0;
            if !visible {
                self.prefs_color = false;
                if !self.prefs_placed {
                    let mut owner: RECT = zeroed();
                    GetWindowRect(self.main, &mut owner);
                    let mut preferred = self
                        .settings
                        .window_position("settings-position")
                        .unwrap_or((owner.left + 29, owner.top + 12));
                    let monitor = MonitorFromPoint(
                        windows_sys::Win32::Foundation::POINT {
                            x: preferred.0,
                            y: preferred.1,
                        },
                        MONITOR_DEFAULTTONEAREST,
                    );
                    let mut info = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        ..zeroed()
                    };
                    if GetMonitorInfoW(monitor, &mut info) != 0 {
                        let dpi = GetDpiForWindow(self.main).max(96) as i32;
                        let work = info.rcWork;
                        let width = (642 * dpi / 96).min(work.right - work.left);
                        let height = (658 * dpi / 96).min(work.bottom - work.top);
                        preferred.0 = preferred.0.clamp(work.left, work.right - width);
                        preferred.1 = preferred.1.clamp(work.top, work.bottom - height);
                        SetWindowPos(
                            self.prefs,
                            null_mut(),
                            preferred.0,
                            preferred.1,
                            width,
                            height,
                            SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                    self.prefs_placed = true;
                }
            }
            if !visible || self.prefs_closing {
                let now = Instant::now();
                let from = if visible {
                    self.prefs_progress(now)
                } else {
                    0.0
                };
                self.prefs_closing = false;
                self.prefs_motion =
                    (self.elapsed() > 0.0).then(|| Transition::new(from, 1.0, now, 220));
                if !visible {
                    self.pointer[2] = None;
                    self.pressed[2] = None;
                    self.views[2].focus = None;
                    self.views[2].hits.clear();
                    // Give the layered window its first frame before revealing it.
                    self.draw(self.prefs, 2);
                    ShowWindow(self.prefs, SW_SHOW);
                }
            }
            SetForegroundWindow(self.prefs);
        }
        self.sync_motion_timer();
        self.invalidate();
    }

    fn prefs_progress(&self, now: Instant) -> f64 {
        self.prefs_motion
            .as_ref()
            .map_or(1.0, |motion| motion.value(now))
    }

    fn close_settings(&mut self) {
        if self.prefs_closing {
            return;
        }
        self.remember_settings_position();
        self.pointer[2] = None;
        self.pressed[2] = None;
        self.views[2].focus = None;
        self.views[2].hits.clear();
        let now = Instant::now();
        let opacity = self.prefs_progress(now);
        if self.elapsed() == 0.0 || opacity <= 0.02 {
            self.hide_settings();
        } else {
            self.prefs_closing = true;
            self.prefs_motion = Some(Transition::new(opacity, 0.0, now, 150));
        }
    }

    fn hide_settings(&mut self) {
        self.prefs_motion = None;
        self.prefs_closing = false;
        unsafe { ShowWindow(self.prefs, SW_HIDE) };
        self.sync_motion_timer();
    }

    fn color_view(&self, view: usize) -> bool {
        (view == 0 && self.page == MainPage::Color) || (view == 2 && self.prefs_color)
    }

    fn remember_settings_position(&mut self) {
        let mut bounds: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(self.prefs, &mut bounds) } != 0
            && self.settings.window_position("settings-position") != Some((bounds.left, bounds.top))
        {
            if let Err(error) = self.settings.set(
                "settings-position",
                format!("{},{}", bounds.left, bounds.top),
            ) {
                self.notice = error.to_string();
            }
        }
    }
    fn open_device(&mut self, id: Option<String>) {
        self.page(MainPage::Details);
        self.binding = mapping::Editor::default();
        self.detail_tab = 0;
        self.detail_tab_motion = None;
        self.light_area = 0;
        self.ae_layer = 0;
        self.ae_layout = None;
        self.rog_lighting = None;
        self.control_reply = None;
        let selected = id
            .or_else(|| self.views[0].selected.clone())
            .or_else(|| self.devices.first().map(|d| d.id.clone()));
        self.views[0].selected = selected.clone();
        if let Some(id) = selected {
            self.request(id, Change::Read);
        }
    }
    fn apply_chrome(&self) {
        use windows_sys::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        };
        let p = dashboard::palette(&self.settings);
        unsafe {
            for (attribute, value) in [
                (DWMWA_CAPTION_COLOR, p.shell),
                (DWMWA_TEXT_COLOR, p.ink),
                (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32),
            ] {
                DwmSetWindowAttribute(
                    self.main,
                    attribute as u32,
                    (&value as *const u32).cast(),
                    4,
                );
            }
        }
    }
    fn sync_motion_timer(&self) {
        unsafe {
            let eco = self.settings.option("eco", 2, 0) == 1;
            let tray_needs_frames = IsWindowVisible(self.tray) != 0
                && (!self.mixer.open
                    || (!eco && (self.mixer.motion.is_some() || self.click_motion_active(1))));
            let rate = if (IsWindowVisible(self.main) != 0 && IsIconic(self.main) == 0)
                || tray_needs_frames
                || IsWindowVisible(self.prefs) != 0
            {
                if eco {
                    55
                } else {
                    16
                }
            } else {
                0
            };
            let previous = self.frame_timer.replace(rate);
            if previous == rate {
                return;
            }
            if !self.motion_timer.is_null() {
                self.next_frame.set(None);
                if rate == 0 {
                    CancelWaitableTimer(self.motion_timer);
                } else {
                    self.schedule_frame();
                }
                return;
            }
            if previous == 16 {
                timeEndPeriod(1);
            }
            if rate == 16 {
                timeBeginPeriod(1);
            }
            if rate == 0 {
                KillTimer(self.main, 3);
            } else {
                SetTimer(self.main, 3, rate, None);
            }
        }
    }
    fn schedule_frame(&self) {
        let rate = self.frame_timer.get();
        if rate == 0 {
            return;
        }
        let step = if rate == 16 {
            Duration::from_nanos(16_666_667)
        } else {
            Duration::from_millis(u64::from(rate))
        };
        let now = Instant::now();
        let deadline = self.next_frame.get().map_or(now + step, |previous| {
            let next = previous + step;
            if next <= now {
                now + step
            } else {
                next
            }
        });
        self.next_frame.set(Some(deadline));
        let delay = -((deadline - now).as_nanos().div_ceil(100) as i64);
        unsafe {
            SetWaitableTimer(self.motion_timer, &delay, 0, None, null(), 0);
        }
    }

    fn ae_workspace_active(&self) -> bool {
        self.page == MainPage::Details
            && self.detail_tab == 2
            && self.views[0].selected.as_deref() == Some(self.ae_performance.id.as_str())
            && unsafe { GetForegroundWindow() == self.main && IsIconic(self.main) == 0 }
    }

    fn poll_ae_workspace(&mut self, now: Instant, eco: bool) {
        if !self.ae_workspace_active() {
            if self.ae_performance.leave_foreground() {
                unsafe { InvalidateRect(self.main, null(), 0) };
            }
            return;
        }
        if self.pending.is_some() || self.ae_sample_pending {
            return;
        }
        let Some(id) = self.views[0].selected.as_ref() else {
            return;
        };
        if let Some(operation) = self.ae_performance.sync_on_return() {
            self.request(id.clone(), Change::AePerformance(operation));
        } else if self.ae_performance.should_sample(id, now, eco) {
            if let Some(Device {
                controls: Controls::Keyboard { path },
                ..
            }) = self.device(id)
            {
                self.ae_sample_pending = self
                    .sender
                    .send(Work::AeTravel(id.clone(), path.clone()))
                    .is_ok();
            }
        }
    }

    fn animate(&mut self) {
        unsafe {
            let eco = self.settings.option("eco", 2, 0) == 1;
            let now = Instant::now();
            let mixer_changed = self.mixer.motion.is_some();
            if self
                .mixer
                .motion
                .as_ref()
                .is_some_and(|motion| eco || !motion.active(now))
            {
                self.mixer.motion = None;
            }
            let mixer_click_changed = self.mixer.open && self.click_motion[1].is_some();
            if mixer_click_changed && !self.click_motion_active(1) {
                self.click_motion[1] = None;
            }
            self.poll_ae_workspace(now, eco);
            let prefs_changed = self.prefs_motion.is_some();
            if self
                .prefs_motion
                .as_ref()
                .is_some_and(|motion| eco || !motion.active(now))
            {
                if self.prefs_closing {
                    self.hide_settings();
                } else {
                    self.prefs_motion = None;
                }
            }
            let detail_changed = self.detail_tab_motion.is_some();
            if self
                .detail_tab_motion
                .as_ref()
                .is_some_and(|motion| eco || !motion.active(now))
            {
                self.detail_tab_motion = None;
            }
            let tray_motion = self.tray_drop_motion.map(|(view, _, _)| view);
            if self
                .tray_drop_motion
                .is_some_and(|(_, _, at)| eco || at.elapsed() >= Duration::from_millis(180))
            {
                self.tray_drop_motion = None;
            }
            if let Some(view) = self.tray_drag.as_ref().map(|drag| drag.view) {
                let hwnd = if view == 1 { self.tray } else { self.prefs };
                let mut client: RECT = zeroed();
                if let Some((_, y)) =
                    self.pointer[view].filter(|_| GetClientRect(hwnd, &mut client) != 0)
                {
                    let height = client.bottom * 96 / GetDpiForWindow(hwnd).max(96) as i32;
                    let (top, bottom) = if view == 1 {
                        (60, height - 41)
                    } else {
                        (53, height - 17)
                    };
                    let delta = if (top..top + 22).contains(&y) {
                        -7
                    } else if (bottom - 22..bottom).contains(&y) {
                        7
                    } else {
                        0
                    };
                    let window = &mut self.views[view];
                    let scroll = (window.scroll + delta).clamp(0, window.max_scroll);
                    if scroll != window.scroll {
                        window.scroll = scroll;
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            }
            if IsWindowVisible(self.main) != 0 && IsIconic(self.main) == 0 {
                let before = self.home_offset;
                if self.home_target != self.home_offset && self.page == MainPage::Home {
                    self.home_target = self.home_target.clamp(0, self.home_max);
                    let delta = self.home_target - self.home_offset;
                    self.home_offset += if eco {
                        delta
                    } else {
                        (delta.abs() / 5).max(1) * delta.signum()
                    };
                }
                if (!eco
                    && (self.page == MainPage::Home
                        || self.entered.elapsed().as_millis() < 250
                        || detail_changed
                        || self.binding.animating()
                        || self.click_motion_active(0)
                        || (self.page == MainPage::Details && self.views[0].selected.as_ref()
                            .and_then(|id|self.details.get(id)).is_some_and(|detail| matches!(detail,Ok(Detail::Light(lights)) if (lights.zones != 0 && lights.selected == 0) || lights.decoration.as_ref().is_some_and(|zone| zone.zones != 0 && zone.selected == 0))))
                        || self
                            .mic_motion
                            .values()
                            .any(|(_, at)| at.elapsed().as_millis() < 165)))
                    || before != self.home_offset
                {
                    InvalidateRect(self.main, null(), 0);
                }
            }
            if IsWindowVisible(self.tray) != 0
                && !eco
                && (!self.mixer.open || mixer_changed || mixer_click_changed)
            {
                InvalidateRect(self.tray, null(), 0);
            }
            if self.mixer.open && (mixer_changed || mixer_click_changed) {
                self.sync_motion_timer();
            }
            if IsWindowVisible(self.prefs) != 0
                && (prefs_changed
                    || tray_motion == Some(2)
                    || (!eco && (self.settings_tab == 0 || self.click_motion_active(2))))
            {
                InvalidateRect(self.prefs, null(), 0);
            }
        }
    }
    fn sync_icon(&mut self) {
        let look = dashboard::palette(&self.settings);
        if self.icon_hue == Some(look.hue) {
            return;
        }
        let icon = unsafe { create_icon(look.hue) };
        if !icon.is_null() {
            unsafe {
                self.set_window_icon(icon);
                let item = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.main,
                    uID: 1,
                    uFlags: NIF_ICON,
                    hIcon: icon,
                    ..zeroed()
                };
                Shell_NotifyIconW(NIM_MODIFY, &item);
                DestroyIcon(std::mem::replace(&mut self.icon, icon));
            }
            self.icon_hue = Some(look.hue);
        }
    }

    unsafe fn set_window_icon(&self, icon: HICON) {
        for window in [self.main, self.prefs] {
            for kind in [ICON_SMALL, ICON_BIG] {
                SendMessageW(window, WM_SETICON, kind as usize, icon as isize);
            }
        }
    }
    fn set_appearance(&mut self, key: &str, value: impl ToString) {
        if let Err(error) = self.settings.set(key, value) {
            self.notice = error.to_string();
        }
        if key == "tray-limit" {
            self.reconcile_tray();
        }
        self.apply_chrome();
        if key == "color" {
            self.sync_icon();
        }
        self.sync_motion_timer();
    }
    fn slide_home(&mut self, x: i32, y: i32) {
        if let Some((track, thumb, vertical)) = self.carousel {
            let (point, span) = if vertical {
                (y - track.y, track.h)
            } else {
                (x - track.x, track.w)
            };
            let travel = (span - thumb).max(1);
            self.home_offset = self.home_max * ((point - thumb / 2).clamp(0, travel)) / travel;
            self.home_target = self.home_offset;
            self.invalidate();
        }
    }
    fn drop_card(&mut self, id: &str, x: i32, y: i32, origin: (i32, i32)) {
        if (origin.0 - x).abs() + (origin.1 - y).abs() < 6 {
            self.act(0, Action::ManageCard(id.into()));
            return;
        }
        let Some(source) = self.device(id).cloned() else {
            return;
        };
        let mut area: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(self.main, &mut area);
        }
        let dpi = unsafe { GetDpiForWindow(self.main) }.max(96) as i32;
        let width = area.right * 96 / dpi;
        if y < 98 || y >= area.bottom * 96 / dpi - 21 || x < 26 || x > width - 26 {
            return;
        }
        let visible = x < width / 2;
        let placed = self.views[0]
            .hits
            .iter()
            .filter_map(|(r, action)| {
                let Action::ManageCard(target) = action else {
                    return None;
                };
                let target = self.device(target)?;
                (target.id != id && self.settings.shows_card(target) == visible)
                    .then_some((r, target))
            })
            .min_by_key(|(r, _)| (r.y + r.h / 2 - y).abs())
            .map(|(r, target)| (r.y + r.h / 2 < y, target.clone()));
        let result = self.settings.set_visible(&source, visible);
        if let Err(error) = result {
            self.notice = error.to_string();
            return;
        }
        if let Some((after, target)) = placed {
            if let Err(error) = self
                .settings
                .move_card(&source, &target, after, &self.devices)
            {
                self.notice = error.to_string();
            }
        }
        self.invalidate();
    }
    fn invalidate(&self) {
        unsafe {
            InvalidateRect(self.main, null(), 0);
            InvalidateRect(self.tray, null(), 0);
            InvalidateRect(self.prefs, null(), 0);
        }
    }
    fn refresh(&mut self) {
        if !self.scanning {
            self.scanning = self.sender.send(Work::Scan).is_ok();
            self.notice.clear();
        }
        self.invalidate();
    }
    fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }
    fn dpi_mask(&self, device: &Device, slots: usize) -> u8 {
        let all = (1u8 << slots) - 1;
        self.settings
            .value(&format!("dpi-presets-{}", device.pin()))
            .and_then(|s| s.parse::<u8>().ok())
            .map(|mask| mask & all)
            .filter(|mask| *mask != 0)
            .unwrap_or(all)
    }
    fn show_detail_control(&mut self, bottom: i32) {
        let mut client: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(self.main, &mut client);
        }
        let height = (client.bottom - client.top) * 96
            / unsafe { GetDpiForWindow(self.main) }.max(96) as i32;
        let view = (height - 226).max(1);
        self.main_detail_scroll = self.main_detail_scroll.max((bottom - view).max(0));
    }
    fn request(&mut self, id: String, change: Change) {
        if self.pending.is_some() {
            return;
        }
        let Some(device) = self.device(&id) else {
            return;
        };
        if self
            .sender
            .send(Work::Control(
                id.clone(),
                device.controls.clone(),
                change.clone(),
            ))
            .is_ok()
        {
            self.control_reply = None;
            self.notice.clear();
            self.pending = Some(id);
            self.pending_change = Some(change);
        }
        self.invalidate();
    }
    fn request_mix(&mut self, action: audio::MixAction) {
        let write = !matches!(action, audio::MixAction::Read);
        if self.mixer.open
            && !self.mixer.writing
            && (write || !self.mixer.reading)
            && self.sender.send(Work::Mix(action)).is_ok()
        {
            if write {
                self.mixer.writing = true;
            } else {
                self.mixer.reading = true;
            }
        }
    }

    fn close_mixer(&mut self) {
        if self.mixer.open {
            self.mixer.open = false;
            self.mixer.picker = None;
            self.mixer.feedback = None;
            self.mixer.motion = None;
            self.mixer.data = None;
            self.mixer.error = None;
            self.views[1].scroll = 0;
            self.views[1].focus = None;
            unsafe { KillTimer(self.main, MIXER_REFRESH) };
        }
    }

    fn mixer_action(&mut self, command: mixer::Command) {
        match command {
            mixer::Command::Open => {
                self.mixer.backdrop_time = self.elapsed();
                self.mixer.open = true;
                self.mixer.list_scroll = 0;
                self.views[1].scroll = 0;
                self.resize_tray(false);
                self.request_mix(audio::MixAction::Read);
                unsafe { SetTimer(self.main, MIXER_REFRESH, 1800, None) };
            }
            mixer::Command::Back => {
                if self.mixer.picker.take().is_some() {
                    self.views[1].scroll = self.mixer.list_scroll;
                    self.move_mixer_list(-7.0);
                } else {
                    self.close_mixer();
                    self.tray_reveal_selection = true;
                    self.resize_tray(false);
                }
            }
            mixer::Command::Pick(key, capture) => {
                if self.mixer.picker.is_none() {
                    self.mixer.list_scroll = self.views[1].scroll;
                }
                self.mixer.picker = Some((key, capture));
                self.views[1].scroll = 0;
                self.move_mixer_list(7.0);
            }
            mixer::Command::Change(action) => {
                self.mixer.feedback = None;
                self.request_mix(action);
            }
        }
        self.views[1].focus = None;
        self.sync_motion_timer();
    }

    fn move_mixer_list(&mut self, from: f64) {
        self.mixer.motion =
            (self.elapsed() > 0.0).then(|| Transition::new(from, 0.0, Instant::now(), 160));
        self.sync_motion_timer();
    }

    fn replies(&mut self) {
        let mut full_update = false;
        while let Ok(reply) = self.results.try_recv() {
            full_update |= !matches!(&reply, Reply::AeTravel(..) | Reply::Mix(..));
            match reply {
                Reply::Mix(write, result) => {
                    if write {
                        self.mixer.writing = false;
                    } else {
                        self.mixer.reading = false;
                        if self.mixer.writing {
                            continue;
                        }
                    }
                    if !self.mixer.open {
                        continue;
                    }
                    match result {
                        Ok(mut data) => {
                            if self.mixer.data.is_none() {
                                self.move_mixer_list(7.0);
                            }
                            if let Some(text) = data.feedback.take() {
                                self.mixer.feedback = Some((text, Instant::now()));
                            }
                            self.mixer.data = Some(data);
                            self.mixer.error = None;
                        }
                        Err(error) => {
                            self.mixer.data = None;
                            self.mixer.error = Some(format!("无法读取应用音频 · {error}"));
                        }
                    }
                    unsafe { InvalidateRect(self.tray, null(), 0) };
                }
                Reply::Inventory(devices) => {
                    let now = Instant::now();
                    for next in &devices {
                        if let (Some(old), Some(value)) = (
                            self.device(&next.id).and_then(|old| old.battery),
                            next.battery,
                        ) {
                            if old != value {
                                self.transitions.insert(next.id.clone(), (old, now));
                            }
                        }
                    }
                    self.transitions
                        .retain(|_, (_, at)| at.elapsed().as_secs_f64() < 0.53);
                    self.last_scan = Some(format!("扫描于 {}", local_time()));
                    self.devices = devices;
                    self.scanning = false;
                    if self.page != MainPage::Details
                        && self.views[0]
                            .selected
                            .as_ref()
                            .is_none_or(|id| self.device(id).is_none())
                    {
                        self.views[0].selected = self.devices.first().map(|d| d.id.clone());
                    }
                    if unsafe { IsWindowVisible(self.tray) } != 0 {
                        self.resize_tray(false);
                    }
                }
                Reply::Control(id, detail) => {
                    self.pending = None;
                    let applied = self.pending_change.take();
                    if matches!(applied, Some(Change::AePerformance(_))) {
                        if self.ae_performance.id == id {
                            let result = match detail {
                                Ok(Detail::AePerformance(snapshot)) => Ok(snapshot),
                                Err(message) => Err(message),
                                _ => Err("键盘没有返回性能参数。".into()),
                            };
                            if result.is_ok()
                                && matches!(
                                    applied,
                                    Some(Change::AePerformance(ae64::Operation::Apply { .. }))
                                )
                            {
                                self.control_reply =
                                    Some((id, "已保存并读回板载参数".into(), true));
                                unsafe { SetTimer(self.main, 25, 2600, None) };
                            }
                            self.ae_performance.receive(result);
                        }
                        continue;
                    }
                    if let Some(change) = applied.filter(|c| {
                        !matches!(
                            c,
                            Change::Read
                                | Change::AeKeys(AeMapping::Read(_))
                                | Change::Rog(RogChange::Preview(_))
                        )
                    }) {
                        let outcome = match &detail {
                            Err(error) => (error.clone(), false),
                            Ok(_) => match change {
                                Change::Mouse(MouseChange::Level(_, value)) => {
                                    if self.edit.as_ref().is_some_and(|edit| edit.device == id) {
                                        self.edit = None;
                                    }
                                    (format!("已读回 {value} DPI"), true)
                                }
                                Change::Mouse(MouseChange::Bind(..)) => {
                                    ("映射已写入并读回".into(), true)
                                }
                                Change::Rog(devices::peripherals::RogChange::Bind {
                                    source,
                                    target,
                                    profile,
                                }) => {
                                    let saved = self
                                        .device(&id)
                                        .map(|d| mapping::storage_key(d, profile, source));
                                    let saved = saved.map(|key| self.settings.set(&key, target));
                                    if let Some(Err(error)) = saved {
                                        (format!("设备已应答 · {error}"), false)
                                    } else {
                                        ("键盘已应答 · 记录已保存".into(), true)
                                    }
                                }
                                Change::Rog(RogChange::Debounce { ms, profile }) => {
                                    let key = self
                                        .device(&id)
                                        .map(|d| format!("debounce-{}-{profile}", d.pin()));
                                    let saved = key.map(|key| self.settings.set(&key, ms));
                                    if let Some(Err(error)) = saved {
                                        (format!("夜魔已应答 · {error}"), false)
                                    } else {
                                        (format!("夜魔已应答 · {ms} ms"), true)
                                    }
                                }
                                Change::Rog(..) => {
                                    self.rog_lighting = None;
                                    ("灯效已读回并保存".into(), true)
                                }
                                Change::Light(..) => ("灯光设置已读回".into(), true),
                                Change::AeKeys(..) => ("按键映射已读回".into(), true),
                                Change::Mute(true) => ("麦克风已关闭".into(), true),
                                Change::Mute(false) => ("麦克风已打开".into(), true),
                                Change::Volume(_) => match &detail {
                                    Ok(Detail::Sound {
                                        volume: Some(actual),
                                        ..
                                    }) => (format!("音量 {actual}%"), true),
                                    _ => ("没有读回音量。".into(), false),
                                },
                                _ => ("设置已应用".into(), true),
                            },
                        };
                        if outcome.1 && self.views[0].selected.as_deref() == Some(id.as_str()) {
                            use mapping::Source;
                            match change {
                                Change::Mouse(MouseChange::Bind(slot, target)) => {
                                    self.binding.saved(Source::Mouse(slot), target)
                                }
                                Change::AeKeys(AeMapping::Bind {
                                    row, col, target, ..
                                }) => self.binding.saved(Source::Ae(row, col), target),
                                Change::Rog(RogChange::Bind { source, target, .. }) => {
                                    self.binding.saved(Source::Rog(source), target)
                                }
                                _ => {}
                            }
                        }
                        self.control_reply = Some((id.clone(), outcome.0, outcome.1));
                        if outcome.1 {
                            unsafe { SetTimer(self.main, 25, 2600, None) };
                        }
                    }
                    if let (
                        Some(Ok(Detail::Sound {
                            mute: Some(before), ..
                        })),
                        Ok(Detail::Sound {
                            mute: Some(after), ..
                        }),
                    ) = (self.details.get(&id), &detail)
                    {
                        if before != after {
                            self.mic_motion
                                .insert(id.clone(), (*before, Instant::now()));
                        }
                    }
                    if let Err(error) = &detail {
                        if self.details.get(&id).is_some_and(Result::is_ok)
                            && self
                                .control_reply
                                .as_ref()
                                .is_none_or(|(device, _, _)| device != &id)
                        {
                            self.control_reply = Some((id.clone(), error.clone(), false));
                        }
                    }
                    match detail {
                        Ok(Detail::AeKeys(layout)) => self.ae_layout = Some((id, layout)),
                        _ if detail.is_ok()
                            || !self.details.get(&id).is_some_and(Result::is_ok) =>
                        {
                            self.details.insert(id, detail);
                        }
                        _ => {}
                    }
                }
                Reply::AeTravel(id, frame) => {
                    self.ae_sample_pending = false;
                    if self.ae_workspace_active() && self.ae_performance.receive_sample(&id, frame)
                    {
                        unsafe { InvalidateRect(self.main, null(), 0) };
                    }
                }
                Reply::Update(result) => {
                    self.update_busy = false;
                    self.update_status = match result {
                        Ok(Some(release)) => {
                            let message = format!("发现新版 {}", release.tag);
                            self.available_update = Some(release);
                            message
                        }
                        Ok(None) => "已是最新版本".into(),
                        Err(error) => error,
                    };
                }
                Reply::UpdateStaged(result) => {
                    self.update_busy = false;
                    match result {
                        Ok(()) => unsafe { PostQuitMessage(0) },
                        Err(error) => self.update_status = error,
                    }
                }
            }
        }
        if !full_update {
            return;
        }
        let selected = self
            .views
            .iter()
            .zip([self.main, self.tray])
            .enumerate()
            .filter(|(i, (_, h))| {
                (*i == 1 || self.page == MainPage::Details) && unsafe { IsWindowVisible(*h) } != 0
            })
            .map(|(_, pair)| pair)
            .flat_map(|(v, _)| v.selected.iter())
            .find(|id| !self.details.contains_key(*id))
            .cloned();
        if let Some(id) = selected {
            self.request(id, Change::Read);
        }
        self.invalidate();
    }
    fn act(&mut self, view: usize, action: Action) {
        match action {
            Action::Refresh => {
                if let Some(id) = self.views[view].selected.clone() {
                    self.details.remove(&id);
                }
                self.refresh();
            }
            Action::Main(selection) => {
                self.raise_main();
                if selection.is_some() {
                    self.open_device(selection)
                } else {
                    self.page(MainPage::Home)
                }
            }
            Action::Collapse if view == 2 => self.close_settings(),
            Action::Collapse => unsafe {
                if view == 0 && IsWindowVisible(self.prefs) != 0 {
                    self.remember_settings_position();
                    self.hide_settings();
                }
                if view == 1 {
                    self.close_mixer();
                }
                ShowWindow([self.main, self.tray][view], SW_HIDE);
                self.sync_motion_timer();
            },
            Action::MainSettings => {
                self.act(view, Action::Main(None));
                self.page(MainPage::Settings);
            }
            Action::Exit => unsafe {
                if IsWindowVisible(self.prefs) != 0 {
                    self.remember_settings_position();
                }
                PostQuitMessage(0);
            },
            Action::Select(id) => {
                if view == 0 {
                    self.edit = None;
                    self.main_detail_scroll = 0;
                }
                let v = &mut self.views[view];
                if view == 1 && v.selected.as_ref() == Some(&id) {
                    v.selected = None;
                    self.expanded = None;
                } else {
                    v.selected = Some(id.clone());
                    if view == 1 {
                        self.expanded = Some(Instant::now());
                    }
                    self.request(id, Change::Read);
                }
                if view == 1 {
                    self.tray_reveal_selection = true;
                    self.resize_tray(false);
                }
            }
            Action::Pin(id) => {
                if let Some(device) = self.device(&id).cloned() {
                    self.notice = self
                        .settings
                        .toggle_pin(&device)
                        .map(|_| "托盘选择已保存".into())
                        .unwrap_or_else(|e| e.to_string());
                    self.reconcile_tray();
                }
            }
            Action::AutomaticTray => {
                self.notice = self
                    .settings
                    .automatic_tray()
                    .err()
                    .map_or_else(String::new, |e| e.to_string());
                self.reconcile_tray();
            }
            Action::ResetTrayPosition => {
                self.notice = self
                    .settings
                    .reset_tray_position()
                    .err()
                    .map_or_else(String::new, |e| e.to_string());
                if unsafe { IsWindowVisible(self.tray) } != 0 {
                    self.resize_tray(true);
                }
            }
            Action::CheckUpdates => {
                if self.update_busy {
                    return;
                }
                let release = self.available_update.take();
                self.update_status = if release.is_some() {
                    "正在下载并验证"
                } else {
                    "正在检查更新"
                }
                .into();
                self.update_busy = true;
                let sender = self.updates.clone();
                let target = self.main as usize;
                thread::spawn(move || {
                    let reply = if let Some(release) = release {
                        Reply::UpdateStaged(update::download(release))
                    } else {
                        let _com = audio::Apartment::enter().ok();
                        Reply::Update(update::check())
                    };
                    if sender.send(reply).is_ok() {
                        unsafe {
                            PostMessageW(target as HWND, WORK_EVENT, 0, 0);
                        }
                    }
                });
            }
            Action::Change(id, change) => self.request(id, change),
            Action::Mixer(command) => self.mixer_action(command),
            Action::Range(..) => {}
            Action::EditDpi(id, stage) => {
                if let Some(Ok(Detail::Dpi(dpi))) = self.details.get(&id) {
                    if let Some((x, _)) = dpi.levels.get(stage) {
                        let bottom = self.device(&id).map_or(0, |d| {
                            self.dpi_mask(d, dpi.levels.len()).count_ones() as i32 * 44 + 166
                        });
                        if self
                            .edit
                            .as_ref()
                            .is_some_and(|e| e.stage == stage && e.device == id)
                        {
                            self.edit.as_mut().unwrap().replace = true;
                            return;
                        }
                        self.edit = Some(DpiEdit {
                            device: id,
                            stage,
                            draft: x.to_string(),
                            replace: true,
                        });
                        self.notice.clear();
                        self.control_reply = None;
                        self.show_detail_control(bottom);
                    }
                }
            }
            Action::DpiValue(value) => {
                if let Some(edit) = self.edit.as_mut() {
                    edit.draft = value.to_string();
                    edit.replace = true;
                }
                self.notice.clear();
            }
            Action::SaveDpi => {
                if let Some(edit) = &self.edit {
                    let valid = edit
                        .draft
                        .parse::<u32>()
                        .ok()
                        .filter(|v| (100..=42000).contains(v) && *v % 50 == 0);
                    if let Some(value) = valid {
                        self.notice.clear();
                        self.request(
                            edit.device.clone(),
                            Change::Mouse(MouseChange::Level(edit.stage, value)),
                        );
                    } else {
                        self.notice = "DPI 请输入 100–42000 之间的 50 的倍数。".into();
                    }
                }
            }
            Action::CancelDpi => {
                self.edit = None;
                self.notice.clear();
            }
            Action::HideDpi(id, stage) => {
                let Some(device) = self.device(&id) else {
                    return;
                };
                let Some(Ok(Detail::Dpi(state))) = self.details.get(&id) else {
                    return;
                };
                let mask = self.dpi_mask(device, state.levels.len()) & !(1 << stage);
                if self.pending.is_none() && mask != 0 {
                    self.edit = None;
                    self.act(view, Action::DpiPresets(id, mask));
                }
            }
            Action::DpiPresets(id, mask) => {
                if self.pending.is_some() || mask == 0 {
                    return;
                }
                if let Some(key) = self.device(&id).map(|d| format!("dpi-presets-{}", d.pin())) {
                    let previous = self
                        .settings
                        .value(&key)
                        .and_then(|v| v.parse::<u8>().ok())
                        .unwrap_or(0xff);
                    match self.settings.set(&key, mask) {
                        Ok(()) => {
                            let added = mask & !previous;
                            self.control_reply = Some((
                                id.clone(),
                                if added != 0 {
                                    "档位已添加"
                                } else {
                                    "档位已移除"
                                }
                                .into(),
                                true,
                            ));
                            if let Some(Ok(Detail::Dpi(state))) = self.details.get(&id) {
                                if mask & (1 << state.stage) == 0 {
                                    self.request(
                                        id.clone(),
                                        Change::Mouse(MouseChange::Stage(
                                            mask.trailing_zeros() as usize
                                        )),
                                    );
                                }
                            }
                            if added != 0 {
                                self.act(
                                    view,
                                    Action::EditDpi(id, added.trailing_zeros() as usize),
                                );
                            }
                        }
                        Err(error) => self.notice = error.to_string(),
                    }
                }
            }
            Action::DetailTab(tab) => {
                if self.detail_tab == tab {
                    return;
                }
                let now = Instant::now();
                let from = self.tab_position(now);
                self.exit_editor_focus();
                self.detail_tab_motion =
                    (self.elapsed() > 0.0).then(|| Transition::new(from, tab as f64, now, 210));
                self.detail_tab = tab;
                self.entered = now;
                self.main_detail_scroll = 0;
                self.main_detail_max_scroll = 0;
                self.views[0].focus = None;
                self.views[0].hits.retain(|(_, action)| {
                    !matches!(action, Action::Change(..) | Action::Range(..))
                });
                self.edit = None;
                self.binding.change(mapping::Command::Back);
                self.ae_performance.cancel_text();
                self.control_reply = None;
                if tab == 1 {
                    if let Some(id) = self.views[0].selected.clone().filter(|id| {
                        self.device(id)
                            .is_some_and(|d| matches!(d.controls, Controls::Keyboard { .. }))
                    }) {
                        self.binding = mapping::Editor::default();
                        self.request(id, Change::AeKeys(AeMapping::Read(self.ae_layer)));
                    }
                }
                if tab == 2
                    && self.views[0]
                        .selected
                        .as_ref()
                        .and_then(|id| self.device(id))
                        .is_some_and(|device| matches!(device.controls, Controls::Keyboard { .. }))
                {
                    if !self.ae_workspace_sized {
                        self.ae_workspace_sized = true;
                        self.grow_editor_window((950, 640));
                    }
                    if self.views[0].selected.as_deref() != Some(self.ae_performance.id.as_str()) {
                        self.act(view, Action::AePerformance(ae_performance::Command::Reload));
                    }
                }
            }
            Action::AePerformance(command) => {
                if self.pending.is_some() || self.page != MainPage::Details || self.detail_tab != 2
                {
                    return;
                }
                let Some(id) = self.views[0].selected.clone().filter(|id| {
                    self.device(id)
                        .is_some_and(|device| matches!(device.controls, Controls::Keyboard { .. }))
                }) else {
                    return;
                };
                if self.ae_performance.id != id {
                    self.ae_performance = ae_performance::Editor::default();
                    self.ae_performance.id = id.clone();
                }
                if let Some(operation) = self.ae_performance.command(command, &mut self.settings) {
                    self.request(id, Change::AePerformance(operation));
                }
            }
            Action::AeSlider(..) => {}
            Action::AeLayer(layer) => {
                if self.pending.is_none() {
                    if let Some(id) = self.views[0].selected.clone() {
                        self.ae_layer = layer;
                        self.binding.reset_source();
                        self.request(id, Change::AeKeys(AeMapping::Read(layer)));
                    }
                }
            }
            Action::LightArea(area) => {
                self.light_area = area;
                self.main_detail_scroll = 0;
            }
            Action::RogLighting(lighting) => self.rog_lighting = Some(lighting),
            Action::RogPreview(id, mode) => {
                if self.pending.is_none() {
                    self.rog_lighting = None;
                    self.request(id, Change::Rog(RogChange::Preview(mode)));
                }
            }
            Action::Mapping(command) => self.mapping_action(command),
            Action::Page(page) => self.page(page),
            Action::OpenDevice(id) => self.open_device(Some(id)),
            Action::Interval(sec) => match self.settings.interval(sec) {
                Ok(()) => unsafe {
                    SetTimer(self.main, 1, sec * 1000, None);
                },
                Err(error) => self.notice = error.to_string(),
            },
            Action::OpenColor => {
                if self.page == MainPage::Color {
                    self.page(MainPage::Details);
                }
                self.custom_color = dashboard::to_hsv(dashboard::palette(&self.settings).hue);
                self.color_target = ColorTarget::Theme;
                self.color_hex = None;
                self.prefs_color = true;
                self.views[2].focus = None;
            }
            Action::OpenLightColor(id, area, slot, color) => {
                self.prefs_color = false;
                self.custom_color = dashboard::to_hsv(color);
                self.color_target = ColorTarget::Keyboard(id, area, slot);
                self.color_hex = None;
                self.page(MainPage::Color);
            }
            Action::OpenRogColor(id) => {
                self.prefs_color = false;
                let [r, g, b] = self
                    .rog_lighting
                    .map_or([239, 245, 255], |draft| draft.color);
                self.custom_color = dashboard::to_hsv(rgb(r, g, b));
                self.color_target = ColorTarget::Rog(id);
                self.color_hex = None;
                self.page(MainPage::Color);
            }
            Action::EditHex => self.color_hex = Some(String::new()),
            Action::SaveColor(default) => {
                let color = match self.color_hex.as_deref() {
                    Some(text) if !text.is_empty() => {
                        let Some(value) = dashboard::parse_hex(text) else {
                            self.notice = "请输入 6 位十六进制颜色".into();
                            self.invalidate();
                            return;
                        };
                        value
                    }
                    _ => default,
                };
                let [r, g, b] = [color as u8, (color >> 8) as u8, (color >> 16) as u8];
                match self.color_target.clone() {
                    ColorTarget::Theme => {
                        self.set_appearance("color", dashboard::hex(color));
                        self.prefs_color = false;
                    }
                    ColorTarget::Keyboard(id, area, slot) => {
                        self.open_device_for_change(
                            id,
                            Change::Light(area, LightChange::Color(slot, [r, g, b])),
                        );
                    }
                    ColorTarget::Rog(id) => {
                        let Some(Ok(Detail::Rog(state))) = self.details.get(&id) else {
                            return;
                        };
                        let mut draft = self
                            .rog_lighting
                            .unwrap_or_else(|| RogLighting::from_state(*state));
                        draft.color = [r, g, b];
                        draft.changed_color = true;
                        self.rog_lighting = Some(draft);
                        self.page(MainPage::Details);
                    }
                }
            }
            Action::CancelColor => {
                if matches!(self.color_target, ColorTarget::Theme) {
                    self.prefs_color = false;
                } else {
                    self.page(MainPage::Details);
                }
            }
            Action::ColorArea(_, _) => {}
            Action::Appearance(key, value) => {
                if key == "home-count" {
                    self.home_offset = 0;
                    self.home_target = 0;
                }
                self.set_appearance(key, value);
            }
            Action::HomeScrollTo(offset) => self.home_target = offset.clamp(0, self.home_max),
            Action::ThemeColor(color) => {
                self.set_appearance("color", dashboard::hex(color));
            }
            Action::SettingsTab(tab) => {
                self.settings_tab = tab;
                self.views[2].scroll = 0;
            }
            Action::GitHub => unsafe {
                let url = devices::hid::wide("https://github.com/Cherishia/PeriLink");
                windows_sys::Win32::UI::Shell::ShellExecuteW(
                    self.main,
                    null(),
                    url.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                );
            },
            Action::WebDriver(url) => unsafe {
                let url = devices::hid::wide(url);
                windows_sys::Win32::UI::Shell::ShellExecuteW(
                    self.main,
                    null(),
                    url.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                );
            },
            Action::Startup(on) => match settings::set_startup(on) {
                Ok(()) => self.notice.clear(),
                Err(error) => self.notice = error.to_string(),
            },
            Action::Minimize => unsafe {
                PostMessageW(self.main, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
            },
            Action::Maximize => unsafe {
                let command = if IsZoomed(self.main) != 0 {
                    SC_RESTORE
                } else {
                    SC_MAXIMIZE
                };
                PostMessageW(self.main, WM_SYSCOMMAND, command as usize, 0);
            },
            Action::ExpandEditor => {
                if self.editor_restore.is_some() {
                    self.exit_editor_focus();
                } else {
                    self.editor_restore = self.grow_editor_window((1160, 760));
                }
            }
            Action::ManageCard(id) => {
                if let Some(device) = self.device(&id).cloned() {
                    if let Err(error) = self
                        .settings
                        .set_visible(&device, !self.settings.shows_card(&device))
                    {
                        self.notice = error.to_string();
                    }
                }
            }
            Action::TrayReorder(..) => {}
        }
        self.invalidate();
    }
    fn raise_main(&self) {
        unsafe {
            ShowWindow(self.tray, SW_HIDE);
            if IsIconic(self.main) != 0 {
                ShowWindow(self.main, SW_RESTORE);
            } else {
                ShowWindow(self.main, SW_SHOW);
            }
            SetForegroundWindow(self.main);
        }
        self.sync_motion_timer();
        self.invalidate();
    }

    fn tray_list(&self) -> Vec<&Device> {
        self.settings.tray(&self.devices)
    }
    fn open_device_for_change(&mut self, id: String, change: Change) {
        self.page(MainPage::Details);
        self.views[0].selected = Some(id.clone());
        self.request(id, change);
    }
    fn reconcile_tray(&mut self) {
        if self.views[1]
            .selected
            .as_ref()
            .is_some_and(|id| !self.tray_list().iter().any(|d| &d.id == id))
        {
            self.views[1].selected = None;
            self.expanded = None;
        }
        self.views[1].scroll = 0;
        if unsafe { IsWindowVisible(self.tray) } != 0 {
            self.resize_tray(false);
        }
    }
    fn resize_tray(&self, position: bool) {
        if self.tray_move.is_some() {
            return;
        }
        unsafe {
            let mut point = zeroed();
            GetCursorPos(&mut point);
            let saved = (!self.tray_menu)
                .then(|| self.settings.tray_position())
                .flatten();
            if let Some((x, y)) = saved {
                point.x = x;
                point.y = y;
            }
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..zeroed()
            };
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return;
            }
            let work = info.rcWork;
            let dpi = GetDpiForWindow(self.tray).max(96) as i32;
            let devices = self.tray_list();
            let expansion = devices
                .iter()
                .find(|d| Some(&d.id) == self.views[1].selected.as_ref())
                .map_or(0, |d| tray_extension(d));
            let usable_height = (work.bottom - work.top) * 96 / dpi;
            let ceiling = (usable_height * 72 / 100)
                .max(200)
                .min((usable_height - 16).max(72));
            let rows = devices.len().max(1) as i32;
            let height = if self.tray_menu {
                TRAY_MENU_HEIGHT * dpi / 96
            } else if self.mixer.open {
                486.min(ceiling) * dpi / 96
            } else {
                (112 + rows * 62 + expansion).min(ceiling) * dpi / 96
            };
            let width = ((if self.tray_menu { 238 } else { 432 }) * dpi / 96)
                .min((work.right - work.left - 16).max(100));
            let mut old: RECT = zeroed();
            GetWindowRect(self.tray, &mut old);
            let (x, y) = if position {
                saved
                    .or_else(|| {
                        (!self.tray_menu)
                            .then(|| self.settings.legacy_tray_position())
                            .flatten()
                            .map(|(x, y)| {
                                (
                                    work.left
                                        + (f64::from(work.right - work.left - width) * x).round()
                                            as i32,
                                    work.top
                                        + (f64::from(work.bottom - work.top - height) * y).round()
                                            as i32,
                                )
                            })
                    })
                    .unwrap_or((point.x - width + 30, work.bottom - height - 10))
            } else {
                (old.left, old.bottom - height)
            };
            SetWindowPos(
                self.tray,
                HWND_TOPMOST,
                x.clamp(work.left, (work.right - width).max(work.left)),
                y.clamp(work.top, (work.bottom - height).max(work.top)),
                width,
                height,
                SWP_NOACTIVATE,
            );
        }
    }
    fn show_tray(&mut self, menu: bool) {
        self.close_mixer();
        unsafe {
            let visible = IsWindowVisible(self.tray) != 0;
            if visible && self.tray_menu == menu {
                ShowWindow(self.tray, SW_HIDE);
            } else {
                self.tray_menu = menu;
                self.reconcile_tray();
                self.tray_reveal_selection = true;
                self.resize_tray(true);
                ShowWindow(self.tray, SW_SHOW);
                SetForegroundWindow(self.tray);
                if let Some(id) = self.views[1].selected.clone() {
                    self.request(id, Change::Read);
                }
                self.invalidate();
            }
        }
        self.sync_motion_timer();
    }
    fn draw(&mut self, hwnd: HWND, view: usize) {
        let Some(mut canvas) = (unsafe { Canvas::start(hwnd, dashboard::palette(&self.settings)) })
        else {
            return;
        };
        canvas.pointer = self.pointer[view];
        canvas.pressed = self.pressed[view];
        let mut hits = Vec::new();
        let max = if view == 2 {
            self.draw_preferences(&mut canvas, &mut hits)
        } else if view == 0 {
            let material = self.settings.option("material", 3, 2);
            let time = self.elapsed();
            let pointer = self.pointer[view]
                .filter(|_| time > 0.0 && self.settings.option("glass", 2, 1) == 1);
            let fullscreen = unsafe { IsZoomed(hwnd) } != 0;
            let edge = rect(0, 0, canvas.width, canvas.height);
            let radius = if fullscreen { 0 } else { 11 };
            canvas.clip_round(edge, radius, || {
                dashboard::backdrop(
                    &canvas,
                    rect(0, 0, canvas.width, canvas.height),
                    material,
                    self.settings.option("backdrop", 7, 0),
                    time,
                    pointer,
                )
            });
            if !fullscreen {
                canvas.outline(
                    rect(0, 0, canvas.width, canvas.height),
                    radius,
                    canvas.look.line,
                    1,
                );
            }
            self.title_bar(&canvas, &mut hits);
            let title_hits = hits.len();
            let max = match self.page {
                MainPage::Home => {
                    dashboard::draw(self, &canvas, &mut hits);
                    0
                }
                MainPage::Details => self.draw_main(&canvas, &mut hits),
                MainPage::Color => {
                    dashboard::color_picker(self, &canvas, &mut hits);
                    0
                }
                MainPage::Manage => {
                    let progress = if time == 0.0 {
                        1.0
                    } else {
                        (self.entered.elapsed().as_secs_f64() / 0.22).clamp(0.0, 1.0)
                    };
                    let shift = (15.0 * (1.0 - progress).powi(3)).round() as i32;
                    let mut max = 0;
                    canvas.offset(0, shift, || {
                        max = dashboard::manage(self, &canvas, &mut hits)
                    });
                    for (r, _) in &mut hits[title_hits..] {
                        r.y += shift;
                    }
                    max
                }
                MainPage::Settings => unreachable!("settings has its own window"),
            };
            max
        } else {
            self.draw_tray(&canvas, &mut hits)
        };
        if let Some(focus) = self.views[view].focus.and_then(|n| hits.get(n)) {
            canvas.line(
                &[
                    (focus.0.x, focus.0.y + focus.0.h - 2),
                    (focus.0.x + focus.0.w, focus.0.y + focus.0.h - 2),
                ],
                canvas.look.accent,
                1,
            );
        }
        if view != 2 {
            self.draw_click_motion(&canvas, view, &hits);
        }
        self.views[view].hits = hits;
        self.views[view].max_scroll = max;
        self.views[view].scroll = self.views[view].scroll.min(max);
    }
    fn title_bar(&self, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>) {
        let p = c.look;
        c.text(rect(16, 0, 124, 32), "PeriLink", 1, p.ink, false);
        for i in 0..3 {
            let r = rect(c.width - 141 + i * 46, 1, 45, 30);
            let hover = self.pointer[0].is_some_and(|(x, y)| r.contains(x, y));
            if hover {
                c.rounded(
                    r,
                    6,
                    if i == 2 {
                        mix(p.tint, rgb(226, 94, 112), 0.37)
                    } else {
                        p.tint
                    },
                    None,
                );
            }
            let x = r.x + 22;
            let y = r.y + 15;
            match i {
                0 => c.line(&[(x - 5, y), (x + 5, y)], p.ink, 1),
                1 => c.outline(rect(x - 5, y - 5, 10, 10), 0, p.ink, 1),
                _ => {
                    c.line(&[(x - 5, y - 5), (x + 5, y + 5)], p.ink, 1);
                    c.line(&[(x + 5, y - 5), (x - 5, y + 5)], p.ink, 1);
                }
            }
            hits.push((
                r,
                [Action::Minimize, Action::Maximize, Action::Collapse][i as usize].clone(),
            ));
        }
    }
    fn draw_rog_performance(
        &self,
        c: &Canvas,
        hits: &mut Vec<(BoxRect, Action)>,
        r: BoxRect,
        device: &Device,
        state: devices::peripherals::RogState,
    ) -> i32 {
        let p = c.look;
        c.rounded(rect(r.x, r.y, r.w, 112), 19, p.card, Some(p.line));
        let x = r.x + 13;
        let w = r.w - 26;
        let value = self
            .settings
            .value(&format!("debounce-{}-{}", device.pin(), state.profile))
            .and_then(|value| value.parse::<u8>().ok());
        c.text(rect(x, r.y + 10, w - 124, 30), "去抖时间", 3, p.ink, false);
        let detail = value.map_or_else(
            || "板载档位无法读回".into(),
            |ms| format!("PeriLink 记录 · {ms} ms"),
        );
        c.text(rect(x, r.y + 39, w, 20), &detail, 1, p.muted, false);
        let step = w / 6;
        for (i, ms) in [15, 20, 25, 30, 35, 40].into_iter().enumerate() {
            dashboard::choice(
                c,
                hits,
                rect(x + i as i32 * step, r.y + 68, step - 5, 30),
                &format!("{ms} ms"),
                value == Some(ms),
                Action::Change(
                    device.id.clone(),
                    Change::Rog(RogChange::Debounce {
                        ms,
                        profile: state.profile,
                    }),
                ),
            );
        }
        r.y + 119
    }

    fn light_range(
        &self,
        c: &Canvas,
        hits: &mut Vec<(BoxRect, Action)>,
        r: BoxRect,
        device: &Device,
        label: &str,
        current: u8,
        control: RangeControl,
    ) {
        let p = c.look;
        let area = rect(r.x + 48, r.y, r.w - 95, r.h);
        let value = self
            .drag
            .as_ref()
            .filter(|drag| drag.id == device.id && drag.control == control)
            .map_or(current, |drag| drag.value);
        c.text(rect(r.x, r.y, 41, r.h), label, 2, p.ink, false);
        c.text(
            rect(r.x + r.w - 44, r.y, 44, r.h),
            &format!("{value}%"),
            2,
            p.accent,
            true,
        );
        let fill = area.w * i32::from(value) / 100;
        let center = r.y + r.h / 2;
        c.rounded(rect(area.x, center - 3, area.w, 6), 3, p.line, None);
        c.rounded(rect(area.x, center - 3, fill, 6), 3, p.accent, None);
        c.rounded(
            rect(area.x + fill - 7, center - 7, 14, 14),
            7,
            p.sheet,
            Some(p.accent),
        );
        hits.push((area, Action::Range(device.id.clone(), control)));
    }

    fn exit_editor_focus(&mut self) {
        self.binding.unfocus();
        if let Some(bounds) = self.editor_restore.take() {
            if unsafe { IsZoomed(self.main) == 0 && IsIconic(self.main) == 0 } {
                self.set_main_bounds(bounds);
            }
        }
    }

    fn mapping_action(&mut self, command: mapping::Command) {
        use mapping::Command as C;
        if mapping::active(self).is_none()
            && !(self.binding.focused() && matches!(command, C::Focus))
        {
            return;
        }
        match command {
            C::Focus => {
                if self.binding.focused() {
                    self.exit_editor_focus();
                } else {
                    self.editor_restore = self.grow_editor_window((1160, 760));
                    self.binding.focus();
                }
            }
            C::Apply => {
                if let Some((id, change)) = mapping::apply(self) {
                    self.binding.change(C::Apply);
                    self.request(id, change);
                }
            }
            _ if self.pending.as_deref() == self.views[0].selected.as_deref()
                && self.pending.is_some() => {}
            C::Source(_) | C::Choose(_) | C::Restore(_) => {
                self.control_reply = None;
                self.binding.change(command);
            }
            _ => self.binding.change(command),
        }
        self.main_detail_scroll = 0;
        self.views[0].focus = None;
    }

    fn click_motion_active(&self, view: usize) -> bool {
        self.click_motion[view].is_some_and(|(_, at)| at.elapsed().as_millis() < 150)
    }

    fn draw_click_motion(&self, c: &Canvas, view: usize, hits: &[(BoxRect, Action)]) {
        if self.elapsed() == 0.0 {
            return;
        }
        if let Some((previous, at)) = self.click_motion[view] {
            let remaining = (1. - at.elapsed().as_secs_f64() / 0.15).max(0.);
            if remaining == 0. {
                return;
            }
            if hits.iter().any(|(r, _)| {
                (r.x, r.y, r.w, r.h) == (previous.x, previous.y, previous.w, previous.h)
            }) {
                let inset = (remaining * 2.).round() as i32;
                let r = rect(
                    previous.x + inset,
                    previous.y + inset,
                    previous.w - inset * 2,
                    previous.h - inset * 2,
                );
                c.translucent(r, 11, c.look.accent, (remaining * 27.).round() as u8, None);
            }
        }
    }

    fn tab_position(&self, now: Instant) -> f64 {
        self.detail_tab_motion
            .as_ref()
            .filter(|_| self.elapsed() > 0.0)
            .map_or(self.detail_tab as f64, |motion| motion.value(now))
    }

    fn tray_dragging(&self, view: usize, id: &str) -> bool {
        self.tray_drag
            .as_ref()
            .is_some_and(|drag| drag.view == view && drag.source == id)
    }

    fn draw_tray_drop(&self, view: usize, c: &Canvas, hits: &[(BoxRect, Action)]) {
        if let Some(drag) = self.tray_drag.as_ref().filter(|drag| drag.view == view) {
            if let Some((_, marker, _)) =
                self.pointer[view].and_then(|(x, y)| drag.target(hits, x, y))
            {
                c.translucent(
                    rect(marker.x + 4, marker.y - 1, marker.w - 8, 5),
                    3,
                    c.look.accent,
                    57,
                    None,
                );
                c.rounded(
                    rect(marker.x + 4, marker.y, marker.w - 8, 3),
                    2,
                    c.look.accent,
                    None,
                );
            }
        }
        if let Some((_, marker, at)) = self.tray_drop_motion.filter(|(owner, _, _)| *owner == view)
        {
            let alpha = (1.0 - (at.elapsed().as_secs_f64() / 0.18).min(1.0)) * 215.0;
            c.translucent(
                rect(marker.x + 4, marker.y, marker.w - 8, 3),
                2,
                c.look.accent,
                alpha as u8,
                None,
            );
        }
    }

    fn drop_tray_card(&mut self, drag: tray_order::Drag, x: i32, y: i32) {
        let target = if drag.view == 1 {
            self.tray_rows
                .release(&drag, x, y, Instant::now())
                .map(|(id, after)| (id, None, after))
        } else {
            drag.target(&self.views[drag.view].hits, x, y)
                .map(|(id, marker, after)| (id.to_owned(), Some(marker), after))
        };
        if let Some((target, marker, after)) = target {
            if let (Some(source), Some(target)) = (self.device(&drag.source), self.device(&target))
            {
                let result = self.settings.move_tray_card(
                    &source.clone(),
                    &target.clone(),
                    after,
                    &self.devices,
                );
                if let Err(error) = result {
                    self.notice = format!("托盘排序保存失败 · {error}");
                } else {
                    self.notice.clear();
                    self.tray_drop_motion =
                        marker.map(|marker| (drag.view, marker, Instant::now()));
                }
                self.invalidate();
            }
        }
    }

    fn draw_preferences(&mut self, c: &mut Canvas, hits: &mut Vec<(BoxRect, Action)>) -> i32 {
        let edge = rect(0, 0, c.width, c.height);
        let progress = self.prefs_progress(Instant::now());
        c.window_alpha = (progress * 255.0).round().max(1.0) as u8;
        let shift = ((1.0 - progress) * 11.0).round() as i32;
        let time = self.elapsed();
        let pointer =
            self.pointer[2].filter(|_| time > 0.0 && self.settings.option("glass", 2, 1) == 1);
        let mut max = 0;
        c.clip_round(edge, 24, || {
            dashboard::backdrop(
                c,
                edge,
                self.settings.option("material", 3, 2),
                self.settings.option("backdrop", 7, 0),
                time,
                pointer,
            );
            c.translucent(
                edge,
                0,
                c.look.sheet,
                if self.settings.option("material", 3, 2) == 2 {
                    168
                } else {
                    255
                },
                None,
            );
            c.offset(0, shift, || {
                if self.prefs_color {
                    dashboard::color_picker(self, c, hits);
                    max = self.views[2].max_scroll;
                } else {
                    max = dashboard::settings(self, c, hits);
                }
            });
            for (r, _) in hits.iter_mut() {
                r.y += shift;
            }
            if self.prefs_closing || progress < 0.35 {
                hits.clear();
            } else {
                hits.retain(|(r, _)| r.y + r.h <= c.height);
            }
            self.draw_click_motion(c, 2, hits);
            self.draw_tray_drop(2, c, hits);
        });
        c.outline(edge, 24, c.look.line, 1);
        max
    }

    fn draw_main(&mut self, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>) -> i32 {
        let p = c.look;
        let x = 22;
        let width = c.width - x * 2;
        if self.binding.focused() {
            if let Some((device, surface)) = mapping::active(self) {
                let y = 40;
                c.text(rect(x, y, width, 35), &device.name, 3, p.ink, false);
                let viewport = rect(x, y + 41, width, c.height - y - 57);
                let content = rect(
                    x,
                    viewport.y - self.main_detail_scroll,
                    width - 9,
                    viewport.h,
                );
                let start = hits.len();
                let mut end = content.y;
                c.clip(viewport, || {
                    end = mapping::draw(self, c, hits, content, device, surface)
                });
                self.finish_detail_content(c, hits, viewport, start, end, 0);
                return 0;
            }
        }
        let glass = self.settings.option("material", 3, 2) == 2;
        c.translucent(
            rect(x, 42, width, 76),
            22,
            p.card,
            if glass { 231 } else { 255 },
            Some(p.line),
        );
        dashboard::chip(
            c,
            hits,
            rect(x + 15, 64, 65, 32),
            "‹ 返回",
            1,
            Action::Page(MainPage::Home),
        );
        let selected = self.views[0]
            .selected
            .as_ref()
            .and_then(|id| self.device(id));
        let Some(device) = selected else {
            c.text(
                rect(x + 93, 53, width - 110, 44),
                "设备已断开",
                3,
                p.ink,
                false,
            );
            return 0;
        };
        let name = if device.name == "XB13" {
            "SRS-XB13"
        } else {
            &device.name
        };
        let labels = detail_labels(device);
        let active = self.detail_tab.min(labels.len().saturating_sub(1));
        let battery_tab = labels.get(active) == Some(&"电量");
        let audio_tabs = labels.first() == Some(&"声音");
        c.text(rect(x + 93, 53, width - 161, 30), name, 3, p.ink, false);
        c.text(
            rect(x + 93, 81, width - 161, 20),
            &format!(
                "{} · {}{}",
                art::category(device),
                device.link,
                device
                    .battery
                    .filter(|_| !audio_tabs)
                    .map_or_else(String::new, |n| format!(" · {n}%"))
            ),
            0,
            p.muted,
            false,
        );
        let icon = rect(x + width - 60, 57, 44, 44);
        c.rounded(icon, 14, p.tint, None);
        art::device(c, device, rect(icon.x + 7, icon.y + 7, 30, 30), p.accent);
        let rail = width >= 1030 && labels.len() > 1;
        let (content_x, content_width, top) =
            self.draw_device_navigation(c, hits, x, width, labels, rail);
        let ae_panel = active == 2 && matches!(device.controls, Controls::Keyboard { .. });
        let bottom = c.height - if ae_panel { 55 } else { 49 };
        if ae_panel {
            ae_performance::footer(
                self,
                c,
                hits,
                rect(content_x, bottom + 7, content_width, 39),
            );
        }
        let pending = self.pending.as_deref() == Some(&device.id);
        let mapping = mapping::active(self);
        let message = if pending {
            Some(("正在与设备通信…", false, true))
        } else {
            self.control_reply
                .as_ref()
                .filter(|(id, _, _)| id == &device.id)
                .map(|(_, msg, ok)| (msg.as_str(), *ok, false))
        };
        if let Some((label, ok, wait)) =
            message.filter(|_| !battery_tab && !ae_panel && mapping.is_none())
        {
            let ink = if wait {
                p.accent
            } else if ok {
                p.energy(100).0
            } else {
                p.energy(10).0
            };
            let badge = rect(content_x, bottom + 7, content_width, 29);
            c.rounded(badge, 9, mix(p.card, ink, 0.12), None);
            c.text(
                rect(badge.x + 8, badge.y, badge.w - 16, badge.h),
                label,
                0,
                ink,
                false,
            );
        }
        let remaining = if self.elapsed() == 0.0 {
            0.0
        } else {
            (1.0 - (self.entered.elapsed().as_secs_f64() / 0.22).min(1.0)).powi(3)
        };
        let shift = (10.0 * remaining).round() as i32;
        let content = rect(
            content_x,
            top - self.main_detail_scroll,
            content_width - 9,
            bottom - top,
        );
        let viewport = rect(content_x, top, content_width, bottom - top);
        let start = hits.len();
        let mut end = top;
        c.clip(viewport, || {
            c.fade(viewport, (1.0 - 0.53 * remaining) as f32, || {
                c.offset(0, shift, || {
                    let detail = self.details.get(&device.id);
                    end = match (detail, labels.is_empty(), active) {
                        _ if mapping.is_some() => {
                            let (device, surface) = mapping.unwrap();
                            mapping::draw(self, c, hits, content, device, surface)
                        }
                        _ if ae_panel => ae_performance::draw(self, c, hits, content),
                        (Some(Ok(Detail::Rog(state))), false, 2) => {
                            self.draw_rog_performance(c, hits, content, device, *state)
                        }
                        _ if battery_tab => content.y,
                        _ => self.draw_detail(c, hits, content, device, false),
                    };
                    if battery_tab || (labels.is_empty() && device.battery.is_some()) {
                        dashboard::battery_summary(c, rect(content.x, end, content.w, 94), device);
                        let chart = (content.h - 110).clamp(164, 230);
                        dashboard::battery_history(
                            c,
                            rect(content.x, end + 105, content.w, chart),
                            viewport,
                            shift,
                            &device.recent_battery,
                        );
                        end += 105 + chart;
                    }
                    if !self.notice.is_empty() {
                        c.text(
                            rect(content_x + 10, end + 6, content_width - 20, 27),
                            &self.notice,
                            1,
                            p.muted,
                            false,
                        );
                        end += 33;
                    }
                });
            })
        });
        self.finish_detail_content(c, hits, viewport, start, end, shift);
        0
    }

    fn finish_detail_content(
        &mut self,
        c: &Canvas,
        hits: &mut Vec<(BoxRect, Action)>,
        viewport: BoxRect,
        start: usize,
        end: i32,
        shift: i32,
    ) {
        let top = viewport.y;
        let bottom = top + viewport.h;
        let mut actions = hits.split_off(start);
        for (r, _) in &mut actions {
            r.y += shift;
        }
        actions.retain(|(r, _)| {
            r.y >= top
                && r.y + r.h <= bottom
                && r.x >= viewport.x
                && r.x + r.w <= viewport.x + viewport.w
        });
        hits.extend(actions);
        self.main_detail_max_scroll = (end + self.main_detail_scroll + 5 - bottom).max(0);
        if self.main_detail_scroll > self.main_detail_max_scroll {
            self.main_detail_scroll = self.main_detail_max_scroll;
            self.invalidate();
        }
        if self.main_detail_max_scroll > 0 {
            let scroll = rect(
                viewport.x + viewport.w - 4,
                top + 3,
                4,
                (viewport.h - 7).max(1),
            );
            let length =
                (scroll.h * scroll.h / (scroll.h + self.main_detail_max_scroll)).clamp(1, scroll.h);
            let offset =
                (scroll.h - length) * self.main_detail_scroll / self.main_detail_max_scroll;
            c.rounded(
                rect(scroll.x, scroll.y + offset, scroll.w, length),
                2,
                mix(c.look.accent, c.look.tint, 0.24),
                None,
            );
        }
    }

    fn draw_device_navigation(
        &self,
        c: &Canvas,
        hits: &mut Vec<(BoxRect, Action)>,
        x: i32,
        width: i32,
        labels: &[&str],
        rail: bool,
    ) -> (i32, i32, i32) {
        if labels.is_empty() {
            return (x, width, 129);
        }
        let p = c.look;
        let y = 130;
        let count = labels.len() as i32;
        let tile_w = if rail {
            151
        } else {
            ((width - 10) / count).min(108)
        };
        let tile_h = if rail { 43 } else { 32 };
        let navigation = rect(
            x,
            y,
            if rail {
                tile_w + 10
            } else {
                tile_w * count + 10
            },
            if rail {
                tile_h * count + 12
            } else {
                tile_h + 10
            },
        );
        c.translucent(navigation, 15, p.card, 243, Some(p.line));
        let item_at = |index: i32| {
            rect(
                x + 5 + if rail { 0 } else { index * tile_w },
                y + 5 + if rail { index * tile_h } else { 0 },
                tile_w - if rail { 0 } else { 2 },
                tile_h - if rail { 4 } else { 0 },
            )
        };
        let motion = self
            .tab_position(Instant::now())
            .clamp(0.0, f64::from(count - 1));
        let mut indicator = item_at(0);
        if rail {
            indicator.y += (motion * f64::from(tile_h)).round() as i32;
        } else {
            indicator.x += (motion * f64::from(tile_w)).round() as i32;
        }
        c.rounded(indicator, 10, p.accent, None);
        for (index, label) in labels.iter().enumerate() {
            let item = item_at(index as i32);
            let selected = index == self.detail_tab;
            if !selected && c.pointer.is_some_and(|(x, y)| item.contains(x, y)) {
                c.rounded(item, 10, p.tint, None);
            }
            let cover = (1.0 - (motion - index as f64).abs()).clamp(0.0, 1.0);
            let ink = mix(p.ink, p.card, cover);
            if rail {
                c.text(
                    rect(item.x + 15, item.y, item.w - 28, item.h),
                    label,
                    2,
                    ink,
                    false,
                );
                if selected {
                    c.rounded(
                        rect(item.x + item.w - 14, item.y + item.h / 2 - 3, 6, 6),
                        3,
                        ink,
                        None,
                    );
                }
            } else {
                c.center(item, label, 1, ink);
            }
            hits.push((item, Action::DetailTab(index)));
        }
        if rail {
            let offset = navigation.w + 12;
            (x + offset, width - offset, y)
        } else {
            (x, width, y + navigation.h + 9)
        }
    }
    fn draw_tray(&mut self, c: &Canvas, hits: &mut Vec<(BoxRect, Action)>) -> i32 {
        let p = c.look;
        let time = self.elapsed();
        let all = rect(0, 0, c.width, c.height);
        c.clip_round(all, 23, || {
            dashboard::backdrop(
                c,
                all,
                self.settings.option("material", 3, 2),
                self.settings.option("backdrop", 7, 0),
                if self.mixer.open {
                    self.mixer.backdrop_time
                } else {
                    time
                },
                self.pointer[1].filter(|_| time > 0.0 && self.settings.option("glass", 2, 1) == 1),
            )
        });
        c.outline(all, 23, p.line, 1);
        if self.tray_menu {
            let startup = settings::startup_enabled();
            for (index, (label, action)) in [
                ("打开主窗口", Action::Main(None)),
                ("刷新电量", Action::Refresh),
                ("设置", Action::MainSettings),
                ("开机自启", Action::Startup(!startup)),
                ("退出 PeriLink", Action::Exit),
            ]
            .into_iter()
            .enumerate()
            {
                let y = 10 + index as i32 * 39 + if index == 4 { 7 } else { 0 };
                let row = rect(10, y, c.width - 20, 36);
                let hovered = c.pointer.is_some_and(|(x, y)| row.contains(x, y));
                let pressed = c.pressed.is_some_and(|(x, y)| row.contains(x, y));
                if hovered || pressed {
                    let fill = if pressed {
                        mix(p.tint, p.accent, 0.18)
                    } else {
                        p.tint
                    };
                    c.rounded(row, 12, fill, None);
                }
                c.text(
                    rect(row.x + 14, row.y, row.w - 62, row.h),
                    label,
                    2,
                    p.ink,
                    false,
                );
                if index == 3 {
                    dashboard::toggle(
                        c,
                        rect(row.x + row.w - 49, row.y + 8, 37, 20),
                        startup,
                        p.accent,
                    );
                    c.line(
                        &[(row.x + 8, y + 40), (row.x + row.w - 8, y + 40)],
                        p.line,
                        1,
                    );
                }
                hits.push((row, action));
            }
            return 0;
        }
        if self.mixer.open {
            return mixer::draw(self, c, hits);
        }
        art::battery(c, rect(21, 19, 30, 30), time);
        c.text(rect(59, 16, 96, 36), "设备电量", 3, p.ink, false);
        let drag_mark = rect(152, 25, 24, 20);
        if self.pointer[1]
            .is_some_and(|(x, y)| (8..c.width - 81).contains(&x) && (8..56).contains(&y))
        {
            c.rounded(drag_mark, 8, p.tint, None);
        }
        for row in 0..3 {
            for column in 0..2 {
                c.rounded(
                    rect(
                        drag_mark.x + 9 + column * 5,
                        drag_mark.y + 4 + row * 5,
                        2,
                        2,
                    ),
                    1,
                    p.muted,
                    None,
                );
            }
        }
        dashboard::chip(
            c,
            hits,
            rect(c.width - 77, 20, 54, 29),
            if self.scanning { "读取中" } else { "刷新" },
            1,
            Action::Refresh,
        );
        let top = 60;
        let bottom = c.height - 41;
        let selected = self.views[1].selected.clone();
        let ids = self
            .tray_list()
            .into_iter()
            .map(|d| d.id.clone())
            .collect::<Vec<_>>();
        let full = selected
            .as_ref()
            .filter(|id| ids.contains(id))
            .and_then(|id| self.device(id))
            .map_or(0, tray_extension);
        let reveal = if time == 0.0 {
            1.0
        } else {
            self.expanded.map_or(1.0, |at| {
                1.0 - (1.0 - (at.elapsed().as_secs_f64() / 0.22).clamp(0.0, 1.0)).powi(3)
            })
        };
        let max = (ids.len() as i32 * 62 + full - (bottom - top)).max(0);
        if self.tray_reveal_selection {
            if let Some(index) = ids.iter().position(|id| Some(id) == selected.as_ref()) {
                let row = index as i32 * 62;
                let lower = (row + 56 + full - (bottom - top)).max(0);
                self.views[1].scroll = self.views[1].scroll.max(lower).min(row);
            }
            self.tray_reveal_selection = false;
        }
        let scroll = self.views[1].scroll.clamp(0, max);
        let viewport = rect(16, top, c.width - 32, bottom - top);
        let mut next_y = 0;
        let slots = ids
            .iter()
            .map(|id| {
                let reveal_height = if Some(id) == selected.as_ref() {
                    (f64::from(full) * reveal).round() as i32
                } else {
                    0
                };
                let slot = tray_order::Slot {
                    id: id.clone(),
                    top: next_y,
                    height: 62 + reveal_height,
                };
                next_y += slot.height;
                slot
            })
            .collect();
        self.tray_rows.begin_frame(slots, viewport, scroll);
        let floating = self
            .tray_drag
            .as_ref()
            .filter(|drag| drag.view == 1)
            .and_then(|drag| {
                let (x, y) = self.pointer[1]?;
                self.tray_rows.placement(drag, x, y)
            });
        let mut order = (0..ids.len()).collect::<Vec<_>>();
        if let Some((source, target, _)) = floating {
            order.remove(source);
            order.insert(target, source);
        }
        let now = Instant::now();
        let mut position = 0;
        let rows = order
            .into_iter()
            .map(|index| {
                let slot = &self.tray_rows.slots[index];
                let (start, height) = (slot.top, slot.height);
                let y = self
                    .tray_rows
                    .place(&ids[index], start, position, time > 0.0, now);
                position += height;
                (index, top + y - scroll, height - 62)
            })
            .collect::<Vec<_>>();
        let start = hits.len();
        c.clip(viewport, || {
            if ids.is_empty() {
                c.center(
                    rect(20, top + 4, c.width - 40, 44),
                    "暂无可用外设",
                    1,
                    p.muted,
                );
            }
            for (index, y, reveal_height) in rows {
                let id = &ids[index];
                let Some(d) = self.device(id) else {
                    continue;
                };
                let expanded = Some(id) == selected.as_ref();
                let frame = rect(17, y, c.width - 34, 56 + reveal_height);
                if floating.is_some_and(|(source, _, _)| source == index) {
                    c.translucent(
                        rect(frame.x, frame.y, frame.w, 56),
                        15,
                        p.tint,
                        106,
                        Some(p.line),
                    );
                    continue;
                }
                let hovered = self.pointer[1].is_some_and(|(mx, my)| {
                    floating.is_none()
                        && my >= top
                        && my < bottom
                        && rect(frame.x, y, frame.w, 56).contains(mx, my)
                });
                if y + frame.h > top && y < bottom {
                    c.translucent(
                        frame,
                        15,
                        if self.tray_dragging(1, id) || hovered || expanded {
                            p.tint
                        } else {
                            p.card
                        },
                        238,
                        Some(p.line),
                    );
                    let row = rect(frame.x, y, frame.w, 56);
                    let grip_width = if ids.len() > 1 { 27 } else { 0 };
                    if grip_width != 0 {
                        let handle = rect(row.x, row.y, grip_width, row.h);
                        tray_order::grip(c, handle, self.tray_dragging(1, id));
                        if y >= top && y + 56 <= bottom {
                            hits.push((handle, Action::TrayReorder(id.clone(), row.w)));
                        }
                    }
                    draw_row(
                        c,
                        rect(row.x + grip_width, row.y, row.w - grip_width, row.h),
                        d,
                        expanded,
                    );
                    let y0 = y.max(top);
                    let y1 = (y + 56).min(bottom);
                    if y1 - y0 > 8 {
                        hits.push((
                            rect(row.x + grip_width, y0, row.w - grip_width, y1 - y0),
                            Action::Select(id.clone()),
                        ));
                    }
                    if reveal_height > 0 {
                        let sub = rect(frame.x + 8, y + 56, frame.w - 16, full - 6);
                        let limit = rect(sub.x, sub.y, sub.w, reveal_height.min(full - 4));
                        let begin = hits.len();
                        c.clip_round(limit, 12, || {
                            self.draw_detail(c, hits, sub, d, true);
                        });
                        if reveal < 0.97 {
                            hits.truncate(begin);
                        }
                    }
                }
            }
            if let Some((index, _, visual_y)) = floating {
                if let Some(device) = self.device(&ids[index]) {
                    let ghost = rect(19, top + visual_y - scroll, c.width - 38, 56);
                    for (spread, alpha) in [(5, 20), (3, 30), (1, 43)] {
                        c.translucent(
                            rect(
                                ghost.x - spread,
                                ghost.y + 5 - spread,
                                ghost.w + spread * 2,
                                ghost.h + spread * 2,
                            ),
                            18,
                            p.accent,
                            alpha,
                            None,
                        );
                    }
                    c.rounded(
                        ghost,
                        15,
                        mix(p.card, p.tint, 0.36),
                        Some(mix(p.accent, p.line, 0.42)),
                    );
                    tray_order::grip(c, rect(ghost.x, ghost.y, 27, ghost.h), true);
                    draw_row(
                        c,
                        rect(ghost.x + 27, ghost.y, ghost.w - 27, ghost.h),
                        device,
                        selected.as_ref() == Some(&ids[index]),
                    );
                }
            }
        });
        let mut clipped = hits.split_off(start);
        clipped.retain(|(r, _)| r.y >= top && r.y + r.h <= bottom);
        hits.extend(clipped);
        if max > 0 {
            let travel = (bottom - top - 4).max(1);
            let height = (travel * travel / (travel + max)).max(24);
            c.rounded(
                rect(
                    c.width - 9,
                    top + 1 + (travel - height) * scroll / max,
                    4,
                    height,
                ),
                2,
                mix(p.accent, p.tint, 0.4),
                None,
            );
        }
        c.text(
            rect(22, c.height - 38, c.width - 162, 27),
            &format!("{} 台设备 · {} 秒刷新", ids.len(), self.settings.seconds),
            0,
            p.muted,
            false,
        );
        dashboard::chip(
            c,
            hits,
            rect(c.width - 132, c.height - 39, 107, 29),
            "打开主窗口",
            0,
            Action::Main(None),
        );
        max
    }

    fn draw_detail(
        &self,
        c: &Canvas,
        hits: &mut Vec<(BoxRect, Action)>,
        r: BoxRect,
        device: &Device,
        tray: bool,
    ) -> i32 {
        let p = c.look;
        let pane = |bounds: BoxRect| {
            c.translucent(
                bounds,
                17,
                p.card,
                if self.settings.option("material", 3, 2) == 2 {
                    236
                } else {
                    255
                },
                Some(p.line),
            )
        };
        let x = r.x + 13;
        let y = r.y + 10;
        let w = r.w - 26;
        if tray {
            c.rounded(r, 11, p.tint, None);
        }
        let change = |v| Action::Change(device.id.clone(), v);
        let content = self.details.get(&device.id);
        if content.is_none() && self.pending.as_deref() == Some(device.id.as_str()) {
            c.text(rect(x, y, w, 28), "正在读取设备…", 1, p.muted, false);
            if tray {
                dashboard::chip(
                    c,
                    hits,
                    rect(x + w - 108, y + 28, 105, 24),
                    "详细设置 ↗",
                    0,
                    Action::Main(Some(device.id.clone())),
                );
            }
            return y + 32;
        }
        match content {
            Some(Ok(Detail::Sound { volume, mute })) => {
                let base = if tray { 0 } else { 9 };
                let sound = rect(x, y + base, w, if tray { 48 } else { 61 });
                let mic_y = y
                    + base
                    + if volume.is_some() {
                        sound.h + if tray { 8 } else { 22 }
                    } else {
                        0
                    };
                let busy = self.pending.is_some();
                if !tray {
                    if volume.is_some() {
                        pane(rect(r.x, r.y, r.w, sound.y + sound.h + 6 - r.y));
                    }
                    pane(rect(r.x, mic_y - 5, r.w, 44));
                }
                if let Some(volume) = volume {
                    let held = if self.pending.as_deref() == Some(device.id.as_str()) {
                        match self.pending_change {
                            Some(Change::Volume(value)) => value,
                            _ => *volume,
                        }
                    } else {
                        *volume
                    };
                    let volume = self
                        .drag
                        .as_ref()
                        .filter(|drag| drag.id == device.id && drag.control == RangeControl::Volume)
                        .map_or(held, |drag| drag.value);
                    c.rounded(
                        sound,
                        11,
                        mix(p.card, p.tint, if tray { 0.18 } else { 0.47 }),
                        Some(p.line),
                    );
                    c.text(
                        rect(x + 11, sound.y + 4, w - 80, 22),
                        "输出音量",
                        2,
                        p.ink,
                        false,
                    );
                    c.text(
                        rect(x + w - 69, sound.y + 7, 58, 32),
                        &format!("{volume}%"),
                        if tray { 2 } else { 3 },
                        p.accent,
                        true,
                    );
                    let slider = rect(
                        x + 12,
                        sound.y + if tray { 22 } else { 33 },
                        w - if tray { 74 } else { 24 },
                        23,
                    );
                    let amount = slider.w * i32::from(volume) / 100;
                    c.rounded(rect(slider.x, slider.y + 9, slider.w, 4), 2, p.line, None);
                    c.rounded(rect(slider.x, slider.y + 9, amount, 4), 2, p.accent, None);
                    c.rounded(
                        rect(slider.x + amount - 6, slider.y + 5, 12, 12),
                        6,
                        p.card,
                        Some(p.accent),
                    );
                    if !busy {
                        hits.push((
                            slider,
                            Action::Range(device.id.clone(), RangeControl::Volume),
                        ));
                    }
                }
                if let Some(muted) = mute {
                    let active = !muted;
                    let ink = if active {
                        rgb(25, 119, 76)
                    } else {
                        rgb(173, 52, 67)
                    };
                    let color = if p.dark { mix(ink, WHITE, 0.63) } else { ink };
                    mic_icon(c, rect(x + 4, mic_y + 6, 18, 18), color, *muted);
                    c.text(rect(x + 28, mic_y, 55, 30), "麦克风", 2, p.ink, false);
                    c.text(
                        rect(x + 86, mic_y, 64, 30),
                        if active { "已开启" } else { "已静音" },
                        1,
                        color,
                        false,
                    );
                    let switch = rect(x + 153, mic_y + 6, 38, 19);
                    let position = self
                        .mic_motion
                        .get(&device.id)
                        .filter(|_| self.elapsed() > 0.0)
                        .map_or(if active { 1.0 } else { 0.0 }, |(old, start)| {
                            let t = (start.elapsed().as_secs_f64() / 0.16).min(1.0);
                            let progress = 1.0 - (1.0 - t).powi(3);
                            let before = if *old { 0.0 } else { 1.0 };
                            let after = if active { 1.0 } else { 0.0 };
                            before + (after - before) * progress
                        });
                    c.rounded(
                        switch,
                        10,
                        mix(p.tint, ink, if active { 0.86 } else { 0.24 }),
                        Some(p.line),
                    );
                    c.rounded(
                        rect(
                            switch.x + 3 + (19.0 * position).round() as i32,
                            switch.y + 3,
                            13,
                            13,
                        ),
                        7,
                        WHITE,
                        None,
                    );
                    if !busy {
                        hits.push((rect(x, mic_y, 196, 30), change(Change::Mute(!muted))));
                    }
                } else if volume.is_none() {
                    c.text(
                        rect(x, mic_y, w - 112, 30),
                        "暂无可用的音频控制",
                        1,
                        p.muted,
                        false,
                    );
                }
                dashboard::chip(
                    c,
                    hits,
                    rect(x + w - 105, mic_y, 103, 30),
                    if tray {
                        "应用混音 ›"
                    } else {
                        "声音设置 ↗"
                    },
                    0,
                    if tray {
                        Action::Mixer(mixer::Command::Open)
                    } else {
                        Action::WebDriver("ms-settings:sound")
                    },
                );
                mic_y + if tray { 34 } else { 39 }
            }
            Some(Ok(Detail::Dpi(state))) => {
                let all = (1u8 << state.levels.len()) - 1;
                let mask = self.dpi_mask(device, state.levels.len());
                let stages = (0..state.levels.len())
                    .filter(|n| mask & (1 << n) != 0)
                    .collect::<Vec<_>>();
                if tray {
                    c.text(rect(x, y, w, 20), "DPI 档位", 1, p.ink, false);
                    let gap = 5;
                    let step =
                        ((w - gap * (stages.len() as i32 - 1)) / stages.len() as i32).min(141);
                    for (i, &stage) in stages.iter().enumerate() {
                        let (dpi, _) = state.levels[stage];
                        button(
                            c,
                            hits,
                            rect(x + i as i32 * (step + gap), y + 28, step, 27),
                            &dpi.to_string(),
                            stage == state.stage,
                            change(Change::Mouse(MouseChange::Stage(stage))),
                        );
                    }
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + w - 111, y + 60, 109, 25),
                        "详细设置 ↗",
                        0,
                        Action::Main(Some(device.id.clone())),
                    );
                    return r.y + 105;
                }
                let editor = self.edit.as_ref().filter(|edit| edit.device == device.id);
                let list_height = stages.len() as i32 * 44 + 65;
                let level_h = list_height + if editor.is_some() { 105 } else { 0 };
                let pending = self.pending.as_deref() == Some(device.id.as_str());
                pane(rect(r.x, r.y, r.w, level_h));
                c.text(rect(x, y, 100, 26), "灵敏度", 3, p.ink, false);
                c.text(
                    rect(x + 96, y, w - 188, 26),
                    &format!("{} / {} 档", stages.len(), state.levels.len()),
                    2,
                    p.muted,
                    false,
                );
                if mask != all && !pending {
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + w - 92, y, 91, 28),
                        "＋ 添加档位",
                        1,
                        Action::DpiPresets(
                            device.id.clone(),
                            mask | (1 << (all ^ mask).trailing_zeros()),
                        ),
                    );
                }
                let mut line = y + 34;
                for (row, &stage) in stages.iter().enumerate() {
                    let (dx, dy) = state.levels[stage];
                    let active = stage == state.stage;
                    let editing = editor.filter(|edit| edit.stage == stage);
                    let matching = dx == dy && state.colors.get(stage).is_some();
                    let row_r = rect(x, line, w, 38);
                    c.rounded(
                        row_r,
                        10,
                        if active {
                            p.tint
                        } else {
                            mix(p.card, p.sheet, 0.4)
                        },
                        active.then_some(p.line),
                    );
                    if active {
                        c.rounded(rect(x + 2, line + 7, 3, 24), 2, p.accent, None);
                    }
                    c.text(
                        rect(x + 10, line, 51, 38),
                        &format!("档位 {}", row + 1),
                        2,
                        p.ink,
                        false,
                    );
                    let field = rect(x + 62, line + 3, if w >= 480 { 104 } else { 81 }, 32);
                    c.rounded(
                        field,
                        9,
                        if editing.is_some() {
                            p.sheet
                        } else {
                            mix(p.tint, p.sheet, 0.55)
                        },
                        Some(if editing.is_some() { p.accent } else { p.line }),
                    );
                    let value = editing.map_or_else(
                        || {
                            if dx == dy {
                                dx.to_string()
                            } else {
                                format!("{dx}/{dy}")
                            }
                        },
                        |edit| edit.draft.clone(),
                    );
                    c.center(field, &value, 3, p.ink);
                    if matching && !pending {
                        hits.push((field, Action::EditDpi(device.id.clone(), stage)));
                    }
                    c.text(
                        rect(field.x + field.w + 5, line, 28, 38),
                        "DPI",
                        0,
                        p.muted,
                        false,
                    );
                    if let Some(&(red, green, blue)) = state.colors.get(stage) {
                        c.rounded(
                            rect(field.x + field.w + 36, line + 14, 10, 10),
                            5,
                            rgb(red, green, blue),
                            Some(p.line),
                        );
                    }
                    if active {
                        let pill = rect(x + w - 122, line + 5, 69, 28);
                        c.rounded(pill, 9, mix(p.sheet, p.energy(100).1, 0.19), None);
                        c.center(pill, "当前使用", 1, p.energy(100).0);
                    } else if !pending {
                        dashboard::chip(
                            c,
                            hits,
                            rect(x + w - 122, line + 4, 69, 30),
                            "切换",
                            2,
                            change(Change::Mouse(MouseChange::Stage(stage))),
                        );
                    }
                    if stages.len() > 1 && !pending && editing.is_none() {
                        dashboard::chip(
                            c,
                            hits,
                            rect(x + w - 48, line + 4, 47, 30),
                            "移除",
                            0,
                            Action::HideDpi(device.id.clone(), stage),
                        );
                    }
                    line += 44;
                }
                if let Some(edit) = editor {
                    let y = y + list_height - 5;
                    let values = [400, 600, 800, 1600];
                    c.text(
                        rect(x, y - 5, w, 25),
                        "直接输入 DPI · 100–42000，步进 50",
                        1,
                        p.muted,
                        false,
                    );
                    for (i, value) in values.into_iter().enumerate() {
                        let step = (w - 7) / 4;
                        let item = rect(x + i as i32 * step, y + 24, step - 5, 29);
                        dashboard::chip(
                            c,
                            hits,
                            item,
                            &value.to_string(),
                            if edit.draft == value.to_string() {
                                1
                            } else {
                                2
                            },
                            Action::DpiValue(value),
                        );
                    }
                    if pending {
                        c.center(rect(x + w - 123, y + 60, 123, 32), "正在写入…", 2, p.accent);
                    } else {
                        dashboard::chip(
                            c,
                            hits,
                            rect(x + w - 123, y + 59, 123, 32),
                            "保存到鼠标",
                            1,
                            Action::SaveDpi,
                        );
                        dashboard::chip(
                            c,
                            hits,
                            rect(x + w - 181, y + 59, 52, 32),
                            "取消",
                            0,
                            Action::CancelDpi,
                        );
                    }
                    if !self.notice.is_empty() {
                        c.text(
                            rect(x, y + 58, (w - 187).max(1), 34),
                            &self.notice,
                            0,
                            p.energy(10).0,
                            false,
                        );
                    }
                } else if mask != all {
                    c.text(
                        rect(x, line - 1, w, 23),
                        "PeriLink 预设 · 板载档位仍在",
                        0,
                        p.muted,
                        false,
                    );
                } else {
                    c.text(
                        rect(x, line - 1, w, 23),
                        "点数字可输入自定义 DPI",
                        0,
                        p.muted,
                        false,
                    );
                }

                let mut next = r.y + level_h + 10;
                if let Some(rate) = state.rate {
                    pane(rect(r.x, next, r.w, 66));
                    c.text(rect(x, next + 7, w, 22), "回报率", 2, p.ink, false);
                    let step = (w / 4).max(35);
                    for (i, hz) in devices::peripherals::RATES.iter().enumerate() {
                        dashboard::choice(
                            c,
                            hits,
                            rect(x + i as i32 * step, next + 33, step - 5, 24),
                            &format!("{hz} Hz"),
                            rate == i,
                            change(Change::Mouse(MouseChange::Rate(i))),
                        );
                    }
                    next += 76;
                }
                if let Some(active) = state.snapping {
                    pane(rect(r.x, next, r.w, 52));
                    c.text(rect(x, next + 10, w - 157, 29), "直线修正", 2, p.ink, false);
                    dashboard::choice(
                        c,
                        hits,
                        rect(x + w - 140, next + 12, 66, 26),
                        "关闭",
                        !active,
                        change(Change::Mouse(MouseChange::Snapping(false))),
                    );
                    dashboard::choice(
                        c,
                        hits,
                        rect(x + w - 68, next + 12, 66, 26),
                        "打开",
                        active,
                        change(Change::Mouse(MouseChange::Snapping(true))),
                    );
                    next += 62;
                }
                if let Some(angle) = state.angle {
                    pane(rect(r.x, next, r.w, 78));
                    c.text(rect(x, next + 7, w - 85, 22), "传感器角度", 2, p.ink, false);
                    c.text(
                        rect(x + w - 85, next + 7, 85, 22),
                        &format!("{angle}°"),
                        1,
                        p.accent,
                        true,
                    );
                    let step = w / 9;
                    for (i, value) in (-20..=20).step_by(5).enumerate() {
                        dashboard::choice(
                            c,
                            hits,
                            rect(x + i as i32 * step, next + 35, step - 4, 27),
                            &value.to_string(),
                            value == angle,
                            change(Change::Mouse(MouseChange::Angle(value))),
                        );
                    }
                    next += 88;
                }
                next
            }
            Some(Ok(Detail::Light(lights))) => {
                let area = u8::from(!tray && self.light_area == 1 && lights.decoration.is_some());
                let zone = if area == 1 {
                    lights.decoration.as_ref().unwrap()
                } else {
                    &lights.keys
                };
                let current = |i| zone.colors.get(i).map_or(p.hue, |&(r, g, b)| rgb(r, g, b));
                let palette = |at: BoxRect, hits: &mut Vec<(BoxRect, Action)>| {
                    light_colors(c, hits, at, &zone.colors, Some(zone.selected), |i| {
                        change(Change::Light(area, LightChange::Select(i)))
                    });
                };
                if tray {
                    c.text(rect(x, y, w - 96, 24), "主键区灯光", 2, p.ink, false);
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + w - 95, y, 95, 25),
                        "灯光设置 ›",
                        0,
                        Action::Main(Some(device.id.clone())),
                    );
                    palette(rect(x + 3, y + 36, w - 6, 31), hits);
                    return r.y + 81;
                }
                let preview_h = if area == 0 { 162 } else { 83 };
                let header_h = 63;
                pane(rect(r.x, r.y, r.w, header_h + preview_h));
                c.text(rect(x, y, w - 197, 30), "键盘灯效", 3, p.ink, false);
                let tab = rect(x + w - 190, y, 190, 32);
                c.rounded(tab, 16, p.sheet, None);
                for (i, label) in ["主键区", "装饰灯 1"].into_iter().enumerate() {
                    if i == 0 || lights.decoration.is_some() {
                        dashboard::choice(
                            c,
                            hits,
                            rect(tab.x + 2 + i as i32 * 94, tab.y + 2, 92, 28),
                            label,
                            usize::from(area) == i,
                            Action::LightArea(i as u8),
                        );
                    }
                }
                let board = rect(x, y + 44, w, preview_h);
                if area == 0 {
                    lighting_preview(
                        c,
                        board,
                        current(zone.selected),
                        zone.zones,
                        zone.selected == 0,
                        self.elapsed(),
                        zone.speed,
                        zone.brightness,
                    );
                } else {
                    decoration_preview(c, board, current(zone.selected), zone, self.elapsed());
                }
                let top = r.y + header_h + preview_h + 9;
                let count = if area == 0 { 20 } else { 5 };
                let split = w >= 650;
                let control_w = if split { w * 47 / 100 } else { w };
                let effect_w = if split { w - control_w - 24 } else { w };
                let cols = if split {
                    5
                } else if w >= 520 && area == 0 {
                    10
                } else {
                    5
                };
                let rows = count / cols;
                let height = if split {
                    (rows * 35 + 60).max(211)
                } else {
                    rows * 35 + 217
                };
                pane(rect(r.x, top, r.w, height));
                let effect_x = if split { x + control_w + 24 } else { x };
                let effect_y = if split { top + 7 } else { top + 174 };
                c.text(
                    rect(effect_x, effect_y, effect_w, 28),
                    "灯效预设",
                    2,
                    p.ink,
                    false,
                );
                let step = effect_w / cols;
                for i in 0..count {
                    dashboard::choice(
                        c,
                        hits,
                        rect(
                            effect_x + i % cols * step,
                            effect_y + 36 + i / cols * 35,
                            step - 5,
                            30,
                        ),
                        &format!("L{}", i + 1),
                        zone.mode == i as u8,
                        change(Change::Light(area, LightChange::Effect(i as u8))),
                    );
                }
                c.text(rect(x, top + 7, 70, 28), "配色", 2, p.ink, false);
                palette(rect(x + 4, top + 41, control_w - 8, 29), hits);
                let slot = zone.selected.clamp(1, zone.colors.len() - 1);
                dashboard::chip(
                    c,
                    hits,
                    rect(x, top + 77, 113, 28),
                    "自定义颜色",
                    1,
                    Action::OpenLightColor(device.id.clone(), area, slot, current(slot)),
                );
                c.text(
                    rect(x + 121, top + 77, 80, 28),
                    &dashboard::hex(current(slot)),
                    1,
                    p.muted,
                    false,
                );
                for (i, &(label, mask)) in if area == 0 {
                    &[("上灯区", 2), ("下灯区", 1)][..]
                } else {
                    &[("装饰灯", 1)][..]
                }
                .iter()
                .enumerate()
                {
                    let on = zone.zones & mask != 0;
                    dashboard::choice(
                        c,
                        hits,
                        rect(x + control_w - 78 - i as i32 * 79, top + 7, 74, 28),
                        label,
                        on,
                        change(Change::Light(area, LightChange::Zone(mask, !on))),
                    );
                }
                self.light_range(
                    c,
                    hits,
                    rect(x, top + 111, control_w, 28),
                    device,
                    "亮度",
                    zone.brightness,
                    RangeControl::Brightness(area),
                );
                self.light_range(
                    c,
                    hits,
                    rect(x, top + 143, control_w, 28),
                    device,
                    "速度",
                    zone.speed,
                    RangeControl::Speed(area),
                );
                top + height + 6
            }
            Some(Ok(Detail::Rog(state))) => {
                if tray {
                    c.text(
                        rect(x, y, w, 25),
                        &format!("板载配置 {}", state.profile),
                        2,
                        p.ink,
                        false,
                    );
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + w - 104, y + 26, 102, 25),
                        "详细设置 ›",
                        0,
                        Action::Main(Some(device.id.clone())),
                    );
                    return r.y + 63;
                }
                const EFFECTS: [&str; 10] = [
                    "恒亮",
                    "呼吸",
                    "彩色循环",
                    "触发",
                    "彩虹",
                    "涟漪",
                    "星空",
                    "流沙",
                    "波流",
                    "雨滴",
                ];
                let draft = self
                    .rog_lighting
                    .unwrap_or_else(|| RogLighting::from_state(*state));
                let cols = if w >= 555 { 5 } else { 3 };
                let modes_h = 47 + EFFECTS.len().div_ceil(cols as usize) as i32 * 35;
                pane(rect(r.x, r.y, r.w, modes_h));
                c.text(rect(x, y, w - 116, 27), "键盘灯效", 3, p.ink, false);
                c.text(
                    rect(x + w - 115, y, 115, 27),
                    &format!("板载配置 {}", state.profile),
                    1,
                    p.muted,
                    true,
                );
                let step = w / cols;
                for (i, name) in EFFECTS.into_iter().enumerate() {
                    let i = i as i32;
                    let item = rect(x + i % cols * step, y + 33 + i / cols * 35, step - 5, 29);
                    dashboard::chip(
                        c,
                        hits,
                        item,
                        name,
                        if draft.mode == i as u8 { 1 } else { 2 },
                        Action::RogPreview(device.id.clone(), i as u8),
                    );
                }
                let top = r.y + modes_h + 9;
                let h = if matches!(draft.mode, 2 | 4 | 5 | 7) {
                    143
                } else {
                    188
                };
                pane(rect(r.x, top, r.w, h));
                let mode_name = EFFECTS
                    .get(usize::from(state.mode))
                    .copied()
                    .unwrap_or("设备自定义");
                c.text(
                    rect(x, top + 7, w - 108, 32),
                    &format!("当前灯效 · {mode_name}"),
                    2,
                    p.ink,
                    false,
                );
                let action = RogChange::Effect {
                    mode: draft.mode,
                    color: draft.changed_color.then_some(draft.color),
                    brightness: draft.brightness,
                    speed: draft.speed,
                };
                dashboard::chip(
                    c,
                    hits,
                    rect(x + w - 102, top + 7, 102, 32),
                    "应用灯效",
                    1,
                    change(Change::Rog(action)),
                );
                self.light_range(
                    c,
                    hits,
                    rect(x, top + 50, w, 28),
                    device,
                    "亮度",
                    draft.brightness,
                    RangeControl::RogBrightness,
                );
                c.text(rect(x, top + 88, 48, 28), "速度", 2, p.ink, false);
                let speeds = devices::peripherals::ROG_EFFECT_SPEEDS[draft.mode as usize];
                for (i, (name, speed)) in ["慢", "中", "快"].into_iter().zip(speeds).enumerate()
                {
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + 54 + i as i32 * 61, top + 88, 56, 28),
                        name,
                        if draft.speed == speed { 1 } else { 2 },
                        Action::RogLighting(RogLighting { speed, ..draft }),
                    );
                }
                if !matches!(draft.mode, 2 | 4 | 5 | 7) {
                    let colors = [
                        (240, 246, 255),
                        (91, 147, 241),
                        (85, 215, 152),
                        (193, 130, 240),
                        (247, 104, 125),
                    ];
                    light_colors(
                        c,
                        hits,
                        rect(x + 4, top + 135, 168, 28),
                        &colors,
                        colors
                            .iter()
                            .position(|&(r, g, b)| draft.color == [r, g, b]),
                        |i| {
                            let (r, g, b) = colors[i];
                            Action::RogLighting(RogLighting {
                                color: [r, g, b],
                                changed_color: true,
                                ..draft
                            })
                        },
                    );
                    let [r, g, b] = draft.color;
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + 185, top + 135, 111, 28),
                        &dashboard::hex(rgb(r, g, b)),
                        2,
                        Action::OpenRogColor(device.id.clone()),
                    );
                }
                top + h + 6
            }

            Some(Ok(Detail::DynamicLed(count, applied))) => {
                if tray {
                    c.text(rect(x, y, w, 23), "支持 Windows 动态灯光", 1, p.ink, false);
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + w - 110, y + 26, 107, 24),
                        "详细设置 ↗",
                        0,
                        Action::Main(Some(device.id.clone())),
                    );
                    return r.y + 62;
                }
                pane(rect(r.x, r.y, r.w, 122));
                c.text(rect(x, y, w, 23), "动态灯光", 2, p.ink, false);
                c.text(
                    rect(x + w - 83, y, 83, 23),
                    &format!("{count} 个灯位"),
                    1,
                    p.muted,
                    true,
                );
                for (i, (red, green, blue)) in [
                    (243, 245, 255),
                    (96, 140, 221),
                    (74, 208, 156),
                    (176, 93, 233),
                    (230, 87, 106),
                ]
                .into_iter()
                .enumerate()
                {
                    let b = rect(x + i as i32 * 35, y + 36, 24, 24);
                    c.rounded(b, 12, rgb(red, green, blue), Some(p.line));
                    hits.push((b, change(Change::Led(red, green, blue))));
                }
                button(
                    c,
                    hits,
                    rect(x + 183, y + 34, 64, 27),
                    "关灯",
                    false,
                    change(Change::Led(0, 0, 0)),
                );
                button(
                    c,
                    hits,
                    rect(x, y + 72, 142, 27),
                    "Windows 灯光设置 ↗",
                    false,
                    Action::WebDriver("ms-settings:personalization-lighting"),
                );
                if *applied {
                    c.text(
                        rect(x + 155, y + 72, w - 155, 27),
                        "已应用颜色",
                        1,
                        p.muted,
                        false,
                    );
                }
                r.y + 129
            }
            Some(Err(error)) => {
                if !tray {
                    pane(rect(r.x, r.y, r.w, 97));
                }
                c.text(rect(x, y, w, 23), error, 1, p.muted, false);
                button(
                    c,
                    hits,
                    rect(x, y + 32, 84, 27),
                    "重新读取",
                    false,
                    change(Change::Read),
                );
                if tray {
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + w - 108, y + 32, 105, 27),
                        "详细设置 ↗",
                        0,
                        Action::Main(Some(device.id.clone())),
                    );
                }
                if matches!(device.controls, Controls::Keyboard { .. }) && !tray {
                    button(
                        c,
                        hits,
                        rect(x + 91, y + 32, 147, 27),
                        "星闪悦动网页驱动 ↗",
                        false,
                        Action::WebDriver("https://hub.xsyd.top/keyboard"),
                    );
                }
                if matches!(device.controls, Controls::RogKeyboard { .. }) && !tray {
                    button(
                        c,
                        hits,
                        rect(x + 91, y + 32, 147, 27),
                        "奥创网页驱动 ↗",
                        false,
                        Action::WebDriver("https://gearlink.asus.com.cn/zh-cn"),
                    );
                }
                if matches!(device.controls, Controls::DynamicLighting { .. }) && !tray {
                    button(
                        c,
                        hits,
                        rect(x + 91, y + 32, 147, 27),
                        "Windows 灯光设置 ↗",
                        false,
                        Action::WebDriver("ms-settings:personalization-lighting"),
                    );
                }
                r.y + if tray { 83 } else { 103 }
            }
            _ if !tray && device.kind == "音频" => {
                pane(rect(r.x, r.y, r.w, 60));
                c.text(
                    rect(x, y + 4, w - 112, 31),
                    "音频端点未连接",
                    2,
                    p.ink,
                    false,
                );
                dashboard::chip(
                    c,
                    hits,
                    rect(x + w - 105, y + 4, 103, 30),
                    "声音设置 ↗",
                    0,
                    Action::WebDriver("ms-settings:sound"),
                );
                r.y + 60
            }
            _ => {
                if !tray {
                    pane(rect(r.x, r.y, r.w, 65));
                }
                c.text(
                    rect(x, y, w, 24),
                    if device.retained {
                        "显示上次读取的电量"
                    } else {
                        "连接与电量"
                    },
                    2,
                    p.ink,
                    false,
                );
                if tray {
                    dashboard::chip(
                        c,
                        hits,
                        rect(x + w - 110, y + 21, 107, 24),
                        "详细设置 ↗",
                        0,
                        Action::Main(Some(device.id.clone())),
                    );
                }
                r.y + if tray { 61 } else { 69 }
            }
        }
    }
}
fn description(d: &Device) -> String {
    format!(
        "{} · {}{}",
        art::category(d),
        d.link,
        if d.charging {
            " · 充电中"
        } else if d.retained {
            " · 上次读数"
        } else if !d.connected {
            " · 离线"
        } else {
            ""
        }
    )
}
fn power(d: &Device) -> String {
    d.battery.map(|v| format!("{v}%")).unwrap_or_else(|| {
        if d.charging {
            "充电中".into()
        } else {
            "—".into()
        }
    })
}

fn mic_icon(c: &Canvas, r: BoxRect, ink: Color, muted: bool) {
    let (x, y) = (r.x, r.y);
    c.outline(rect(x + 6, y, 7, 11), 4, ink, 1);
    c.line(
        &[
            (x + 3, y + 8),
            (x + 3, y + 11),
            (x + 6, y + 14),
            (x + 12, y + 14),
            (x + 15, y + 11),
            (x + 15, y + 8),
        ],
        ink,
        1,
    );
    c.line(&[(x + 9, y + 14), (x + 9, y + 18)], ink, 1);
    c.line(&[(x + 6, y + 18), (x + 12, y + 18)], ink, 1);
    if muted {
        c.line(&[(x + 1, y + 1), (x + 17, y + 17)], c.look.card, 4);
        c.line(&[(x + 1, y + 1), (x + 17, y + 17)], ink, 2);
    }
}

fn rainbow_mark(c: &Canvas, r: BoxRect) {
    for (i, color) in [
        rgb(222, 123, 143),
        rgb(213, 170, 104),
        rgb(111, 175, 143),
        rgb(117, 145, 211),
    ]
    .into_iter()
    .enumerate()
    {
        let width = r.w / 4;
        c.rounded(
            rect(r.x + i as i32 * width, r.y, width + 1, r.h),
            r.h / 2,
            color,
            None,
        );
    }
}

fn light_colors(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    palette: &[(u8, u8, u8)],
    selected: Option<usize>,
    action: impl Fn(usize) -> Action,
) {
    let p = c.look;
    let step = (r.w / palette.len() as i32).min(42);
    let side = (step - 5).clamp(12, 28);
    for (i, &(red, green, blue)) in palette.iter().enumerate() {
        let item = rect(r.x + i as i32 * step, r.y, side, side);
        let rainbow = palette.len() == 8 && i == 0;
        c.rounded(
            item,
            side / 2,
            if rainbow {
                p.tint
            } else {
                rgb(red, green, blue)
            },
            Some(p.line),
        );
        if rainbow {
            rainbow_mark(
                c,
                rect(item.x + (side - 16) / 2, item.y + side / 2 - 3, 16, 6),
            );
        }
        if selected == Some(i) {
            c.outline(
                rect(item.x - 2, item.y - 2, side + 4, side + 4),
                side / 2 + 2,
                p.accent,
                2,
            );
        }
        hits.push((item, action(i)));
    }
}

fn decoration_preview(
    c: &Canvas,
    r: BoxRect,
    color: Color,
    zone: &devices::peripherals::LightZone,
    time: f64,
) {
    let p = c.look;
    let surface = mix(rgb(26, 31, 44), p.hue, 0.13);
    c.rounded(r, 19, surface, None);
    let steps = [22, 16];
    let i = ((r.w - 34) / steps[0]).clamp(8, 30);
    for (row, total) in steps.into_iter().enumerate() {
        for led in 0..total {
            let at = rect(
                r.x + (r.w - total * i) / 2 + led * i,
                r.y + 21 + row as i32 * 23,
                i - 3,
                17,
            );
            let tint = if zone.selected == 0 {
                dashboard::from_hsv([
                    (f64::from(led) / 22. + row as f64 * 0.32
                        - time * f64::from(zone.speed) * 0.001)
                        .rem_euclid(1.),
                    0.79,
                    1.,
                ])
            } else {
                color
            };
            let lit = if zone.zones > 0 {
                0.22 + 0.78 * f64::from(zone.brightness) / 100.
            } else {
                0.0
            };
            c.rounded(
                at,
                5,
                mix(surface, tint, lit),
                Some(mix(surface, p.sheet, 0.14)),
            );
        }
    }
}

fn lighting_preview(
    c: &Canvas,
    r: BoxRect,
    hue: Color,
    zones: u8,
    rainbow: bool,
    time: f64,
    speed: u8,
    brightness: u8,
) {
    let p = c.look;
    let well = mix(rgb(29, 39, 58), p.hue, 0.13);
    let chassis = mix(p.tint, p.accent, 0.18);
    c.rounded(r, 17, chassis, Some(p.line));
    let outer = rect(r.x + 11, r.y + 10, r.w - 22, r.h - 24);
    c.rounded(outer, 13, well, None);
    let inner = rect(outer.x + 8, outer.y + 8, outer.w - 16, outer.h - 16);
    let rows: [&[(&str, i32)]; 5] = [
        &[
            ("Esc", 4),
            ("1", 4),
            ("2", 4),
            ("3", 4),
            ("4", 4),
            ("5", 4),
            ("6", 4),
            ("7", 4),
            ("8", 4),
            ("9", 4),
            ("0", 4),
            ("-", 4),
            ("=", 4),
            ("⌫", 8),
        ],
        &[
            ("Tab", 6),
            ("Q", 4),
            ("W", 4),
            ("E", 4),
            ("R", 4),
            ("T", 4),
            ("Y", 4),
            ("U", 4),
            ("I", 4),
            ("O", 4),
            ("P", 4),
            ("[", 4),
            ("]", 4),
            ("|", 6),
        ],
        &[
            ("Caps", 7),
            ("A", 4),
            ("S", 4),
            ("D", 4),
            ("F", 4),
            ("G", 4),
            ("H", 4),
            ("J", 4),
            ("K", 4),
            ("L", 4),
            (";", 4),
            ("'", 4),
            ("Enter", 9),
        ],
        &[
            ("Shift", 9),
            ("Z", 4),
            ("X", 4),
            ("C", 4),
            ("V", 4),
            ("B", 4),
            ("N", 4),
            ("M", 4),
            (",", 4),
            (".", 4),
            ("/", 4),
            ("‹", 3),
            ("↑", 4),
            ("›", 4),
        ],
        &[
            ("Ctrl", 5),
            ("Win", 5),
            ("Alt", 5),
            ("Space", 25),
            ("~", 4),
            ("Fn", 4),
            ("←", 4),
            ("↓", 4),
            ("→", 4),
        ],
    ];
    let row_h = inner.h / 5;
    let rolling = if time > 0.0 {
        time * (0.025 + f64::from(speed) * 0.0018)
    } else {
        0.0
    };
    for (row, keys) in rows.into_iter().enumerate() {
        let mut column = 0;
        let total = keys.iter().map(|(_, w)| *w).sum::<i32>();
        for &(label, weight) in keys {
            let left = inner.w * column / total;
            let phase = f64::from(column) / f64::from(total);
            column += weight;
            let width = (inner.w * column / total - left - 3).max(1);
            let key = rect(
                inner.x + left,
                inner.y + row as i32 * row_h,
                width,
                row_h - 3,
            );
            let enabled = zones & if row < 3 { 2 } else { 1 } != 0;
            let level = if enabled {
                0.27 + f64::from(brightness.min(100)) * 0.0063
            } else {
                0.0
            };
            let color = if rainbow {
                dashboard::from_hsv([
                    (phase + rolling + row as f64 * 0.021).rem_euclid(1.0),
                    0.71,
                    0.93,
                ])
            } else {
                hue
            };
            let fill = mix(well, color, level);
            c.rounded(
                key,
                5,
                fill,
                Some(mix(
                    well,
                    color,
                    level * (0.55 + 0.08 * (phase * 8.0 + rolling).sin()),
                )),
            );
            let [red, green, blue] = [fill & 255, (fill >> 8) & 255, fill >> 16];
            let light = red * 299 + green * 587 + blue * 114 > 156000;
            if key.w >= 13 {
                c.center(key, label, 0, if light { rgb(24, 31, 43) } else { WHITE });
            }
        }
    }
    c.rounded(
        rect(r.x + r.w / 2 - 22, r.y + r.h - 9, 44, 3),
        2,
        mix(well, hue, 0.67),
        None,
    );
}

fn draw_row(c: &Canvas, r: BoxRect, d: &Device, checked: bool) {
    let p = c.look;
    art::device(c, d, rect(r.x + 10, r.y + 14, 27, 27), p.accent);
    let icon_end = r.x + 48;
    let meta_w = (r.w - 136).max(60);
    c.text(
        rect(icon_end, r.y + 7, meta_w, 22),
        &d.name,
        2,
        p.ink,
        false,
    );
    c.text(
        rect(icon_end, r.y + 29, meta_w, 17),
        &description(d),
        0,
        p.muted,
        false,
    );
    let label = power(d);
    let color = d.battery.map_or(
        p.muted,
        |n| if d.retained { p.muted } else { p.energy(n).0 },
    );
    let width = art::power_width(&label, 2);
    let right = r.x + r.w - 27;
    if d.battery.is_some() || label == "—" {
        art::power(c, right - width, r.y + 21, &label, color, 2);
    } else {
        c.text(rect(right - 54, r.y, 54, r.h), &label, 1, color, true);
    }
    c.text(
        rect(r.x + r.w - 17, r.y, 11, r.h),
        if checked { "⌄" } else { "›" },
        1,
        p.muted,
        false,
    );
}

fn button(
    c: &Canvas,
    hits: &mut Vec<(BoxRect, Action)>,
    r: BoxRect,
    label: &str,
    active: bool,
    action: Action,
) {
    let p = c.look;
    let pressed = c.pressed.is_some_and(|(x, y)| r.contains(x, y));
    let hot = c.pointer.is_some_and(|(x, y)| r.contains(x, y));
    c.rounded(
        r,
        10,
        if pressed {
            mix(p.tint, p.accent, 0.34)
        } else if active {
            p.tint
        } else if hot {
            mix(p.tint, p.sheet, 0.42)
        } else {
            p.sheet
        },
        Some(if active || pressed { p.accent } else { p.line }),
    );
    c.center(r, label, 2, if active { p.accent } else { p.ink });
    hits.push((r, action));
}

fn detail_labels(device: &Device) -> &'static [&'static str] {
    match device.controls {
        Controls::Mouse { .. } => &["性能", "按键映射", "电量"],
        Controls::Keyboard { .. } => &["键盘灯光", "按键映射", "性能"],
        Controls::RogKeyboard {
            product: 0x1a85, ..
        } => &["按键映射", "键盘灯光", "性能", "电量"],
        _ if device.kind == "音频"
            && (device.battery.is_some() || device.link == "蓝牙" || device.link == "2.4G") =>
        {
            &["声音", "电量"]
        }
        Controls::Audio { .. } => &["声音"],
        _ => &[],
    }
}

fn tray_extension(device: &Device) -> i32 {
    match &device.controls {
        Controls::Audio { output, .. } if output.is_some() => 107,
        Controls::Audio { .. } => 66,
        Controls::Mouse { .. } => 106,
        Controls::Keyboard { .. }
        | Controls::RogKeyboard { .. }
        | Controls::DynamicLighting { .. } => 97,
        Controls::None => 68,
    }
}

fn position(hwnd: HWND, lparam: LPARAM) -> (i32, i32) {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    (
        i32::from(lparam as i16) * 96 / dpi,
        i32::from((lparam >> 16) as i16) * 96 / dpi,
    )
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SHOWWINDOW if wparam == 0 => paint::release_surface(hwnd),
        WM_SIZE if wparam == SIZE_MINIMIZED as usize => paint::release_surface(hwnd),
        WM_NCCALCSIZE | WM_NCPAINT if IsIconic(hwnd) == 0 => return 0,
        WM_PAINT if IsIconic(hwnd) != 0 => {
            ValidateRect(hwnd, null());
            return 0;
        }
        WM_SYSCOMMAND => return DefWindowProcW(hwnd, msg, wparam, lparam),
        WM_GETMINMAXINFO => {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if style & WS_THICKFRAME == 0 {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            let bounds = &mut *(lparam as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let (width, height) = if GetWindow(hwnd, GW_OWNER).is_null() {
                MAIN_MIN_SIZE
            } else {
                PREFS_MIN_SIZE
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..zeroed()
            };
            let monitor = windows_sys::Win32::Graphics::Gdi::MonitorFromWindow(
                hwnd,
                MONITOR_DEFAULTTONEAREST,
            );
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let work_width = info.rcWork.right - info.rcWork.left;
                let work_height = info.rcWork.bottom - info.rcWork.top;
                bounds.ptMinTrackSize.x = (width * dpi / 96).min(work_width);
                bounds.ptMinTrackSize.y = (height * dpi / 96).min(work_height);
                bounds.ptMaxPosition.x = info.rcWork.left - info.rcMonitor.left;
                bounds.ptMaxPosition.y = info.rcWork.top - info.rcMonitor.top;
                bounds.ptMaxSize.x = work_width;
                bounds.ptMaxSize.y = work_height;
            } else {
                bounds.ptMinTrackSize.x = width * dpi / 96;
                bounds.ptMinTrackSize.y = height * dpi / 96;
            }
            return 0;
        }
        _ => {}
    }
    APP.with(|app| {
        let Ok(mut slot) = app.try_borrow_mut() else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        let Some(app) = slot.as_mut() else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        let view = window_view(app, hwnd);
        let color_view = app.color_view(view);
        match msg {
            WM_PAINT => {
                app.draw(hwnd, view);
                0
            }
            WM_NCHITTEST => {
                if view == 2 && app.prefs_closing {
                    return HTTRANSPARENT as isize;
                }
                let mut pt = windows_sys::Win32::Foundation::POINT {
                    x: i32::from(lparam as i16),
                    y: i32::from((lparam >> 16) as i16),
                };
                windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let mut area: RECT = zeroed();
                GetClientRect(hwnd, &mut area);
                let edge = 6 * dpi / 96;
                if view == 1 {
                    return HTCLIENT as isize;
                }
                if IsZoomed(hwnd) == 0 {
                    let left = pt.x < edge;
                    let right = pt.x >= area.right - edge;
                    let top = pt.y < edge;
                    let bottom = pt.y >= area.bottom - edge;
                    match (left, right, top, bottom) {
                        (true, _, true, _) => return HTTOPLEFT as isize,
                        (_, true, true, _) => return HTTOPRIGHT as isize,
                        (true, _, _, true) => return HTBOTTOMLEFT as isize,
                        (_, true, _, true) => return HTBOTTOMRIGHT as isize,
                        (true, _, _, _) => return HTLEFT as isize,
                        (_, true, _, _) => return HTRIGHT as isize,
                        (_, _, true, _) => return HTTOP as isize,
                        (_, _, _, true) => return HTBOTTOM as isize,
                        _ => {}
                    }
                }
                let header_height = if view == 2 { 45 } else { 32 };
                let reserved = if view == 2 { 63 } else { 142 };
                if pt.y < header_height * dpi / 96 && pt.x < area.right - reserved * dpi / 96 {
                    HTCAPTION as isize
                } else {
                    HTCLIENT as isize
                }
            }
            WM_EXITSIZEMOVE if view == 2 => {
                app.remember_settings_position();
                0
            }
            WM_MOVE if view == 2 && app.prefs_placed => {
                if IsWindowVisible(hwnd) != 0 {
                    SetTimer(hwnd, 24, 200, None);
                }
                0
            }
            WM_CLOSE => {
                app.act(view, Action::Collapse);
                0
            }
            WM_SIZE => {
                app.sync_motion_timer();
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_DPICHANGED => {
                let area = &*(lparam as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(hwnd, null(), 0);
                0
            }
            OPEN_EVENT => {
                app.raise_main();
                0
            }
            OPEN_TRAY_EVENT => {
                if IsWindowVisible(app.tray) == 0 {
                    app.show_tray(false);
                }
                0
            }
            WM_TIMER => {
                match wparam {
                    24 if view == 2 => {
                        KillTimer(hwnd, 24);
                        app.remember_settings_position();
                    }
                    3 => app.animate(),
                    MIXER_REFRESH if view == 0 => {
                        if app.mixer.open && app.drag.is_none() {
                            app.request_mix(audio::MixAction::Read);
                        }
                    }
                    25 if view == 0 => {
                        KillTimer(hwnd, 25);
                        if app.control_reply.as_ref().is_some_and(|(_, _, ok)| *ok) {
                            app.control_reply = None;
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                    _ => app.refresh(),
                }
                0
            }
            WM_DEVICECHANGE => {
                app.refresh();
                0
            }
            WORK_EVENT => {
                app.replies();
                0
            }
            TRAY_EVENT => {
                match lparam as u32 {
                    WM_LBUTTONUP if app.ignore_tray_up => app.ignore_tray_up = false,
                    WM_LBUTTONUP => app.show_tray(false),
                    WM_LBUTTONDBLCLK => {
                        app.ignore_tray_up = true;
                        app.act(view, Action::Main(None));
                    }
                    WM_RBUTTONUP => app.show_tray(true),
                    _ => {}
                }
                0
            }
            WM_KILLFOCUS if view == 0 && app.binding.listening() => {
                app.binding.change(mapping::Command::CancelCapture);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_ACTIVATE if view == 1 && wparam as u16 == 0 && !app.tray_test_window => {
                app.close_mixer();
                ShowWindow(hwnd, SW_HIDE);
                app.sync_motion_timer();
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) as i16) as i32;
                if view == 0 && app.page == MainPage::Home {
                    app.home_target = (app.home_target - delta).clamp(0, app.home_max);
                } else if view == 0 && app.page == MainPage::Details {
                    app.main_detail_scroll =
                        (app.main_detail_scroll - delta / 3).clamp(0, app.main_detail_max_scroll);
                } else {
                    let window = &mut app.views[view];
                    window.scroll = (window.scroll - delta / 3).clamp(0, window.max_scroll);
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_SYSKEYDOWN | WM_KEYDOWN if view == 0 && app.binding.listening() => {
                if wparam as u16 == VK_ESCAPE {
                    app.binding.change(mapping::Command::CancelCapture);
                } else if let Some(key) = devices::keymap::physical_key(
                    wparam as u16,
                    (lparam >> 16) as u8,
                    lparam & (1 << 24) != 0,
                ) {
                    let code = match app.binding.source() {
                        Some(mapping::Source::Mouse(_) | mapping::Source::Ae(..)) => {
                            u16::from(key.hid)
                        }
                        Some(mapping::Source::Rog(_)) => u16::from(key.rog),
                        None => 0,
                    };
                    if code != 0 {
                        app.act(view, Action::Mapping(mapping::Command::Choose(code)));
                    }
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_KEYDOWN
                if view == 0
                    && app.ae_performance.editing()
                    && matches!(wparam as u16, VK_ESCAPE | VK_RETURN | VK_TAB) =>
            {
                if wparam as u16 == VK_ESCAPE {
                    app.ae_performance.cancel_text();
                } else {
                    app.ae_performance.commit_text(&mut app.settings);
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_KEYDOWN => {
                if wparam as u16 == VK_ESCAPE
                    && app.tray_drag.as_ref().is_some_and(|drag| drag.view == view)
                {
                    app.tray_drag = None;
                    app.pressed[view] = None;
                    ReleaseCapture();
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
                if view == 0
                    && app.edit.is_some()
                    && wparam == b'A' as usize
                    && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0
                {
                    app.edit.as_mut().unwrap().replace = true;
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
                let window = &mut app.views[view];
                match wparam as u16 {
                    VK_ESCAPE if view == 0 && app.edit.is_some() => {
                        app.act(view, Action::CancelDpi)
                    }
                    VK_ESCAPE if color_view => app.act(view, Action::CancelColor),
                    VK_ESCAPE if view == 0 && app.binding.focused() => {
                        app.act(view, Action::Mapping(mapping::Command::Focus))
                    }
                    VK_ESCAPE
                        if view == 0 && app.page == MainPage::Details && app.binding.editing() =>
                    {
                        app.act(view, Action::Mapping(mapping::Command::Back))
                    }
                    VK_ESCAPE if view == 0 && app.page != MainPage::Home => {
                        app.act(view, Action::Page(MainPage::Home))
                    }
                    VK_ESCAPE if view == 1 && app.mixer.open => {
                        app.act(view, Action::Mixer(mixer::Command::Back))
                    }
                    VK_ESCAPE => app.act(view, Action::Collapse),
                    VK_TAB | VK_DOWN if !window.hits.is_empty() => {
                        window.focus =
                            Some(window.focus.map_or(0, |i| (i + 1) % window.hits.len()));
                        InvalidateRect(hwnd, null(), 0);
                    }
                    VK_UP if !window.hits.is_empty() => {
                        window.focus = Some(
                            window
                                .focus
                                .map_or(0, |i| (i + window.hits.len() - 1) % window.hits.len()),
                        );
                        InvalidateRect(hwnd, null(), 0);
                    }
                    VK_RETURN if view == 0 && app.edit.is_some() => app.act(view, Action::SaveDpi),
                    VK_RETURN
                        if view == 0
                            && app.page == MainPage::Details
                            && window.focus.is_none()
                            && app.binding.editing() =>
                    {
                        app.act(view, Action::Mapping(mapping::Command::Apply))
                    }
                    VK_RETURN if color_view => app.act(
                        view,
                        Action::SaveColor(dashboard::from_hsv(app.custom_color)),
                    ),
                    VK_RETURN => {
                        if let Some((_, hit)) =
                            window.focus.and_then(|i| window.hits.get(i)).cloned()
                        {
                            app.act(view, hit);
                        }
                    }
                    _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
                }
                0
            }
            WM_CHAR if view == 0 && app.ae_performance.editing() => {
                if let Some(ch) = char::from_u32(wparam as u32) {
                    app.ae_performance.character(ch);
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_CHAR if color_view && app.color_hex.is_some() => {
                let draft = app.color_hex.as_mut().unwrap();
                if let Some(c) = char::from_u32(wparam as u32) {
                    if c == '\u{8}' {
                        draft.pop();
                    } else if c.is_ascii_hexdigit() && draft.len() < 6 {
                        draft.push(c.to_ascii_uppercase());
                    }
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_CHAR if view == 0 && app.edit.is_some() => {
                let edit = app.edit.as_mut().unwrap();
                if let Some(c) = char::from_u32(wparam as u32) {
                    if c.is_ascii_digit() {
                        if edit.replace {
                            edit.draft.clear();
                            edit.replace = false;
                        }
                        if edit.draft.len() < 5 {
                            edit.draft.push(c);
                        }
                    } else if c == '\u{8}' {
                        edit.replace = false;
                        edit.draft.pop();
                    } else if c == '\u{1}' {
                        edit.replace = true;
                    }
                }
                app.invalidate();
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = position(hwnd, lparam);
                app.pressed[view] = Some((x, y));
                InvalidateRect(hwnd, null(), 0);
                if view == 1
                    && !app.tray_menu
                    && (8..56).contains(&y)
                    && !app.views[1]
                        .hits
                        .iter()
                        .any(|(area, _)| area.contains(x, y))
                {
                    let mut bounds: RECT = zeroed();
                    GetClientRect(hwnd, &mut bounds);
                    let width = bounds.right * 96 / GetDpiForWindow(hwnd).max(96) as i32;
                    if (8..width - 81).contains(&x) {
                        let mut cursor = zeroed();
                        GetCursorPos(&mut cursor);
                        GetWindowRect(hwnd, &mut bounds);
                        app.tray_move = Some((cursor.x, cursor.y, bounds.left, bounds.top));
                        SetCapture(hwnd);
                        return 0;
                    }
                }
                app.views[view].focus = None;
                if view == 0
                    && app.pending.is_none()
                    && app.ae_performance.commit_text(&mut app.settings)
                {
                    if let Some((area, Action::AeSlider(field, min, max))) = app.views[0]
                        .hits
                        .iter()
                        .find(|(r, action)| {
                            r.contains(x, y) && matches!(action, Action::AeSlider(..))
                        })
                        .cloned()
                    {
                        let slider = ae_performance::Slider {
                            area,
                            field,
                            min,
                            max,
                        };
                        let value = slider.value(x);
                        app.act(
                            view,
                            Action::AePerformance(ae_performance::Command::Set(field, value)),
                        );
                        app.ae_slider = Some(slider);
                        SetCapture(hwnd);
                        return 0;
                    }
                }
                if let Some((handle, Action::TrayReorder(id, _))) = app.views[view]
                    .hits
                    .iter()
                    .find(|(r, action)| {
                        matches!(action, Action::TrayReorder(..)) && r.contains(x, y)
                    })
                    .cloned()
                {
                    app.tray_drag = Some(tray_order::Drag {
                        view,
                        source: id,
                        start_y: y,
                        grab: y - handle.y,
                    });
                    app.pointer[view] = Some((x, y));
                    SetCapture(hwnd);
                    return 0;
                }
                if color_view {
                    if let Some((_, Action::ColorArea(area, hue))) = app.views[view]
                        .hits
                        .iter()
                        .find(|(r, _)| r.contains(x, y))
                        .cloned()
                    {
                        app.color_drag = Some((area, hue));
                        SetCapture(hwnd);
                        app.color_point(area, hue, x, y);
                        return 0;
                    }
                }
                if view == 0
                    && app.page == MainPage::Home
                    && app.carousel.is_some_and(|(r, _, _)| r.contains(x, y))
                {
                    app.moving_carousel = true;
                    SetCapture(hwnd);
                    app.slide_home(x, y);
                    return 0;
                }
                if view == 0 && app.page == MainPage::Manage {
                    if let Some((_, Action::ManageCard(id))) =
                        app.views[0].hits.iter().find(|(r, _)| r.contains(x, y))
                    {
                        app.card_drag = Some((id.clone(), x, y));
                        SetCapture(hwnd);
                        return 0;
                    }
                }
                if let Some((r, Action::Range(id, control))) = app.views[view]
                    .hits
                    .iter()
                    .find(|(r, _)| r.contains(x, y))
                    .cloned()
                {
                    let mut drag = RangeDrag {
                        id,
                        area: r,
                        control,
                        value: 0,
                    };
                    drag.update(x);
                    app.drag = Some(drag);
                    SetCapture(hwnd);
                    app.invalidate();
                }
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = position(hwnd, lparam);
                if let Some((start_x, start_y, left, top)) = app.tray_move {
                    let mut cursor = zeroed();
                    GetCursorPos(&mut cursor);
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        left + cursor.x - start_x,
                        top + cursor.y - start_y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                    return 0;
                }
                if app.pointer[view].is_none() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
                }
                app.pointer[view] = Some((x, y));
                if let Some((area, hue)) = app.color_drag {
                    app.color_point(area, hue, x, y);
                }
                if app.moving_carousel {
                    app.slide_home(x, y);
                }
                if let Some(drag) = &mut app.drag {
                    drag.update(x);
                }
                if let Some(slider) = app.ae_slider.as_ref() {
                    let command = ae_performance::Command::Set(slider.field, slider.value(x));
                    app.act(view, Action::AePerformance(command));
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            0x02A3 => {
                app.pointer[view] = None;
                app.pressed[view] = None;
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_LBUTTONUP => {
                let pressed = app.pressed[view].take();
                InvalidateRect(hwnd, null(), 0);
                if let Some(slider) = app.ae_slider.take() {
                    let (x, _) = position(hwnd, lparam);
                    app.act(
                        view,
                        Action::AePerformance(ae_performance::Command::Set(
                            slider.field,
                            slider.value(x),
                        )),
                    );
                    ReleaseCapture();
                } else if let Some((_, _, left, top)) = app.tray_move.take() {
                    ReleaseCapture();
                    let mut bounds: RECT = zeroed();
                    GetWindowRect(hwnd, &mut bounds);
                    if (bounds.left - left).abs() + (bounds.top - top).abs() > 2 {
                        if let Err(error) = app.settings.remember_position(bounds.left, bounds.top)
                        {
                            app.notice = error.to_string();
                        }
                    }
                } else if let Some(drag) = app.tray_drag.take() {
                    ReleaseCapture();
                    let (x, y) = position(hwnd, lparam);
                    app.drop_tray_card(drag, x, y);
                } else if app.color_drag.take().is_some() {
                    ReleaseCapture();
                } else if app.moving_carousel {
                    app.moving_carousel = false;
                    ReleaseCapture();
                } else if let Some((id, x, y)) = app.card_drag.take() {
                    ReleaseCapture();
                    let (to_x, to_y) = position(hwnd, lparam);
                    app.drop_card(&id, to_x, to_y, (x, y));
                } else if let Some(drag) = app.drag.take() {
                    ReleaseCapture();
                    let change = match drag.control {
                        RangeControl::Volume => Change::Volume(drag.value),
                        RangeControl::MixVolume => {
                            app.act(
                                view,
                                Action::Mixer(mixer::Command::Change(audio::MixAction::Volume(
                                    drag.id, drag.value,
                                ))),
                            );
                            return 0;
                        }
                        RangeControl::Brightness(area) => {
                            Change::Light(area, LightChange::Brightness(drag.value))
                        }
                        RangeControl::Speed(area) => {
                            Change::Light(area, LightChange::Speed(drag.value))
                        }
                        RangeControl::RogBrightness => {
                            if let Some(Ok(Detail::Rog(state))) = app.details.get(&drag.id) {
                                app.rog_lighting
                                    .get_or_insert_with(|| RogLighting::from_state(*state))
                                    .brightness = drag.value;
                            }
                            InvalidateRect(hwnd, null(), 0);
                            return 0;
                        }
                    };
                    app.request(drag.id, change);
                } else {
                    let (x, y) = position(hwnd, lparam);
                    if let Some((area, hit)) = app.views[view]
                        .hits
                        .iter()
                        .find(|(r, _)| {
                            r.contains(x, y) && pressed.is_some_and(|(x, y)| r.contains(x, y))
                        })
                        .cloned()
                    {
                        app.click_motion[view] = Some((area, Instant::now()));
                        app.act(view, hit);
                    }
                }
                0
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                app.pressed[view] = None;
                app.drag = None;
                app.ae_slider = None;
                app.tray_move = None;
                app.tray_drag = None;
                app.card_drag = None;
                app.moving_carousel = false;
                app.color_drag = None;
                InvalidateRect(hwnd, null(), 0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    })
}

unsafe fn create_icon(hue: Color) -> HICON {
    // The 32 px frame from LinkScope.ico is stored as a DIB for the background tray process.
    let mut dib = *include_bytes!("ui/tray-icon.dib");
    let stock = [155i16, 178, 77];
    let accent = [(hue >> 16) as u8, (hue >> 8) as u8, hue as u8];
    for pixel in dib[40..40 + 32 * 32 * 4].chunks_exact_mut(4) {
        let [blue, green, red, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
        if alpha == 0 || green <= blue || blue < red.saturating_add(9) {
            continue;
        }
        let saturation = i16::from(green - red).min(101);
        for ((channel, original), chosen) in pixel.iter_mut().zip(stock).zip(accent) {
            let offset = (i16::from(chosen) - original) * saturation / 101;
            *channel = (i16::from(*channel) + offset).clamp(0, 255) as u8;
        }
    }
    CreateIconFromResourceEx(
        dib.as_ptr(),
        dib.len() as u32,
        1,
        0x00030000,
        32,
        32,
        LR_DEFAULTCOLOR,
    )
}

pub fn run() {
    let args: Vec<_> = std::env::args().collect();
    if update::apply(&args) {
        return;
    }
    if let Some(path) = args
        .windows(2)
        .find(|p| p[0] == "--check-update")
        .map(|p| &p[1])
    {
        let result = update::check().map_or_else(
            |e| e,
            |release| release.map_or_else(|| "已是最新版本".into(), |r| r.tag),
        );
        let _ = std::fs::write(path, result);
        return;
    }
    if let Some(index) = args.iter().position(|a| a == "--probe") {
        let devices = devices::scan(&settings::History::load().levels());
        let settings = Settings::load();
        let mut output = String::new();
        for device in &devices {
            let detail = control(device.controls.clone(), Change::Read);
            let summary = match detail {
                Ok(Detail::Sound { volume, mute }) => format!("音量 {volume:?} 静音 {mute:?}"),
                Ok(Detail::Dpi(state)) => format!(
                    "DPI {:?} 当前档位 {} 回报率 {:?}",
                    state.levels,
                    state.stage + 1,
                    state.rate.map(|i| devices::peripherals::RATES[i])
                ),
                Ok(Detail::Light(lights)) => {
                    format!("RGB 槽位 {} · {} 色", lights.selected, lights.colors.len())
                }
                Ok(Detail::Summary | Detail::AeKeys(_) | Detail::AePerformance(_)) => String::new(),
                Ok(Detail::Rog(state)) => {
                    format!("ROG 板载配置 {} · 灯效 {}", state.profile, state.mode)
                }
                Ok(Detail::DynamicLed(count, _)) => format!("Windows 动态灯光 · {count} 灯位"),
                Err(error) => error,
            };
            output.push_str(&format!(
                "{} / {} / {} / {}\n",
                device.name,
                device.link,
                power(device),
                summary
            ));
        }
        output.push_str(&format!(
            "托盘：{}\n",
            settings
                .tray(&devices)
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        ));
        if let Some(path) = args.get(index + 1) {
            let _ = std::fs::write(path, output);
        } else {
            print!("{output}");
        }
        return;
    }
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let show_tray = args.iter().any(|a| a == "--show-tray");
        let frame_probe = args
            .windows(2)
            .find(|p| p[0] == "--frame-probe")
            .map(|p| p[1].clone());
        let instance_name = if frame_probe.is_some() {
            let folder = settings::hash(&settings::directory().to_string_lossy(), 8);
            format!("FrameProbe.{folder}")
        } else {
            "Desktop".to_string()
        };
        let class = devices::hid::wide(&format!("PeriLinkNative.App.{instance_name}"));
        let mutex = CreateMutexW(
            null(),
            0,
            devices::hid::wide(&format!(r"Local\PeriLink.Native.{instance_name}")).as_ptr(),
        );
        if mutex.is_null() {
            return;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !args.iter().any(|a| a == "--startup") {
                let title = devices::hid::wide(MAIN_TITLE);
                for _ in 0..40 {
                    let existing = FindWindowW(class.as_ptr(), title.as_ptr());
                    if !existing.is_null() {
                        let mut pid = 0;
                        GetWindowThreadProcessId(existing, &mut pid);
                        if pid != 0 {
                            AllowSetForegroundWindow(pid);
                        }
                        let event = if show_tray {
                            OPEN_TRAY_EVENT
                        } else {
                            OPEN_EVENT
                        };
                        PostMessageW(existing, event, 0, 0);
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
            windows_sys::Win32::Foundation::CloseHandle(mutex);
            return;
        }
        let instance = GetModuleHandleW(null());
        let preferences = Settings::load();
        let hue = dashboard::palette(&preferences).hue;
        let mut icon = create_icon(hue);
        if icon.is_null() {
            icon = CopyIcon(LoadIconW(null_mut(), IDI_APPLICATION));
        }
        let wc = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            style: CS_DBLCLKS,
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let make = |title: &str, ex, style, width, height, owner| {
            CreateWindowExW(
                ex,
                class.as_ptr(),
                devices::hid::wide(title).as_ptr(),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width,
                height,
                owner,
                null_mut(),
                instance,
                null(),
            )
        };
        let main = make(
            MAIN_TITLE,
            WS_EX_APPWINDOW | WS_EX_LAYERED,
            WS_OVERLAPPEDWINDOW,
            669,
            514,
            null_mut(),
        );
        let tray = make(
            TRAY_TITLE,
            (if show_tray {
                WS_EX_APPWINDOW
            } else {
                WS_EX_TOOLWINDOW
            }) | WS_EX_TOPMOST
                | WS_EX_LAYERED,
            WS_POPUP,
            400,
            400,
            null_mut(),
        );
        let prefs = make(
            "PeriLink · 设置",
            WS_EX_LAYERED,
            WS_POPUP | WS_THICKFRAME | WS_SYSMENU,
            642,
            658,
            main,
        );
        if main.is_null() || tray.is_null() || prefs.is_null() {
            return;
        }
        SetWindowTextW(main, devices::hid::wide(MAIN_TITLE).as_ptr());
        SetWindowTextW(tray, devices::hid::wide(TRAY_TITLE).as_ptr());
        SetWindowTextW(prefs, devices::hid::wide("PeriLink · 设置").as_ptr());
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..zeroed()
        };
        let display =
            windows_sys::Win32::Graphics::Gdi::MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(display, &mut monitor) != 0 {
            let scale = GetDpiForWindow(main).max(96) as i32;
            let area = monitor.rcWork;
            let available = (area.right - area.left, area.bottom - area.top);
            let width = (669 * scale / 96).min(available.0);
            let height = (514 * scale / 96).min(available.1);
            SetWindowPos(
                main,
                null_mut(),
                area.left + (available.0 - width) / 2,
                area.top + (available.1 - height) / 2,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let (sender, jobs) = mpsc::channel();
        let motion_timer = CreateWaitableTimerExW(
            null(),
            null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        );
        let (return_data, results) = mpsc::channel();
        let updates = return_data.clone();
        let event_target = main as usize;
        thread::spawn(move || {
            let _com = audio::Apartment::enter().ok();
            let mut history = settings::History::load();
            while let Ok(job) = jobs.recv() {
                let reply = match job {
                    Work::Mix(action) => Reply::Mix(
                        !matches!(action, audio::MixAction::Read),
                        audio::mix(action).map_err(|error| error.to_string()),
                    ),
                    Work::Scan => {
                        let mut devices = devices::scan(&history.levels());
                        history.record(&devices);
                        history.annotate(&mut devices);
                        Reply::Inventory(devices)
                    }
                    Work::Control(id, target, change) => {
                        Reply::Control(id, control(target, change))
                    }
                    Work::AeTravel(id, path) => {
                        Reply::AeTravel(id, ae64::travel(&path).map(Box::new))
                    }
                };
                if return_data.send(reply).is_err() {
                    break;
                }
                PostMessageW(event_target as HWND, WORK_EVENT, 0, 0);
            }
        });
        SetTimer(main, 1, preferences.seconds * 1000, None);
        let mut notify = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: main,
            uID: 1,
            hIcon: icon,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY_EVENT,
            ..zeroed()
        };
        let title = devices::hid::wide("PeriLink · 外设电量");
        notify.szTip[..title.len()].copy_from_slice(&title);
        Shell_NotifyIconW(NIM_ADD, &notify);
        APP.with(|slot| {
            let state = App {
                main,
                tray,
                prefs,
                icon,
                icon_hue: Some(hue),
                frame_timer: Cell::new(0),
                motion_timer,
                next_frame: Cell::new(None),
                views: std::array::from_fn(|_| View::default()),
                devices: Vec::new(),
                settings: preferences,
                details: HashMap::new(),
                mic_motion: HashMap::new(),
                pending: None,
                pending_change: None,
                control_reply: None,
                scanning: false,
                tray_reveal_selection: false,
                tray_menu: false,
                tray_test_window: show_tray,
                mixer: mixer::Panel::default(),
                sender,
                results,
                updates,
                available_update: None,
                update_busy: false,
                update_status: String::new(),
                notice: String::new(),
                drag: None,
                tray_move: None,
                tray_drag: None,
                tray_rows: tray_order::Rows::default(),
                tray_drop_motion: None,
                edit: None,
                detail_tab: 0,
                detail_tab_motion: None,
                light_area: 0,
                ae_layer: 0,
                ae_layout: None,
                ae_performance: ae_performance::Editor::default(),
                ae_slider: None,
                ae_sample_pending: false,
                ae_workspace_sized: false,
                editor_restore: None,
                rog_lighting: None,
                binding: mapping::Editor::default(),
                main_detail_scroll: 0,
                main_detail_max_scroll: 0,
                ignore_tray_up: false,
                page: MainPage::Home,
                settings_tab: 0,
                prefs_motion: None,
                prefs_closing: false,
                prefs_color: false,
                prefs_placed: false,
                home_offset: 0,
                home_target: 0,
                home_max: 0,
                carousel: None,
                moving_carousel: false,
                card_drag: None,
                pointer: [None; 3],
                pressed: [None; 3],
                click_motion: [None; 3],
                clock: Instant::now(),
                entered: Instant::now(),
                expanded: None,
                last_scan: None,
                transitions: HashMap::new(),
                custom_color: [0.62, 0.35, 0.84],
                color_target: ColorTarget::Theme,
                color_hex: None,
                color_drag: None,
            };
            state.apply_chrome();
            *slot.borrow_mut() = Some(state);
        });
        APP.with(|slot| {
            let mut state = slot.borrow_mut();
            let state = state.as_mut().unwrap();
            state.set_window_icon(state.icon);
            state.refresh();
        });
        if let Some(path) = frame_probe {
            paint::probe_frames(if show_tray { tray } else { main }, path);
        }
        if show_tray {
            APP.with(|slot| slot.borrow_mut().as_mut().unwrap().show_tray(false));
        } else if !args.iter().any(|a| a == "--startup") {
            ShowWindow(main, SW_SHOW);
            UpdateWindow(main);
        }
        APP.with(|slot| slot.borrow().as_ref().unwrap().sync_motion_timer());
        update::ready(&args);
        let mut msg = zeroed();
        if motion_timer.is_null() {
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        } else {
            'event_loop: loop {
                let result = MsgWaitForMultipleObjectsEx(
                    1,
                    &motion_timer,
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                if result == WAIT_FAILED {
                    break;
                }
                if result == WAIT_OBJECT_0 {
                    APP.with(|slot| {
                        let mut app = slot.borrow_mut();
                        let state = app.as_mut().unwrap();
                        state.schedule_frame();
                        if state.frame_timer.get() != 0 {
                            state.animate();
                        }
                    });
                }
                for _ in 0..64 {
                    if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
                        break;
                    }
                    if msg.message == WM_QUIT {
                        break 'event_loop;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            windows_sys::Win32::Foundation::CloseHandle(motion_timer);
        }
        Shell_NotifyIconW(NIM_DELETE, &notify);
        APP.with(|slot| {
            if let Some(state) = slot.borrow_mut().take() {
                if state.motion_timer.is_null() && state.frame_timer.get() == 16 {
                    timeEndPeriod(1);
                }
                DestroyIcon(state.icon);
            }
        });
        DestroyWindow(tray);
        DestroyWindow(prefs);
        DestroyWindow(main);
        windows_sys::Win32::Foundation::CloseHandle(mutex);
    }
}
