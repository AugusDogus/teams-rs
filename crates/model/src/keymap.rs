//! The app's keyboard shortcuts, re-assignable as T3 Code's are (its
//! `keybindings.ts`): a command has its default shortcuts, the ones kept in
//! the preferences take their place for that command, and a keystroke is
//! resolved to the command bound to it. What T3 Code has and this does not:
//! `when` expressions (a command here is either always on or only in a
//! call) and shortcuts of a bare character.

use serde::{Deserialize, Deserializer, Serialize};

/// What a shortcut can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Command {
    #[serde(rename = "sidebar.search")]
    SidebarSearch,
    #[serde(rename = "search.open")]
    SearchOpen,
    #[serde(rename = "settings.open")]
    SettingsOpen,
    #[serde(rename = "view.activity")]
    ViewActivity,
    #[serde(rename = "view.chat")]
    ViewChat,
    #[serde(rename = "view.calendar")]
    ViewCalendar,
    #[serde(rename = "chat.new")]
    ChatNew,
    #[serde(rename = "chat.previous")]
    ChatPrevious,
    #[serde(rename = "chat.next")]
    ChatNext,
    #[serde(rename = "composer.stash")]
    ComposerStash,
    #[serde(rename = "call.mute")]
    CallMute,
    #[serde(rename = "call.camera")]
    CallCamera,
    #[serde(rename = "call.hangUp")]
    CallHangUp,
}

/// The sections the settings list the commands under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Navigation,
    Chats,
    Calls,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Navigation, Group::Chats, Group::Calls];

    pub fn title(self) -> &'static str {
        match self {
            Group::Navigation => "Navigation",
            Group::Chats => "Chats",
            Group::Calls => "Calls",
        }
    }
}

impl Command {
    /// Every command, in the order the settings list them.
    pub const ALL: [Command; 13] = [
        Command::SidebarSearch,
        Command::SearchOpen,
        Command::ViewActivity,
        Command::ViewChat,
        Command::ViewCalendar,
        Command::SettingsOpen,
        Command::ChatNew,
        Command::ChatPrevious,
        Command::ChatNext,
        Command::ComposerStash,
        Command::CallMute,
        Command::CallCamera,
        Command::CallHangUp,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Command::SidebarSearch => "Search chats",
            Command::SearchOpen => "Search people and messages",
            Command::SettingsOpen => "Open settings",
            Command::ViewActivity => "Go to Activity",
            Command::ViewChat => "Go to Chat",
            Command::ViewCalendar => "Go to Calendar",
            Command::ChatNew => "New chat",
            Command::ChatPrevious => "Previous chat",
            Command::ChatNext => "Next chat",
            Command::ComposerStash => "Stash the message",
            Command::CallMute => "Mute or unmute",
            Command::CallCamera => "Turn the camera on or off",
            Command::CallHangUp => "Hang up",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Command::SidebarSearch => "Go to the sidebar's search field, which filters the list as you type.",
            Command::SearchOpen => "Open the search over the window, with its actions.",
            Command::SettingsOpen => "Open these settings.",
            Command::ViewActivity => "Show mentions, replies and reactions.",
            Command::ViewChat => "Show the open chat.",
            Command::ViewCalendar => "Show the calendar.",
            Command::ChatNew => "Pick someone to write to.",
            Command::ChatPrevious => "Open the chat above the open one in the sidebar.",
            Command::ChatNext => "Open the chat below the open one in the sidebar.",
            Command::ComposerStash => "Set the message being written aside with its attachments. In an empty box, bring a stashed one back.",
            Command::CallMute | Command::CallCamera | Command::CallHangUp => "In a call.",
        }
    }

    pub fn group(self) -> Group {
        match self {
            Command::SidebarSearch | Command::SearchOpen | Command::SettingsOpen | Command::ViewActivity | Command::ViewChat | Command::ViewCalendar => Group::Navigation,
            Command::ChatNew | Command::ChatPrevious | Command::ChatNext | Command::ComposerStash => Group::Chats,
            Command::CallMute | Command::CallCamera | Command::CallHangUp => Group::Calls,
        }
    }

    /// Whether the command's shortcuts only work while a call is on.
    pub fn in_call_only(self) -> bool {
        self.group() == Group::Calls
    }

    /// The shortcuts a command has until it is given others.
    fn default_keys(self) -> &'static [&'static str] {
        match self {
            Command::SidebarSearch => &["mod+/"],
            Command::SearchOpen => &["mod+k"],
            Command::SettingsOpen => &["mod+,"],
            Command::ViewActivity => &["mod+1"],
            Command::ViewChat => &["mod+2"],
            Command::ViewCalendar => &["mod+4"],
            Command::ChatNew => &["mod+n"],
            Command::ChatPrevious => &["alt+up"],
            Command::ChatNext => &["alt+down"],
            Command::ComposerStash => &["mod+s"],
            Command::CallMute => &["mod+shift+m"],
            Command::CallCamera => &["mod+shift+o"],
            Command::CallHangUp => &["mod+shift+h"],
        }
    }

    pub fn defaults(self) -> Vec<Shortcut> {
        self.default_keys().iter().filter_map(|key| Shortcut::parse(key)).collect()
    }
}

