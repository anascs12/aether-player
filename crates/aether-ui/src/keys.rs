//! Translation of egui key events into [`Chord`]s understood by the key map.

use aether_core::keymap::{Chord, Modifiers};
use eframe::egui;

/// Canonical key-map name for an egui key (`None` for keys we never bind,
/// such as bare modifier keys).
pub fn key_name(key: egui::Key) -> Option<&'static str> {
    use egui::Key as K;
    Some(match key {
        K::MediaTrackNext => "MediaNext",
        K::MediaTrackPrevious => "MediaPrevious",
        K::MediaPlayPause => "MediaPlayPause",
        K::MediaStop => "MediaStop",
        K::ShiftLeft
        | K::ShiftRight
        | K::ControlLeft
        | K::ControlRight
        | K::AltLeft
        | K::AltRight
        | K::SuperLeft
        | K::SuperRight
        | K::CapsLock
        | K::NumLock
        | K::ScrollLock
        | K::Fn => return None,
        k => k.name(),
    })
}

/// Converts egui modifiers: `command` is ⌘ on macOS and Ctrl elsewhere,
/// matching the key map's `Primary`.
pub fn modifiers(m: egui::Modifiers) -> Modifiers {
    Modifiers {
        primary: m.command,
        shift: m.shift,
        alt: m.alt,
        secondary: if cfg!(target_os = "macos") {
            m.ctrl
        } else {
            m.mac_cmd
        },
    }
}

pub fn chord(key: egui::Key, m: egui::Modifiers) -> Option<Chord> {
    let name = key_name(key)?;
    let probe = Chord::parse(name)?;
    Some(Chord {
        mods: modifiers(m),
        key: probe.key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_core::keymap::{Action, KeyMap};

    #[test]
    fn maps_default_bindings() {
        let km = KeyMap::defaults();
        let none = egui::Modifiers::NONE;
        let cmd = egui::Modifiers::COMMAND;
        assert_eq!(
            km.action_for(&chord(egui::Key::Space, none).unwrap()),
            Some(Action::TogglePlay)
        );
        assert_eq!(
            km.action_for(&chord(egui::Key::ArrowRight, none).unwrap()),
            Some(Action::SeekForward)
        );
        assert_eq!(
            km.action_for(&chord(egui::Key::ArrowRight, egui::Modifiers::SHIFT).unwrap()),
            Some(Action::SeekForwardLarge)
        );
        assert_eq!(
            km.action_for(&chord(egui::Key::O, cmd).unwrap()),
            Some(Action::OpenFile)
        );
        assert_eq!(
            km.action_for(&chord(egui::Key::Comma, cmd).unwrap()),
            Some(Action::Preferences)
        );
        assert_eq!(
            km.action_for(&chord(egui::Key::CloseBracket, none).unwrap()),
            Some(Action::SpeedUp)
        );
        assert_eq!(
            km.action_for(&chord(egui::Key::MediaTrackNext, none).unwrap()),
            Some(Action::NextItem)
        );
        assert_eq!(
            km.action_for(&chord(egui::Key::Period, none).unwrap()),
            Some(Action::StepFrame)
        );
        assert!(chord(egui::Key::ShiftLeft, none).is_none());
    }
}
