//! Device wire codes for single-key, mouse, and multimedia bindings.

#[derive(Clone, Copy)]
pub struct Key {
    pub hid: u8,
    pub rog: u8,
    pub name: &'static str,
}

pub fn keyboard(id: u8) -> Option<Key> {
    const LETTERS: [&str; 26] = [
        "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R",
        "S", "T", "U", "V", "W", "X", "Y", "Z",
    ];
    const ROG_LETTERS: [u8; 26] = [
        0x1f, 0x32, 0x30, 0x21, 0x13, 0x22, 0x23, 0x24, 0x18, 0x25, 0x26, 0x27, 0x34, 0x33, 0x19,
        0x1a, 0x11, 0x14, 0x20, 0x15, 0x17, 0x31, 0x12, 0x2f, 0x16, 0x2e,
    ];
    const NUMBERS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
    const FUNCTIONS: [&str; 24] = [
        "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14",
        "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
    ];
    let (rog, name) = match id {
        4..=29 => (
            ROG_LETTERS[usize::from(id - 4)],
            LETTERS[usize::from(id - 4)],
        ),
        30..=39 => (id - 28, NUMBERS[usize::from(id - 30)]),
        58..=69 => (id + 0x36, FUNCTIONS[usize::from(id - 58)]),
        104..=115 => (0, FUNCTIONS[usize::from(id - 92)]),
        40 => (0x2b, "Enter"),
        41 => (0x6e, "Esc"),
        42 => (0x0f, "退格"),
        43 => (0x10, "Tab"),
        44 => (0x3d, "空格"),
        45 => (0x0c, "-"),
        46 => (0x0d, "="),
        47 => (0x1b, "["),
        48 => (0x1c, "]"),
        49 => (0x1d, "\\"),
        50 => (0x2a, "#"),
        51 => (0x28, ";"),
        52 => (0x29, "'"),
        53 => (0x01, "~"),
        54 => (0x35, ","),
        55 => (0x36, "."),
        56 => (0x37, "/"),
        57 => (0x1e, "Caps"),
        70 => (0x7c, "PrtSc"),
        71 => (0x7d, "ScrLk"),
        72 => (0x7e, "Pause"),
        73 => (0x4b, "Ins"),
        74 => (0x50, "Home"),
        75 => (0x55, "PgUp"),
        76 => (0x4c, "Del"),
        77 => (0x51, "End"),
        78 => (0x56, "PgDn"),
        79 => (0x59, "→"),
        80 => (0x4f, "←"),
        81 => (0x54, "↓"),
        82 => (0x53, "↑"),
        83 => (0x5a, "Num Lock"),
        84 => (0x5f, "Num /"),
        85 => (0x64, "Num ×"),
        86 => (0x69, "Num −"),
        87 => (0x6a, "Num +"),
        88 => (0x6c, "Num Enter"),
        89 => (0x5d, "Num 1"),
        90 => (0x62, "Num 2"),
        91 => (0x67, "Num 3"),
        92 => (0x5c, "Num 4"),
        93 => (0x61, "Num 5"),
        94 => (0x66, "Num 6"),
        95 => (0x5b, "Num 7"),
        96 => (0x60, "Num 8"),
        97 => (0x65, "Num 9"),
        98 => (0x63, "Num 0"),
        99 => (0x68, "Num ."),
        100 => (0x2d, "<>"),
        101 => (0x41, "菜单"),
        224 => (0x3a, "左 Ctrl"),
        225 => (0x2c, "左 Shift"),
        226 => (0x3c, "左 Alt"),
        227 => (0x3b, "左 Win"),
        228 => (0x40, "右 Ctrl"),
        229 => (0x39, "右 Shift"),
        230 => (0x3e, "右 Alt"),
        231 => (0x80, "右 Win"),
        _ => return None,
    };
    Some(Key { hid: id, rog, name })
}

pub fn keyboard_keys() -> impl Iterator<Item = Key> {
    (4..=231).filter_map(keyboard)
}

pub const MOUSE_BUTTONS: [(u16, &str); 8] = [
    (0x01f0, "左键"),
    (0x01f1, "右键"),
    (0x01f2, "滚轮按下"),
    (0x01e4, "后侧键"),
    (0x01e5, "前侧键"),
    (0x01e6, "DPI 键"),
    (0x01e8, "向上滚动"),
    (0x01e9, "向下滚动"),
];

const MOUSE_ACTIONS: [(u16, &str); 9] = [
    (0x01f0, "左键"),
    (0x01f1, "右键"),
    (0x01f2, "中键"),
    (0x01e4, "浏览器后退"),
    (0x01e5, "浏览器前进"),
    (0x01e8, "向上滚动"),
    (0x01e9, "向下滚动"),
    (0x01e6, "切换 DPI"),
    (0x0000, "禁用"),
];
const MEDIA: [(u16, u16, &str); 7] = [
    (0xf0, 0xb7, "播放 / 暂停"),
    (0xf1, 0xb6, "停止"),
    (0xf2, 0xb5, "下一首"),
    (0xf3, 0xb4, "上一首"),
    (0xf4, 0xb8, "静音"),
    (0xf5, 0xbc, "音量降低"),
    (0xf6, 0xbb, "音量提高"),
];