/// A key with its modifiers, written `mod+shift+k` (T3 Code's spelling:
/// `mod` is Ctrl, or Cmd on macOS). The key uses its portable name, such as `up` or `f10`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Shortcut {
    pub key: String,
    pub mod_key: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// What a shortcut comes to on this platform: `mod` and the modifier it
/// stands for are one, so `mod+k` and `ctrl+k` are the same chord on Linux.
#[derive(Debug, PartialEq, Eq)]
pub struct KeyPress<'a> {
    pub ctrl: bool,
    pub platform: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: &'a str,
}

const MAC: bool = cfg!(target_os = "macos");

impl Shortcut {
    pub fn parse(value: &str) -> Option<Shortcut> {
        let lower = value.trim().to_lowercase();
        // A trailing `+` is the plus key itself (`mod++`).
        let (modifiers, key) = match lower.strip_suffix("++") {
            Some(modifiers) => (modifiers, "+"),
            None if lower == "+" => ("", "+"),
            None => match lower.rsplit_once('+') {
                Some((modifiers, key)) => (modifiers, key),
                None => ("", lower.as_str()),
            },
        };
        let mut shortcut = Shortcut { key: String::new(), mod_key: false, ctrl: false, alt: false, shift: false, meta: false };
        for token in modifiers.split('+').map(str::trim).filter(|token| !token.is_empty()) {
            match token {
                "mod" => shortcut.mod_key = true,
                "ctrl" | "control" => shortcut.ctrl = true,
                "alt" | "option" => shortcut.alt = true,
                "shift" => shortcut.shift = true,
                "cmd" | "meta" | "super" => shortcut.meta = true,
                _ => return None,
            }
        }
        let key = key.trim();
        if key.is_empty() || matches!(key, "mod" | "ctrl" | "control" | "alt" | "option" | "shift" | "cmd" | "meta" | "super") {
            return None;
        }
        shortcut.key = match key {
            "esc" => "escape",
            "arrowup" => "up",
            "arrowdown" => "down",
            "arrowleft" => "left",
            "arrowright" => "right",
            " " => "space",
            other => other,
        }
        .to_string();
        Some(shortcut)
    }

    /// The shortcut a pressed key makes, for the settings to record; `None`
    /// for one that would be taken from ordinary typing (a character with
    /// no modifier but Shift).
    pub fn recorded(keystroke: &KeyPress<'_>) -> Option<Shortcut> {
        let function_key = keystroke.key.strip_prefix('f').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if keystroke.key.is_empty() || !(keystroke.ctrl || keystroke.platform || keystroke.alt || function_key) {
            return None;
        }
        let (mod_key, ctrl, meta) = if MAC { (keystroke.platform, keystroke.ctrl, false) } else { (keystroke.ctrl, false, keystroke.platform) };
        Some(Shortcut { key: keystroke.key.to_owned(), mod_key, ctrl, alt: keystroke.alt, shift: keystroke.shift, meta })
    }

