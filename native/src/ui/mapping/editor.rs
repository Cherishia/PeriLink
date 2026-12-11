use super::*;

const FLOW_MS: u128 = 205;
const KEY_MS: u128 = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Source {
    Mouse(usize),
    Rog(u8),
    Ae(u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum Method {
    #[default]
    Virtual,
    Physical,
    Mouse,
    Media,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum KeySection {
    #[default]
    Main,
    Extra,
    Extended,
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum Command {
    Source(Source),
    Back,
    Method(Method),
    Section(KeySection),
    Choose(u16),
    Restore(u16),
    Capture,
    CancelCapture,
    Apply,
    Focus,
}

#[derive(Default)]
pub(in crate::ui) struct Editor {
    source: Option<Source>,
    choice: Option<u16>,
    editing: bool,
    method: Method,
    section: KeySection,
    listening: bool,
    focused: bool,
    undo_maximize: bool,
    transition: Option<(Instant, i32)>,
    pulse: Option<Instant>,
}

impl Editor {
    pub fn source(&self) -> Option<Source> {
        self.source
    }
    pub fn choice(&self) -> Option<u16> {
        self.choice
    }
    pub fn editing(&self) -> bool {
        self.editing
    }
    pub fn method(&self) -> Method {
        self.method
    }
    pub fn section(&self) -> KeySection {
        self.section
    }
    pub fn listening(&self) -> bool {
        self.listening
    }
    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn change(&mut self, command: Command) {
        match command {
            Command::Source(source) => {
                if self.source != Some(source) {
                    self.source = Some(source);
                    self.choice = None;
                    self.method = Method::Virtual;
                    self.section = KeySection::Main;
                }
                self.editing = true;
                self.listening = false;
                self.transition = Some((Instant::now(), 18));
            }
            Command::Back => {
                self.editing = false;
                self.listening = false;
                self.transition = Some((Instant::now(), -18));
            }
            Command::Method(method) => {
                self.method = method;
                self.listening = method == Method::Physical;
                self.transition = Some((Instant::now(), 10));
            }
            Command::Section(section) => {
                self.section = section;
                self.transition = Some((Instant::now(), 10));
            }
            Command::Choose(code) | Command::Restore(code) => {
                self.choice = Some(code);
                self.listening = false;
                self.pulse = Some(Instant::now());
            }
            Command::Capture => {
                self.listening = !self.listening;
                self.pulse = Some(Instant::now());
            }
            Command::CancelCapture => self.listening = false,
            Command::Apply => {
                self.listening = false;
                self.pulse = Some(Instant::now());
            }
            Command::Focus => {}
        }
    }

    pub fn reset_source(&mut self) {
        self.source = None;
        self.choice = None;
        self.method = Method::Virtual;
        self.section = KeySection::Main;
        self.change(Command::Back);
    }

    pub fn saved(&mut self, source: Source, target: u16) {
        if self.source == Some(source) && self.choice == Some(target) {
            self.choice = None;
            self.pulse = Some(Instant::now());
        }
    }

    pub fn focus(&mut self, maximize: bool) {
        self.focused = true;
        self.undo_maximize = maximize;
        self.transition = Some((Instant::now(), 14));
    }

    pub fn unfocus(&mut self) -> bool {
        if !self.focused {
            return false;
        }
        self.focused = false;
        self.transition = Some((Instant::now(), -14));
        std::mem::take(&mut self.undo_maximize)
    }

    pub fn slide(&self, motion: bool) -> i32 {
        self.transition.filter(|_| motion).map_or(0, |(at, span)| {
            let t = (at.elapsed().as_millis() as f64 / FLOW_MS as f64).min(1.);
            (f64::from(span) * (1. - t).powi(3)).round() as i32
        })
    }

    pub fn pulse(&self, motion: bool) -> f64 {
        self.pulse.filter(|_| motion).map_or(0., |at| {
            (1. - at.elapsed().as_millis() as f64 / KEY_MS as f64).clamp(0., 1.)
        })
    }

    pub fn animating(&self) -> bool {
        self.transition
            .is_some_and(|(at, _)| at.elapsed().as_millis() < FLOW_MS)
            || self
                .pulse
                .is_some_and(|at| at.elapsed().as_millis() < KEY_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_stay_with_their_source_and_a_failed_write_can_be_retried() {
        let mut editor = Editor::default();
        editor.change(Command::Source(Source::Mouse(4)));
        editor.change(Command::Method(Method::Physical));
        assert!(editor.listening());
        editor.change(Command::Choose(26));
        assert!(!editor.listening());
        editor.change(Command::Apply);
        assert_eq!(editor.choice(), Some(26));
        editor.change(Command::Back);
        editor.change(Command::Source(Source::Mouse(4)));
        assert_eq!(editor.choice(), Some(26));
        editor.change(Command::Source(Source::Mouse(3)));
        assert_eq!(editor.choice(), None);
        editor.change(Command::Choose(4));
        editor.saved(Source::Mouse(4), 26);
        assert_eq!(editor.choice(), Some(4));
        editor.saved(Source::Mouse(3), 4);
        assert_eq!(editor.choice(), None);
    }
}
