#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub use perilink_core::{audio, devices, settings};
mod ui;

fn main() -> windows::core::Result<()> {
    let _com = audio::Apartment::enter()?;
    ui::run();
    Ok(())
}