    fn chord(&self) -> KeyPress<'_> {
        let (ctrl, platform) = if MAC { (self.ctrl, self.meta || self.mod_key) } else { (self.ctrl || self.mod_key, self.meta) };
        KeyPress { ctrl, platform, alt: self.alt, shift: self.shift, key: &self.key }
    }

    pub fn matches(&self, keystroke: &KeyPress<'_>) -> bool {
        &self.chord() == keystroke
    }

    /// Whether two shortcuts are the same keys on this platform.
    pub fn same_keys(&self, other: &Shortcut) -> bool {
        self.chord() == other.chord()
    }

    /// The caps the shortcut is drawn as, a modifier each and then the key.
    pub fn caps(&self) -> Vec<String> {
        let chord = self.chord();
        let mut caps: Vec<String> = Vec::new();
        let mut cap = |on: bool, mac: &str, other: &str| {
            if on {
                caps.push(if MAC { mac } else { other }.to_string());
            }
        };
        cap(chord.ctrl, "\u{2303}", "Ctrl");
        cap(chord.alt, "\u{2325}", "Alt");
        cap(chord.shift, "\u{21e7}", "Shift");
        cap(chord.platform, "\u{2318}", "Super");
        caps.push(match self.key.as_str() {
            "space" => "Space".to_string(),
            "escape" => "Esc".to_string(),
            key if key.chars().count() == 1 => key.to_uppercase(),
            key => {
                let mut letters = key.chars();
                letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
            }
        });
        caps
    }

    /// The shortcut in a line of text: `Ctrl+K`, or `⌘K` on macOS.
    pub fn label(&self) -> String {
        self.caps().join(if MAC { "" } else { "+" })
    }
}

impl TryFrom<String> for Shortcut {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Shortcut::parse(&value).ok_or_else(|| format!("\"{value}\" is not a shortcut: write modifiers and one key, as in \"mod+shift+k\""))
    }
}

impl From<Shortcut> for String {
    fn from(shortcut: Shortcut) -> String {
        let mut parts: Vec<&str> = Vec::new();
        for (on, name) in [(shortcut.mod_key, "mod"), (shortcut.meta, "meta"), (shortcut.ctrl, "ctrl"), (shortcut.alt, "alt"), (shortcut.shift, "shift")] {
            if on {
                parts.push(name);
            }
        }
        parts.push(&shortcut.key);
        parts.join("+")
    }
}

/// A shortcut given to a command, as the preferences keep it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub key: Shortcut,
    pub command: Command,
}

/// The shortcuts in force: the defaults, with the rules kept for a command
/// in place of that command's defaults (T3 Code's
/// `mergeWithDefaultKeybindings`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Keymap {
    custom: Vec<Rule>,
}

impl<'de> Deserialize<'de> for Keymap {
    /// A rule that cannot be read (a command this version does not have, a
    /// key it cannot parse) is left out; the rest, and the preferences
    /// around them, still load.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let custom = match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::Array(rules) => rules.into_iter().filter_map(|rule| serde_json::from_value(rule).ok()).collect(),
            _ => Vec::new(),
        };
        Ok(Keymap { custom })
    }
}

impl Keymap {
    pub fn is_empty(&self) -> bool {
        self.custom.is_empty()
    }

    /// A command's shortcuts: its own if it was given any, or its defaults.
    pub fn bindings(&self, command: Command) -> Vec<Shortcut> {
        let custom: Vec<Shortcut> = self.custom.iter().filter(|rule| rule.command == command).map(|rule| rule.key.clone()).collect();
        if custom.is_empty() { command.defaults() } else { custom }
    }

