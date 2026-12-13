//! Keyboard actions, chord parsing, defaults and conflict detection.
//!
//! Chords are stored as text ("Primary+Shift+O"). `Primary` means ⌘ on macOS
//! and Ctrl elsewhere, so one default table serves every platform.

use std::collections::BTreeMap;
use std::fmt;

macro_rules! actions {
    ($($variant:ident => $name:literal, $label:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Action { $($variant),* }
        impl Action {
            pub const ALL: &[Action] = &[$(Action::$variant),*];
            /// Stable identifier used in the settings file.
            pub fn id(self) -> &'static str { match self { $(Action::$variant => $name),* } }
            /// Human-readable label for menus and the shortcut editor.
            pub fn label(self) -> &'static str { match self { $(Action::$variant => $label),* } }
            pub fn from_id(id: &str) -> Option<Self> { match id { $($name => Some(Action::$variant),)* _ => None } }
        }
    };
}

actions! {
    TogglePlay => "toggle_play", "Play / Pause";
    Stop => "stop", "Stop";
    SeekForward => "seek_forward", "Skip Forward";
    SeekBackward => "seek_backward", "Skip Backward";
    SeekForwardLarge => "seek_forward_large", "Jump Forward";
    SeekBackwardLarge => "seek_backward_large", "Jump Backward";
    StepFrame => "step_frame", "Next Frame";
    VolumeUp => "volume_up", "Volume Up";
    VolumeDown => "volume_down", "Volume Down";
    ToggleMute => "toggle_mute", "Mute";
    ToggleFullscreen => "toggle_fullscreen", "Full Screen";
    Escape => "escape", "Exit Full Screen / Close";
    NextItem => "next_item", "Next Item";
    PreviousItem => "previous_item", "Previous Item";
    NextChapter => "next_chapter", "Next Chapter";
    PreviousChapter => "previous_chapter", "Previous Chapter";
    CycleSubtitles => "cycle_subtitles", "Cycle Subtitles";
    CycleAudio => "cycle_audio", "Cycle Audio Track";
    SubtitleDelayUp => "subtitle_delay_up", "Subtitle Delay +";
    SubtitleDelayDown => "subtitle_delay_down", "Subtitle Delay −";
    AudioDelayUp => "audio_delay_up", "Audio Delay +";
    AudioDelayDown => "audio_delay_down", "Audio Delay −";
    SpeedUp => "speed_up", "Faster";
    SpeedDown => "speed_down", "Slower";
    SpeedReset => "speed_reset", "Normal Speed";
    ToggleAbLoop => "toggle_ab_loop", "A-B Loop";
    Screenshot => "screenshot", "Take Screenshot";
    OpenFile => "open_file", "Open File…";
    OpenFolder => "open_folder", "Open Folder…";
    OpenUrl => "open_url", "Open Location…";
    GoToTime => "go_to_time", "Go to Time…";
    Preferences => "preferences", "Settings…";
    ToggleSidebar => "toggle_sidebar", "Show Sidebar";
    TogglePlaylist => "toggle_playlist", "Show Playlist";
    MediaInfo => "media_info", "Media Information";
    Effects => "effects", "Effects and Filters";
    ToggleStats => "toggle_stats", "Playback Statistics";
    ToggleOnTop => "toggle_on_top", "Float on Top";
    Quit => "quit", "Quit";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Modifiers {
    /// ⌘ on macOS, Ctrl elsewhere.
    pub primary: bool,
    pub shift: bool,
    pub alt: bool,
    /// The *other* control key (Ctrl on macOS, Super/Win elsewhere).
    pub secondary: bool,
}

/// A key plus modifiers, e.g. `Primary+Shift+O`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Chord {
    pub mods: Modifiers,
    /// Canonical key name: "A"…"Z", "0"…"9", "Space", "Left", "F11", "Comma"…
    pub key: String,
}

const NAMED_KEYS: &[&str] = &[
    "Space",
    "Enter",
    "Escape",
    "Tab",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Left",
    "Right",
    "Up",
    "Down",
    "Comma",
    "Period",
    "Slash",
    "Semicolon",
    "Minus",
    "Equals",
    "Plus",
    "OpenBracket",
    "CloseBracket",
    "Backslash",
    "Quote",
    "Backtick",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "MediaPlayPause",
    "MediaNext",
    "MediaPrevious",
    "MediaStop",
];

impl Chord {
    pub fn parse(s: &str) -> Option<Self> {
        let mut mods = Modifiers::default();
        let parts: Vec<&str> = s.split('+').map(str::trim).collect();
        // "Primary++" would split oddly; we use "Plus" as the key name instead.
        let (key, mod_parts) = parts.split_last()?;
        for m in mod_parts {
            match m.to_ascii_lowercase().as_str() {
                "primary" | "cmd" | "command" | "mod" => mods.primary = true,
                "ctrl" | "control" => {
                    if cfg!(target_os = "macos") {
                        mods.secondary = true
                    } else {
                        mods.primary = true
                    }
                }
                "shift" => mods.shift = true,
                "alt" | "option" | "opt" => mods.alt = true,
                "super" | "win" | "meta" => mods.secondary = true,
                _ => return None,
            }
        }
        let key = canonical_key(key)?;
        Some(Self { mods, key })
    }

    pub fn plain(key: &str) -> Self {
        Self {
            mods: Modifiers::default(),
            key: key.into(),
        }
    }

    /// Platform-appropriate display: "⌘⇧O" on macOS, "Ctrl+Shift+O" elsewhere.
    pub fn display(&self) -> String {
        let key = match self.key.as_str() {
            "Left" => "←",
            "Right" => "→",
            "Up" => "↑",
            "Down" => "↓",
            "Comma" => ",",
            "Period" => ".",
            "Slash" => "/",
            "Minus" => "−",
            "Equals" => "=",
            "Plus" => "+",
            "OpenBracket" => "[",
            "CloseBracket" => "]",
            "Escape" => "Esc",
            k => k,
        };
        if cfg!(target_os = "macos") {
            let mut s = String::new();
            if self.mods.secondary {
                s.push('⌃');
            }
            if self.mods.alt {
                s.push('⌥');
            }
            if self.mods.shift {
                s.push('⇧');
            }
            if self.mods.primary {
                s.push('⌘');
            }
            s.push_str(key);
            s
        } else {
            let mut v: Vec<&str> = Vec::new();
            if self.mods.primary {
                v.push("Ctrl");
            }
            if self.mods.secondary {
                v.push("Super");
            }
            if self.mods.alt {
                v.push("Alt");
            }
            if self.mods.shift {
                v.push("Shift");
            }
            v.push(key);
            v.join("+")
        }
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut v: Vec<&str> = Vec::new();
        if self.mods.primary {
            v.push("Primary");
        }
        if self.mods.secondary {
            v.push("Super");
        }
        if self.mods.alt {
            v.push("Alt");
        }
        if self.mods.shift {
            v.push("Shift");
        }
        v.push(&self.key);
        f.write_str(&v.join("+"))
    }
}

fn canonical_key(k: &str) -> Option<String> {
    if k.chars().count() == 1 {
        let c = k.chars().next()?;
        if c.is_ascii_alphanumeric() {
            return Some(c.to_ascii_uppercase().to_string());
        }
        let named = match c {
            ' ' => "Space",
            ',' => "Comma",
            '.' => "Period",
            '/' => "Slash",
            ';' => "Semicolon",
            '-' => "Minus",
            '=' => "Equals",
            '[' => "OpenBracket",
            ']' => "CloseBracket",
            '\\' => "Backslash",
            '\'' => "Quote",
            '`' => "Backtick",
            _ => return None,
        };
        return Some(named.into());
    }
    NAMED_KEYS
        .iter()
        .find(|n| n.eq_ignore_ascii_case(k))
        .map(|n| (*n).to_owned())
}

/// Default bindings (as chord strings) for each action.
pub fn default_bindings() -> Vec<(Action, &'static [&'static str])> {
    use Action::*;
    vec![
        (TogglePlay, &["Space", "MediaPlayPause"]),
        (Stop, &["MediaStop"]),
        (SeekForward, &["Right"]),
        (SeekBackward, &["Left"]),
        (SeekForwardLarge, &["Shift+Right"]),
        (SeekBackwardLarge, &["Shift+Left"]),
        (StepFrame, &["Period"]),
        (VolumeUp, &["Up"]),
        (VolumeDown, &["Down"]),
        (ToggleMute, &["M"]),
        (ToggleFullscreen, &["F", "Primary+Shift+F"]),
        (Escape, &["Escape"]),
        (NextItem, &["N", "MediaNext"]),
        (PreviousItem, &["P", "MediaPrevious"]),
        (NextChapter, &["PageDown"]),
        (PreviousChapter, &["PageUp"]),
        (CycleSubtitles, &["S"]),
        (CycleAudio, &["A"]),
        (SubtitleDelayUp, &["H"]),
        (SubtitleDelayDown, &["G"]),
        (AudioDelayUp, &["K"]),
        (AudioDelayDown, &["J"]),
        (SpeedUp, &["CloseBracket"]),
        (SpeedDown, &["OpenBracket"]),
        (SpeedReset, &["Backspace"]),
        (ToggleAbLoop, &["L"]),
        (Screenshot, &["Primary+Alt+S"]),
        (OpenFile, &["Primary+O"]),
        (OpenFolder, &["Primary+Shift+O"]),
        (OpenUrl, &["Primary+L"]),
        (GoToTime, &["Primary+G"]),
        (Preferences, &["Primary+Comma"]),
        (ToggleSidebar, &["Primary+Alt+B"]),
        (TogglePlaylist, &["Primary+Alt+P"]),
        (MediaInfo, &["Primary+I"]),
        (Effects, &["Primary+E"]),
        (ToggleStats, &["Primary+Shift+I"]),
        (ToggleOnTop, &["Primary+T"]),
        (Quit, &["Primary+Q"]),
    ]
}