pub fn mouse_actions(rog_keyboard: bool) -> impl Iterator<Item = (u16, &'static str)> {
    MOUSE_ACTIONS
        .into_iter()
        .filter(move |(code, _)| !rog_keyboard || matches!(code, 0x1f0..=0x1f2 | 0x1e8 | 0x1e9))
}
pub fn media_actions(rog_keyboard: bool) -> impl Iterator<Item = (u16, &'static str)> {
    MEDIA
        .into_iter()
        .map(move |(mouse, rog, name)| (if rog_keyboard { rog } else { mouse }, name))
}

pub fn binding_name(rog_keyboard: bool, code: u16) -> Option<&'static str> {
    mouse_actions(rog_keyboard)
        .chain(media_actions(rog_keyboard))
        .find(|(n, _)| *n == code)
        .map(|(_, name)| name)
        .or_else(|| {
            keyboard_keys()
                .find(|key| {
                    code != 0
                        && code
                            == if rog_keyboard {
                                u16::from(key.rog)
                            } else {
                                u16::from(key.hid)
                            }
                })
                .map(|key| key.name)
        })
}

pub fn physical_key(vk: u16, scan: u8, extended: bool) -> Option<Key> {
    let hid = match vk {
        0x41..=0x5a => (vk - 0x41 + 4) as u8,
        0x31..=0x39 => (vk - 0x31 + 30) as u8,
        0x30 => 39,
        0x70..=0x7b => (vk - 0x70 + 58) as u8,
        0x7c..=0x87 => (vk - 0x7c + 104) as u8,
        0x0d if extended => 88,
        0x0d => 40,
        0x1b => 41,
        8 => 42,
        9 => 43,
        0x20 => 44,
        0xbd => 45,
        0xbb => 46,
        0xdb => 47,
        0xdd => 48,
        0xdc => 49,
        0xba => 51,
        0xde => 52,
        0xc0 => 53,
        0xbc => 54,
        0xbe => 55,
        0xbf => 56,
        0x14 => 57,
        0x2c => 70,
        0x91 => 71,
        0x13 => 72,
        0x2d => 73,
        0x24 => 74,
        0x21 => 75,
        0x2e => 76,
        0x23 => 77,
        0x22 => 78,
        0x27 => 79,
        0x25 => 80,
        0x28 => 81,
        0x26 => 82,
        0x90 => 83,
        0x6f => 84,
        0x6a => 85,
        0x6d => 86,
        0x6b => 87,
        0x61..=0x69 => (vk - 0x61 + 89) as u8,
        0x60 => 98,
        0x6e => 99,
        0xe2 => 100,
        0x5d => 101,
        0x11 if extended => 228,
        0x11 => 224,
        0x10 if scan == 0x36 => 229,
        0x10 => 225,
        0x12 if extended => 230,
        0x12 => 226,
        0x5b => 227,
        0x5c => 231,
        _ => return None,
    };
    keyboard(hid)
}

/// Key widths are in quarter-key units. A zero usage is a hardware-only key or the screen.
pub const AZOTH_ROWS: [&[(u8, u8)]; 6] = [
    &[
        (41, 4),
        (58, 4),
        (59, 4),
        (60, 4),
        (61, 4),
        (62, 4),
        (63, 4),
        (64, 4),
        (65, 4),
        (66, 4),
        (67, 4),
        (68, 4),
        (69, 4),
        (0, 12),
    ],
    &[
        (53, 4),
        (30, 4),
        (31, 4),
        (32, 4),
        (33, 4),
        (34, 4),
        (35, 4),
        (36, 4),
        (37, 4),
        (38, 4),
        (39, 4),
        (45, 4),
        (46, 4),
        (42, 8),
        (73, 4),
    ],
    &[
        (43, 6),
        (20, 4),
        (26, 4),
        (8, 4),
        (21, 4),
        (23, 4),
        (28, 4),
        (24, 4),
        (12, 4),
        (18, 4),
        (19, 4),
        (47, 4),
        (48, 4),
        (49, 6),
        (76, 4),
    ],
    &[
        (57, 7),
        (4, 4),
        (22, 4),
        (7, 4),
        (9, 4),
        (10, 4),
        (11, 4),
        (13, 4),
        (14, 4),
        (15, 4),
        (51, 4),
        (52, 4),
        (40, 9),
        (75, 4),
    ],
    &[
        (225, 9),
        (29, 4),
        (27, 4),
        (6, 4),
        (25, 4),
        (5, 4),
        (17, 4),
        (16, 4),
        (54, 4),
        (55, 4),
        (56, 4),
        (229, 7),
        (82, 4),
        (78, 4),
    ],
    &[
        (224, 5),
        (227, 5),
        (226, 5),
        (44, 25),
        (230, 4),
        (0, 4),
        (228, 4),
        (80, 4),
        (81, 4),
        (79, 4),
    ],
];