    /// Whether a command's shortcuts are other than its defaults.
    pub fn is_custom(&self, command: Command) -> bool {
        self.custom.iter().any(|rule| rule.command == command)
    }

    /// The command a keystroke runs. Where two are bound to it, one given
    /// by the user wins over a default, and the later of two alike wins
    /// (T3 Code's rule); a call's commands are only reached in a call.
    pub fn command_for(&self, keystroke: &KeyPress<'_>, in_call: bool) -> Option<Command> {
        let reachable = |command: Command| in_call || !command.in_call_only();
        let custom = self.custom.iter().rev().find(|rule| reachable(rule.command) && rule.key.matches(keystroke)).map(|rule| rule.command);
        custom.or_else(|| {
            Command::ALL
                .into_iter()
                .rev()
                .find(|&command| reachable(command) && !self.is_custom(command) && command.defaults().iter().any(|shortcut| shortcut.matches(keystroke)))
        })
    }

    /// Put `shortcut` in a command's slot `index`, or add it as another
    /// shortcut for the command when there is no such slot.
    pub fn set(&mut self, command: Command, index: Option<usize>, shortcut: Shortcut) {
        let mut bindings = self.bindings(command);
        match index.and_then(|i| bindings.get_mut(i)) {
            Some(slot) => *slot = shortcut,
            None => bindings.push(shortcut),
        }
        self.put(command, bindings);
    }

    /// Take a command's shortcut away. Its last one cannot go: the defaults
    /// come back in its place.
    pub fn remove(&mut self, command: Command, index: usize) {
        let mut bindings = self.bindings(command);
        if index < bindings.len() {
            bindings.remove(index);
        }
        self.put(command, bindings);
    }

    pub fn reset(&mut self, command: Command) {
        self.custom.retain(|rule| rule.command != command);
    }

    fn put(&mut self, command: Command, bindings: Vec<Shortcut>) {
        let mut kept: Vec<Shortcut> = Vec::new();
        for shortcut in bindings {
            if !kept.iter().any(|k| k.same_keys(&shortcut)) {
                kept.push(shortcut);
            }
        }
        self.reset(command);
        let defaults = command.defaults();
        let as_default = kept.len() == defaults.len() && kept.iter().zip(&defaults).all(|(a, b)| a.same_keys(b));
        if !kept.is_empty() && !as_default {
            self.custom.extend(kept.into_iter().map(|key| Rule { key, command }));
        }
    }

    /// The other commands a shortcut is also bound to. (A call's command
    /// and one that is always on can both apply, so they conflict too.)
    pub fn conflicts(&self, command: Command, shortcut: &Shortcut) -> Vec<Command> {
        Command::ALL.into_iter().filter(|&other| other != command && self.bindings(other).iter().any(|s| s.same_keys(shortcut))).collect()
    }

    /// A command's first shortcut as caps, for a hint beside its control.
    pub fn hint(&self, command: Command) -> Vec<String> {
        self.bindings(command).first().map(Shortcut::caps).unwrap_or_default()
    }

