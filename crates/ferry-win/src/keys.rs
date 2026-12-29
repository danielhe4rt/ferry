//! Windows scancodes ↔ evdev keycodes.
//!
//! The wire carries evdev codes (`linux/input-event-codes.h`), so a Windows peer translates at
//! both edges: a low-level hook reports a PC/AT set-1 scancode plus the E0 ("extended") flag,
//! and `SendInput` takes the same pair. For the main block (set-1 `0x01..=0x53`) the two numbers
//! are equal; the rest is the table below. Pure: no Win32 here, so it is tested everywhere.

/// A set-1 make code and whether it carries the E0 prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Scan {
    pub code: u16,
    pub extended: bool,
}

impl Scan {
    pub const fn plain(code: u16) -> Self {
        Self {
            code,
            extended: false,
        }
    }

    pub const fn e0(code: u16) -> Self {
        Self {
            code,
            extended: true,
        }
    }
}

// evdev codes used by name below.
pub const KEY_NUMLOCK: u16 = 69;
pub const KEY_KPENTER: u16 = 96;
pub const KEY_RIGHTCTRL: u16 = 97;
pub const KEY_KPSLASH: u16 = 98;
pub const KEY_SYSRQ: u16 = 99;
pub const KEY_RIGHTALT: u16 = 100;
pub const KEY_PAUSE: u16 = 119;
pub const KEY_LEFTMETA: u16 = 125;

pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;
pub const BTN_SIDE: u16 = 0x113;
pub const BTN_EXTRA: u16 = 0x114;

/// Plain (no E0) scancodes outside the identity block, and their evdev codes.
const PLAIN: &[(u16, u16)] = &[
    (0x54, KEY_SYSRQ), // Alt+PrintScreen
    (0x56, 86),        // KEY_102ND: the ISO key left of Z (ABNT2: `\|`)
    (0x57, 87),        // F11
    (0x58, 88),        // F12
    (0x59, 117),       // KEY_KPEQUAL
    (0x64, 183),       // F13
    (0x65, 184),
    (0x66, 185),
    (0x67, 186),
    (0x68, 187),
    (0x69, 188),
    (0x6A, 189),
    (0x6B, 190),
    (0x6C, 191),
    (0x6D, 192),
    (0x6E, 193), // F23
    (0x76, 194), // F24
    (0x70, 93),  // KEY_KATAKANAHIRAGANA
    (0x73, 89),  // KEY_RO: ABNT2 `/?`, JIS `\_`
    (0x79, 92),  // KEY_HENKAN
    (0x7B, 94),  // KEY_MUHENKAN
    (0x7D, 124), // KEY_YEN
    (0x7E, 121), // KEY_KPCOMMA: the ABNT2 keypad `.`
    (0xF1, 122), // KEY_HANGEUL
    (0xF2, 123), // KEY_HANJA
];

/// E0-prefixed scancodes and their evdev codes.
const EXTENDED: &[(u16, u16)] = &[
    (0x1C, KEY_KPENTER),
    (0x1D, KEY_RIGHTCTRL),
    (0x35, KEY_KPSLASH),
    (0x37, KEY_SYSRQ), // PrintScreen
    (0x38, KEY_RIGHTALT),
    (0x45, KEY_NUMLOCK), // a low-level hook reports NumLock with the E0 flag
    (0x46, KEY_PAUSE),   // Ctrl+Break
    (0x47, 102),         // Home
    (0x48, 103),         // Up
    (0x49, 104),         // PageUp
    (0x4B, 105),         // Left
    (0x4D, 106),         // Right
    (0x4F, 107),         // End
    (0x50, 108),         // Down
    (0x51, 109),         // PageDown
    (0x52, 110),         // Insert
    (0x53, 111),         // Delete
    (0x5B, KEY_LEFTMETA),
    (0x5C, 126), // KEY_RIGHTMETA
    (0x5D, 127), // KEY_COMPOSE (Menu)
    (0x5E, 116), // KEY_POWER
    (0x5F, 142), // KEY_SLEEP
    (0x63, 143), // KEY_WAKEUP
    (0x20, 113), // KEY_MUTE
    (0x2E, 114), // KEY_VOLUMEDOWN
    (0x30, 115), // KEY_VOLUMEUP
    (0x22, 164), // KEY_PLAYPAUSE
    (0x24, 166), // KEY_STOPCD
    (0x10, 165), // KEY_PREVIOUSSONG
    (0x19, 163), // KEY_NEXTSONG
    (0x6C, 155), // KEY_MAIL
    (0x21, 140), // KEY_CALC
    (0x32, 172), // KEY_HOMEPAGE
    (0x6A, 158), // KEY_BACK
    (0x69, 159), // KEY_FORWARD
    (0x65, 217), // KEY_SEARCH
    (0x66, 156), // KEY_BOOKMARKS
    (0x67, 173), // KEY_REFRESH
    (0x68, 128), // KEY_STOP
    (0x6B, 157), // KEY_COMPUTER
];