/// The effective key map: defaults merged with user overrides.
#[derive(Debug, Clone, Default)]
pub struct KeyMap {
    bindings: BTreeMap<Action, Vec<Chord>>,
}

impl KeyMap {
    pub fn defaults() -> Self {
        let mut m = Self::default();
        for (a, chords) in default_bindings() {
            m.bindings
                .insert(a, chords.iter().filter_map(|c| Chord::parse(c)).collect());
        }
        m
    }

    /// Applies overrides from settings (`action id → chords`). Unknown action
    /// ids and unparsable chords are reported in the returned list.
    pub fn with_overrides(overrides: &BTreeMap<String, Vec<String>>) -> (Self, Vec<String>) {
        let mut m = Self::defaults();
        let mut problems = Vec::new();
        for (id, chords) in overrides {
            let Some(a) = Action::from_id(id) else {
                problems.push(format!("unknown action \u{201c}{id}\u{201d}"));
                continue;
            };
            let mut parsed = Vec::new();
            for c in chords {
                match Chord::parse(c) {
                    Some(ch) => parsed.push(ch),
                    None => problems.push(format!(
                        "invalid shortcut \u{201c}{c}\u{201d} for {}",
                        a.label()
                    )),
                }
            }
            m.bindings.insert(a, parsed);
        }
        (m, problems)
    }