    /// A command's first shortcut in a line of text.
    pub fn label(&self, command: Command) -> Option<String> {
        self.bindings(command).first().map(Shortcut::label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut(text: &str) -> Shortcut {
        Shortcut::parse(text).expect("a shortcut")
    }

    #[test]
    fn parses_and_writes_shortcuts() {
        let k = shortcut("Mod+Shift+K");
        assert!(k.mod_key && k.shift && !k.alt && k.key == "k");
        assert_eq!(String::from(k), "mod+shift+k");
        assert_eq!(shortcut("mod++").key, "+");
        assert_eq!(shortcut("alt+arrowup").key, "up");
        assert_eq!(Shortcut::parse("mod+"), None);
        assert_eq!(Shortcut::parse("mod+shift"), None);
        assert_eq!(Shortcut::parse("hyper+k"), None);
        assert_eq!(Shortcut::parse(""), None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn defaults_resolve_and_calls_need_a_call() {
        let keymap = Keymap::default();
        assert_eq!(keymap.command_for(&shortcut("ctrl+/").chord(), false), Some(Command::SidebarSearch));
        assert_eq!(keymap.command_for(&shortcut("ctrl+k").chord(), false), Some(Command::SearchOpen));
        assert_eq!(keymap.command_for(&shortcut("alt+down").chord(), false), Some(Command::ChatNext));
        assert_eq!(keymap.command_for(&shortcut("ctrl+e").chord(), false), None);
        assert_eq!(keymap.command_for(&shortcut("k").chord(), false), None);
        assert_eq!(keymap.command_for(&shortcut("ctrl+shift+m").chord(), false), None);
        assert_eq!(keymap.command_for(&shortcut("ctrl+shift+m").chord(), true), Some(Command::CallMute));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_given_shortcut_replaces_the_default_and_wins_a_conflict() {
        let mut keymap = Keymap::default();
        keymap.set(Command::SidebarSearch, Some(0), shortcut("mod+k"));
        assert!(keymap.is_custom(Command::SidebarSearch));
        assert_eq!(keymap.command_for(&shortcut("ctrl+/").chord(), false), None);
        assert_eq!(keymap.command_for(&shortcut("ctrl+k").chord(), false), Some(Command::SidebarSearch));
        assert_eq!(keymap.conflicts(Command::SidebarSearch, &shortcut("ctrl+k")), vec![Command::SearchOpen]);
        assert_eq!(keymap.hint(Command::SidebarSearch), vec!["Ctrl", "K"]);

        // Back on its default it is no longer the user's own.
        keymap.set(Command::SidebarSearch, Some(0), shortcut("ctrl+/"));
        assert_eq!(keymap, Keymap::default());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_command_takes_a_second_shortcut_and_gives_it_up() {
        let mut keymap = Keymap::default();
        keymap.set(Command::SidebarSearch, None, shortcut("mod+e"));
        assert_eq!(keymap.bindings(Command::SidebarSearch).len(), 2);
        assert_eq!(keymap.command_for(&shortcut("ctrl+e").chord(), false), Some(Command::SidebarSearch));
        assert_eq!(keymap.command_for(&shortcut("ctrl+/").chord(), false), Some(Command::SidebarSearch));
        // The same keys twice are one shortcut.
        keymap.set(Command::SidebarSearch, None, shortcut("ctrl+e"));
        assert_eq!(keymap.bindings(Command::SidebarSearch).len(), 2);
        keymap.remove(Command::SidebarSearch, 1);
        assert_eq!(keymap, Keymap::default());
        // The last one cannot be taken away.
        keymap.remove(Command::SidebarSearch, 0);
        assert_eq!(keymap.bindings(Command::SidebarSearch), Command::SidebarSearch.defaults());
    }

    #[test]
    fn records_only_what_typing_does_not_use() {
        assert_eq!(Shortcut::recorded(&shortcut("k").chord()), None);
        assert_eq!(Shortcut::recorded(&shortcut("shift+k").chord()), None);
        assert_eq!(Shortcut::recorded(&shortcut("f6").chord()).map(String::from).as_deref(), Some("f6"));
        assert_eq!(Shortcut::recorded(&shortcut("alt+shift+k").chord()).map(String::from).as_deref(), Some("alt+shift+k"));
    }

    #[test]
    fn unreadable_rules_are_left_out() {
        let keymap: Keymap = serde_json::from_str(r#"[{"key":"mod+j","command":"chat.new"},{"key":"mod+j","command":"gone.away"},{"key":"mod+","command":"chat.new"},7]"#).expect("a keymap");
        assert_eq!(keymap.bindings(Command::ChatNew), vec![shortcut("mod+j")]);
        let written = serde_json::to_string(&keymap).expect("json");
        assert_eq!(written, r#"[{"key":"mod+j","command":"chat.new"}]"#);
        let not_a_list: Keymap = serde_json::from_str("{}").expect("a keymap");
        assert_eq!(not_a_list, Keymap::default());
    }
}
