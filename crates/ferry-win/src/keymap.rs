//! The keymap a Windows source announces.
//!
//! A source sends its XKB keymap before every `Enter`, and a Linux target types through it
//! (the target compiles the text with its own libxkbcommon first, see ferryd's `keymap.rs`).
//! Windows has no XKB, so this module names the XKB layout that matches the active Windows
//! layout and sends a keymap made of `include` statements, the form `setxkbmap -print` writes;
//! the Linux side resolves the includes against its own XKB data.
//!
//! A Windows *target* ignores the keymap: it injects scancodes, and Windows applies its own
//! layout to them.

use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// RMLVO names, as XKB spells them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XkbNames {
    pub model: String,
    pub layout: String,
    pub variant: String,
}

/// The XKB names for a Windows keyboard layout id (the low word is the language, the high
/// word the layout variant). Unknown ids fall back to the language's plain layout, then `us`.
pub fn names_for_hkl(hkl: usize) -> XkbNames {
    let lang = (hkl & 0xFFFF) as u16;
    let device = ((hkl >> 16) & 0xFFFF) as u16;
    let (layout, variant, model) = match (lang, device) {
        // Portuguese (Brazil): ABNT and ABNT2 are both `br` on a pc105 board with the extra
        // `/?` key; XKB's `abnt2` model adds the keypad `.`.
        (0x0416, _) => ("br", "", "abnt2"),
        (0x0409, 0xF002) => ("us", "dvorak", "pc105"),
        (0x0409, 0x0409) => ("us", "", "pc105"),
        (0x0409, _) => ("us", "", "pc105"),
        (0x0816, _) => ("pt", "", "pc105"),
        (0x080A, _) => ("latam", "", "pc105"),
        (0x040A | 0x0C0A, _) => ("es", "", "pc105"),
        (0x0407, _) => ("de", "", "pc105"),
        (0x040C, _) => ("fr", "", "pc105"),
        (0x0809, _) => ("gb", "", "pc105"),
        (0x0410, _) => ("it", "", "pc105"),
        (0x0419, _) => ("ru", "", "pc105"),
        (0x0413, _) => ("nl", "", "pc105"),
        (0x041D, _) => ("se", "", "pc105"),
        (0x0414, _) => ("no", "", "pc105"),
        (0x0406, _) => ("dk", "", "pc105"),
        (0x040B, _) => ("fi", "", "pc105"),
        (0x0415, _) => ("pl", "", "pc105"),
        (0x0405, _) => ("cz", "", "pc105"),
        (0x0411, _) => ("jp", "", "jp106"),
        (0x0412, _) => ("kr", "", "pc105"),
        _ => ("us", "", "pc105"),
    };
    XkbNames {
        model: model.into(),
        layout: layout.into(),
        variant: variant.into(),
    }
}

/// The `us(intl)` id, `00020409`, is a KLID, not an HKL: the HKL of a substitute layout keeps
/// the language in the high word. [`names_for_klid`] reads the KLID string instead when the
/// caller has it.
pub fn names_for_klid(klid: &str) -> Option<XkbNames> {
    let id = u32::from_str_radix(klid.trim(), 16).ok()?;
    let lang = (id & 0xFFFF) as usize;
    let names = match id {
        0x0002_0409 => XkbNames {
            model: "pc105".into(),
            layout: "us".into(),
            variant: "intl".into(),
        },
        0x0001_0409 => XkbNames {
            model: "pc105".into(),
            layout: "us".into(),
            variant: "dvorak".into(),
        },
        _ => names_for_hkl(lang),
    };
    Some(names)
}

/// The keymap text for `names`: one `include` per section.
pub fn keymap_text(names: &XkbNames) -> String {
    let layout = if names.variant.is_empty() {
        names.layout.clone()
    } else {
        format!("{}({})", names.layout, names.variant)
    };
    let keycodes = if names.model == "jp106" {
        "evdev+aliases(qwerty)+jp(jp106)"
    } else {
        "evdev+aliases(qwerty)"
    };
    format!(
        "xkb_keymap {{\n\
         \txkb_keycodes  {{ include \"{keycodes}\" }};\n\
         \txkb_types     {{ include \"complete\" }};\n\
         \txkb_compat    {{ include \"complete\" }};\n\
         \txkb_symbols   {{ include \"pc+{layout}+inet(evdev)\" }};\n\
         \txkb_geometry  {{ include \"pc(pc105)\" }};\n\
         }};\n"
    )
}

/// The layout of the foreground window's thread: what the user types with right now.
pub fn current_names() -> XkbNames {
    // SAFETY: plain queries; a null window yields thread 0, whose layout is the system's.
    let hkl = unsafe {
        let fg = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        GetKeyboardLayout(thread)
    };
    names_for_hkl(hkl as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brazilian_layouts_are_br_abnt2() {
        let n = names_for_hkl(0x0416_0416);
        assert_eq!((n.layout.as_str(), n.model.as_str()), ("br", "abnt2"));
        let n = names_for_klid("00010416").unwrap_or_else(|| names_for_hkl(0));
        assert_eq!(n.layout, "br");
    }

    #[test]
    fn us_international_is_a_variant() {
        let n = names_for_klid("00020409").unwrap_or_else(|| names_for_hkl(0));
        assert_eq!((n.layout.as_str(), n.variant.as_str()), ("us", "intl"));
        assert!(keymap_text(&n).contains("\"pc+us(intl)+inet(evdev)\""));
    }

    #[test]
    fn unknown_falls_back_to_us() {
        assert_eq!(names_for_hkl(0x1234_5678).layout, "us");
    }
}