    pub fn chords(&self, a: Action) -> &[Chord] {
        self.bindings.get(&a).map_or(&[], Vec::as_slice)
    }

    pub fn set(&mut self, a: Action, chords: Vec<Chord>) {
        self.bindings.insert(a, chords);
    }

    /// Looks up the action for a pressed chord.
    pub fn action_for(&self, chord: &Chord) -> Option<Action> {
        self.bindings
            .iter()
            .find(|(_, cs)| cs.contains(chord))
            .map(|(a, _)| *a)
    }

    /// Chords bound to more than one action.
    pub fn conflicts(&self) -> Vec<(Chord, Vec<Action>)> {
        let mut by_chord: BTreeMap<&Chord, Vec<Action>> = BTreeMap::new();
        for (a, cs) in &self.bindings {
            for c in cs {
                by_chord.entry(c).or_default().push(*a);
            }
        }
        by_chord
            .into_iter()
            .filter(|(_, v)| v.len() > 1)
            .map(|(c, v)| (c.clone(), v))
            .collect()
    }

    /// Overrides relative to defaults, for saving into settings.
    pub fn to_overrides(&self) -> BTreeMap<String, Vec<String>> {
        let d = Self::defaults();
        self.bindings
            .iter()
            .filter(|(a, cs)| d.chords(**a) != cs.as_slice())
            .map(|(a, cs)| {
                (
                    a.id().to_owned(),
                    cs.iter().map(ToString::to_string).collect(),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chords() {
        let c = Chord::parse("Primary+Shift+o").unwrap();
        assert!(c.mods.primary && c.mods.shift && !c.mods.alt);
        assert_eq!(c.key, "O");
        assert_eq!(Chord::parse("space").unwrap().key, "Space");
        assert_eq!(Chord::parse(",").unwrap().key, "Comma");
        assert!(Chord::parse("Hyper+X").is_none());
        assert!(Chord::parse("Primary+NotAKey").is_none());
        assert_eq!(
            Chord::parse("Primary+Shift+O").unwrap().to_string(),
            "Primary+Shift+O"
        );
    }

    #[test]
    fn defaults_have_no_conflicts_and_every_action_is_bound() {
        let m = KeyMap::defaults();
        assert!(m.conflicts().is_empty(), "{:?}", m.conflicts());
        for a in Action::ALL {
            assert!(!m.chords(*a).is_empty(), "{a:?} unbound");
        }
        assert_eq!(
            m.action_for(&Chord::plain("Space")),
            Some(Action::TogglePlay)
        );
    }

    #[test]
    fn overrides_and_conflicts() {
        let mut o = BTreeMap::new();
        o.insert("toggle_mute".to_string(), vec!["Space".to_string()]);
        o.insert("bogus".to_string(), vec![]);
        o.insert("stop".to_string(), vec!["Primary+???".to_string()]);
        let (m, problems) = KeyMap::with_overrides(&o);
        assert_eq!(problems.len(), 2);
        let c = m.conflicts();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].1, vec![Action::TogglePlay, Action::ToggleMute]);
        let saved = m.to_overrides();
        assert_eq!(saved.get("toggle_mute"), Some(&vec!["Space".to_string()]));
        assert!(!saved.contains_key("seek_forward"));
    }

    #[test]
    fn action_ids_round_trip() {
        for a in Action::ALL {
            assert_eq!(Action::from_id(a.id()), Some(*a));
        }
    }
}
