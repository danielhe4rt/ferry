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

/// The XKB names for a Windows keyboard layout handle. The low word is the input language, the
/// high word the keyboard itself: a language again (`0x04090416` is a US keyboard under
/// Portuguese), or `0xFnnn` with the `Layout Id` a variant has in the registry (`HKLM\SYSTEM\
/// CurrentControlSet\Control\Keyboard Layouts`). An id not listed here falls back to the input
/// language's plain layout, then `us`.
pub fn names_for_hkl(hkl: usize) -> XkbNames {
    let lang = (hkl & 0xFFFF) as u16;
    let device = ((hkl >> 16) & 0xFFFF) as u16;
    let names = |layout: &str, variant: &str, model: &str| XkbNames {
        model: model.into(),
        layout: layout.into(),
        variant: variant.into(),
    };
    match device {
        0xF001 => return names("us", "intl", "pc105"), // KLID 00020409
        0xF002 => return names("us", "dvorak", "pc105"), // KLID 00010409
        _ => {}
    }
    let (layout, model) = plain_layout(device)
        .or_else(|| plain_layout(lang))
        .unwrap_or(("us", "pc105"));
    names(layout, "", model)
}

/// The XKB layout and model of a language's own keyboard.
fn plain_layout(lang: u16) -> Option<(&'static str, &'static str)> {
    Some(match lang {
        // Portuguese (Brazil): ABNT and ABNT2 are both `br` on a pc105 board with the extra
        // `/?` key; XKB's `abnt2` model adds the keypad `.`.
        0x0416 => ("br", "abnt2"),
        0x0409 => ("us", "pc105"),
        0x0816 => ("pt", "pc105"),
        0x080A => ("latam", "pc105"),
        0x040A | 0x0C0A => ("es", "pc105"),
        0x0407 => ("de", "pc105"),
        0x040C => ("fr", "pc105"),
        0x0809 => ("gb", "pc105"),
        0x0410 => ("it", "pc105"),
        0x0419 => ("ru", "pc105"),
        0x0413 => ("nl", "pc105"),
        0x041D => ("se", "pc105"),
        0x0414 => ("no", "pc105"),
        0x0406 => ("dk", "pc105"),
        0x040B => ("fi", "pc105"),
        0x0415 => ("pl", "pc105"),
        0x0405 => ("cz", "pc105"),
        0x0411 => ("jp", "jp106"),
        0x0412 => ("kr", "pc105"),
        _ => return None,
    })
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

    fn layout(hkl: usize) -> (String, String) {
        let n = names_for_hkl(hkl);
        (n.layout, n.variant)
    }

    #[test]
    fn brazilian_layouts_are_br_abnt2() {
        // ABNT, and ABNT2, whose handle carries a layout id that is not listed
        for hkl in [0x0416_0416, 0xF010_0416] {
            let n = names_for_hkl(hkl);
            assert_eq!((n.layout.as_str(), n.model.as_str()), ("br", "abnt2"));
        }
    }

    #[test]
    fn us_international_is_a_variant_under_any_language() {
        for hkl in [0xF001_0409, 0xF001_0416] {
            assert_eq!(layout(hkl), ("us".into(), "intl".into()), "{hkl:#x}");
        }
        assert_eq!(layout(0xF002_0409), ("us".into(), "dvorak".into()));
        let text = keymap_text(&names_for_hkl(0xF001_0409));
        assert!(text.contains("\"pc+us(intl)+inet(evdev)\""), "{text}");
    }

    #[test]
    fn the_keyboard_wins_over_the_input_language() {
        assert_eq!(layout(0x0409_0416), ("us".into(), String::new()));
        assert_eq!(layout(0x0416_0409), ("br".into(), String::new()));
    }

    #[test]
    fn unknown_falls_back_to_us() {
        assert_eq!(names_for_hkl(0x1234_5678).layout, "us");
    }
}
