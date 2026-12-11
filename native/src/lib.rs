pub mod audio;
pub mod devices;
pub mod settings;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{Controls, MouseChange};

    #[test]
    fn tray_identity_uses_both_stable_and_legacy_keys() {
        let mut mouse =
            devices::Device::new("ROG OMNI/test/0B05:1B65".into(), "mouse", "鼠标", "2.4G");
        mouse.aliases.push("USB-old/鼠标".into());
        assert!(mouse.matches_pin(&settings::hash("USB-old/鼠标", 16)));
        assert!(mouse.matches_pin(&mouse.pin()));
        assert!(!mouse.matches_pin(&settings::hash("USB-other/鼠标", 16)));
    }

    #[test]
    #[ignore = "requires an awake Harpe Ace Mini and connected AE64 Pro"]
    fn device_custom_settings_roundtrip() {
        use devices::peripherals::{keyboard_change, LightChange};
        let _com = audio::Apartment::enter().unwrap();
        let inventory = devices::scan(&Default::default());
        let mut confirmed = 0;
        for device in inventory {
            match device.controls {
                Controls::Mouse { pairing, path } => {
                    let Ok(original) = devices::mouse(&pairing, &path, None) else {
                        continue;
                    };
                    if let Some(previous) = original.angle {
                        let next = if previous <= 15 {
                            previous + 5
                        } else {
                            previous - 5
                        };
                        let changed =
                            devices::mouse(&pairing, &path, Some(MouseChange::Angle(next)));
                        let restored =
                            devices::mouse(&pairing, &path, Some(MouseChange::Angle(previous)));
                        assert_eq!(restored.unwrap().angle, Some(previous));
                        assert_eq!(changed.unwrap().angle, Some(next));
                        println!("Harpe sensor angle written, verified and restored.");
                        confirmed += 1;
                    }
                }
                Controls::Keyboard { path } => {
                    let original = keyboard_change(&path, None).unwrap();
                    let slot = if original.selected == 2 { 3 } else { 2 };
                    let (r, g, b) = original.colors[slot];
                    let color = [r ^ 1, g, b];
                    let written = keyboard_change(&path, Some(LightChange::Color(slot, color)));
                    let restored =
                        keyboard_change(&path, Some(LightChange::Color(slot, [r, g, b]))).unwrap();
                    assert_eq!(restored.colors, original.colors);
                    assert_eq!(
                        keyboard_change(&path, Some(LightChange::Select(original.selected)))
                            .unwrap()
                            .selected,
                        original.selected
                    );
                    assert_eq!(
                        written.unwrap().colors[slot],
                        (color[0], color[1], color[2])
                    );
                    println!("AE64 Pro custom RGB written, verified and restored.");
                    confirmed += 1;
                    if original.mode < 20 {
                        let next = (original.mode + 1) % 20;
                        let written = keyboard_change(&path, Some(LightChange::Effect(next)));
                        let restored =
                            keyboard_change(&path, Some(LightChange::Effect(original.mode)));
                        assert_eq!(restored.unwrap().mode, original.mode);
                        assert_eq!(written.unwrap().mode, next);
                        let zone = 2;
                        let was_on = original.zones & zone != 0;
                        let written =
                            keyboard_change(&path, Some(LightChange::Zone(zone, !was_on)));
                        let restored =
                            keyboard_change(&path, Some(LightChange::Zone(zone, was_on)));
                        assert_eq!(restored.unwrap().zones, original.zones);
                        assert_eq!(written.unwrap().zones, original.zones ^ zone);
                        println!("AE64 Pro effect and independent light zone each verified and restored.");
                    }
                }
                _ => {}
            }
        }
        assert!(confirmed > 0);
    }

    #[test]
    #[ignore = "requires a connected AE64 Pro"]
    fn ae64_layers_and_decoration_roundtrip() {
        use devices::peripherals::{ae64_mapping, keyboard_area_change, AeMapping, LightChange};
        let _com = audio::Apartment::enter().unwrap();
        let inventory = devices::scan(&Default::default());
        let path = inventory
            .iter()
            .find_map(|device| match &device.controls {
                Controls::Keyboard { path } => Some(path),
                _ => None,
            })
            .expect("AE64 Pro not connected");
        let original = keyboard_area_change(path, 1, None).unwrap();
        let led = original.decoration.as_ref().expect("decoration zone");
        println!(
            "AE64 decoration mode {} brightness {} selected {}",
            led.mode, led.brightness, led.selected
        );
        for layer in 0..=3 {
            let layout = ae64_mapping(path, AeMapping::Read(layer)).unwrap();
            println!("AE64 layer {layer}, {} keys", layout.keys.len());
            assert!((60..=70).contains(&layout.keys.len()));
        }
        let board = ae64_mapping(path, AeMapping::Read(0)).unwrap();
        let key = board.keys.iter().find(|key| key.base == 0x4f).unwrap();
        let handle = devices::hid::command(path).unwrap();
        let query = [0, 3, 3, 3, key.row, key.col];
        let stored = devices::hid::exchange(&handle, 65, &query, &query).unwrap();
        let saved = u16::from_le_bytes([stored[6], stored[7]]);
        drop(handle);
        let attempt = |target| {
            ae64_mapping(
                path,
                AeMapping::Bind {
                    layer: 3,
                    row: key.row,
                    col: key.col,
                    target,
                },
            )
        };
        let next = if saved == 104 { 105 } else { 104 };
        let written = attempt(next);
        let restored = attempt(saved);
        let read = |layout: devices::peripherals::AeLayout| {
            layout
                .keys
                .into_iter()
                .find(|candidate| (candidate.row, candidate.col) == (key.row, key.col))
                .unwrap()
                .current
        };
        assert_eq!(read(restored.unwrap()), saved);
        assert_eq!(read(written.unwrap()), next);
        println!("AE64 single-key Fn3 change read back and restored.");
        let slot = if led.selected == 2 { 3 } else { 2 };
        let (red, green, blue) = led.colors[slot];
        let next = [red ^ 1, green, blue];
        let result = keyboard_area_change(path, 1, Some(LightChange::Color(slot, next)));
        let restored_color =
            keyboard_area_change(path, 1, Some(LightChange::Color(slot, [red, green, blue])));
        let restored = keyboard_area_change(path, 1, Some(LightChange::Select(led.selected)));
        assert_eq!(
            restored_color.unwrap().decoration.unwrap().colors,
            led.colors
        );
        assert_eq!(restored.unwrap().decoration.unwrap().selected, led.selected);
        let result = result.unwrap();
        assert_eq!(
            result.decoration.unwrap().colors[slot],
            (next[0], next[1], next[2])
        );
        assert_eq!(result.keys.colors, original.keys.colors);
        assert_eq!(result.keys.selected, original.keys.selected);
        println!("Decoration RGB verified independently of the main keyboard and restored.");
    }

    #[test]
    #[ignore = "requires an awake ROG Azoth"]
    fn azoth_preset_roundtrip() {
        use devices::peripherals::{rog_keyboard, RogChange};
        let _com = audio::Apartment::enter().unwrap();
        let inventory = devices::scan(&Default::default());
        let controls = &inventory
            .iter()
            .find(|d| {
                matches!(
                    d.controls,
                    Controls::RogKeyboard {
                        product: 0x1a85,
                        ..
                    }
                )
            })
            .unwrap()
            .controls;
        let original = rog_keyboard(controls, None).unwrap();
        for mode in 0..10 {
            let preset = rog_keyboard(controls, Some(RogChange::Preview(mode))).unwrap();
            assert_eq!(preset.mode, original.mode);
            assert_eq!(preset.effect.unwrap().mode, mode);
        }
        let light = original.effect.unwrap();
        let intended = if light.brightness >= 100 {
            99
        } else {
            light.brightness + 1
        };
        let write = |brightness| {
            rog_keyboard(
                controls,
                Some(RogChange::Effect {
                    mode: light.mode,
                    color: None,
                    brightness,
                    speed: light.speed,
                }),
            )
        };
        let changed = write(intended);
        let restored = write(light.brightness);
        assert_eq!(
            restored.unwrap().effect.unwrap().brightness,
            light.brightness
        );
        assert_eq!(changed.unwrap().effect.unwrap().brightness, intended);
        println!("Azoth ten presets read; active brightness written, read back, and restored.");
    }

    #[test]
    #[ignore = "requires the test PC's Harpe Ace Mini, AE64 Pro and HyperX Cloud III"]
    fn connected_controls_roundtrip() {
        let _com = audio::Apartment::enter().unwrap();
        let actual = devices::scan(&Default::default());
        let Controls::Mouse { pairing, path } = &actual
            .iter()
            .find(|d| matches!(d.controls, Controls::Mouse { .. }))
            .unwrap()
            .controls
        else {
            unreachable!()
        };
        let original = devices::mouse(pairing, path, None).unwrap();
        let next = (original.stage + 1) % original.levels.len();
        let switched = devices::mouse(pairing, path, Some(MouseChange::Stage(next)));
        let restored = devices::mouse(pairing, path, Some(MouseChange::Stage(original.stage)));
        assert_eq!(restored.unwrap().stage, original.stage);
        assert_eq!(switched.unwrap().stage, next);

        let slot = if original.stage == 0 { 1 } else { 0 };
        assert_ne!(slot, original.stage);
        let value = original.levels[slot].0;
        let edit_400 = devices::mouse(pairing, path, Some(MouseChange::Level(slot, 400)));
        let edit_600 = devices::mouse(pairing, path, Some(MouseChange::Level(slot, 600)));
        let restored = devices::mouse(pairing, path, Some(MouseChange::Level(slot, value)));
        assert_eq!(restored.unwrap().levels[slot], (value, value));
        assert_eq!(edit_400.unwrap().levels[slot], (400, 400));
        assert_eq!(edit_600.unwrap().levels[slot], (600, 600));
        println!(
            "Harpe Ace Mini stage switched and restored; 400 and 600 DPI written and read back."
        );
        let original_rate = original.rate.unwrap();
        let rate = if original_rate == 2 { 3 } else { 2 };
        let switched = devices::mouse(pairing, path, Some(MouseChange::Rate(rate)));
        let restored = devices::mouse(pairing, path, Some(MouseChange::Rate(original_rate)));
        assert_eq!(restored.unwrap().rate, Some(original_rate));
        assert_eq!(switched.unwrap().rate, Some(rate));
        let snapping = original.snapping.unwrap();
        let switched = devices::mouse(pairing, path, Some(MouseChange::Snapping(!snapping)));
        let restored = devices::mouse(pairing, path, Some(MouseChange::Snapping(snapping)));
        assert_eq!(restored.unwrap().snapping, Some(snapping));
        assert_eq!(switched.unwrap().snapping, Some(!snapping));
        println!("Harpe Ace Mini report rate and angle snapping switched and restored.");
        let buttons = original.buttons.expect("mouse bindings");
        let saved = buttons[3];
        if devices::keymap::binding_name(false, saved).is_some() {
            let key = if saved == 0x41 { 0x42 } else { 0x41 };
            let changed = devices::mouse(pairing, path, Some(MouseChange::Bind(3, key)));
            let restored = devices::mouse(pairing, path, Some(MouseChange::Bind(3, saved)));
            assert_eq!(restored.unwrap().buttons, Some(buttons));
            assert_eq!(changed.unwrap().buttons.unwrap()[3], key);
            println!("Harpe mouse button mapped to a function key, read back, and restored.");
        }
        if let Some(azoth) = actual
            .iter()
            .find(|d| matches!(d.controls, Controls::RogKeyboard { .. }))
        {
            let found = devices::peripherals::rog_keyboard(&azoth.controls, None).unwrap();
            assert!((1..=6).contains(&found.profile));
            println!("Azoth hardware profile and lighting effect read.");
        }
        let Controls::Keyboard { path } = &actual
            .iter()
            .find(|d| d.name == "Everglide AE64 Pro")
            .unwrap()
            .controls
        else {
            unreachable!()
        };
        let original = devices::keyboard(path, None).unwrap().selected;
        let next = if original == 4 { 3 } else { 4 };
        let edited = devices::keyboard(path, Some(next));
        let restored = devices::keyboard(path, Some(original));
        assert_eq!(restored.unwrap().selected, original);
        assert_eq!(edited.unwrap().selected, next);
        println!("AE64 Pro palette switched and restored.");

        for device in actual
            .iter()
            .filter(|d| d.name == "HyperX Cloud III" || d.name == "XB13")
        {
            if let Controls::Audio { output, input } = &device.controls {
                if let Some(output) = output {
                    let volume = audio::volume(&output.id, None).unwrap();
                    assert_eq!(audio::volume(&output.id, Some(volume)).unwrap(), volume);
                }
                if let Some(input) = input {
                    let mute = audio::microphone(&input.id, None).unwrap();
                    assert_eq!(audio::microphone(&input.id, Some(mute)).unwrap(), mute);
                }
                println!(
                    "{} Windows audio endpoint write/read verified.",
                    device.name
                );
            }
        }
    }
}