/// The evdev code of a scancode, `None` for one ferry does not carry (the fake shifts Windows
/// wraps around E0 keys, for one).
pub fn to_evdev(s: Scan) -> Option<u16> {
    if s.extended {
        return EXTENDED
            .iter()
            .find(|(sc, _)| *sc == s.code)
            .map(|(_, ev)| *ev);
    }
    if (0x01..=0x53).contains(&s.code) {
        return Some(s.code);
    }
    PLAIN
        .iter()
        .find(|(sc, _)| *sc == s.code)
        .map(|(_, ev)| *ev)
}

/// The scancode to inject for an evdev code. `KEY_PAUSE` has no make code of its own (it is
/// the E1 sequence); the injector sends it as a virtual key.
pub fn from_evdev(code: u16) -> Option<Scan> {
    if code == KEY_SYSRQ {
        return Some(Scan::e0(0x37));
    }
    if code == KEY_PAUSE {
        return None;
    }
    // A plain 0x45 injected reads as Pause; NumLock needs the E0 flag.
    if code == KEY_NUMLOCK {
        return Some(Scan::e0(0x45));
    }
    if (0x01..=0x53).contains(&code) {
        return Some(Scan::plain(code));
    }
    if let Some((sc, _)) = EXTENDED.iter().find(|(_, ev)| *ev == code) {
        return Some(Scan::e0(*sc));
    }
    PLAIN
        .iter()
        .find(|(_, ev)| *ev == code)
        .map(|(sc, _)| Scan::plain(*sc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_block_is_the_identity() {
        // Esc, A, Enter, Left Shift, Space, keypad 0
        for c in [0x01, 0x1E, 0x1C, 0x2A, 0x39, 0x52, 0x53] {
            assert_eq!(to_evdev(Scan::plain(c)), Some(c));
            assert_eq!(from_evdev(c), Some(Scan::plain(c)));
        }
    }

    #[test]
    fn extended_keys_map_both_ways() {
        assert_eq!(to_evdev(Scan::e0(0x48)), Some(103));
        assert_eq!(from_evdev(103), Some(Scan::e0(0x48)));
        assert_eq!(to_evdev(Scan::e0(0x38)), Some(KEY_RIGHTALT));
        assert_eq!(from_evdev(KEY_LEFTMETA), Some(Scan::e0(0x5B)));
        // the fake shift around E0 keys is not a key
        assert_eq!(to_evdev(Scan::e0(0x2A)), None);
    }

    #[test]
    fn abnt2_keys_are_carried() {
        assert_eq!(to_evdev(Scan::plain(0x73)), Some(89));
        assert_eq!(to_evdev(Scan::plain(0x7E)), Some(121));
        assert_eq!(to_evdev(Scan::plain(0x56)), Some(86));
        assert_eq!(from_evdev(89), Some(Scan::plain(0x73)));
    }

    #[test]
    fn every_mapped_scancode_round_trips() {
        for &(sc, ev) in EXTENDED {
            if ev == KEY_PAUSE {
                continue;
            }
            assert_eq!(from_evdev(ev), Some(Scan::e0(sc)), "E0 {sc:#x}");
        }
        for &(sc, ev) in PLAIN {
            if ev == KEY_SYSRQ {
                continue;
            }
            assert_eq!(from_evdev(ev), Some(Scan::plain(sc)), "{sc:#x}");
        }
    }
}
