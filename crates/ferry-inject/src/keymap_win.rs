//! Keymaps on Windows, where there is no libxkbcommon.
//!
//! - The keymap *this* machine announces as a source is the include-form text of ferry-win
//!   (the Linux peers compile it).
//! - A received keymap is kept as it came: "canonical" is the identity, so two equal texts
//!   still compare equal, and the Windows injector does not need the text anyway.

use crate::Result;

#[derive(Debug, Clone, Default)]
pub struct KeymapNames {
    pub rules: String,
    pub model: String,
    pub layout: String,
    pub variant: String,
    pub options: Option<String>,
}

/// The include-form keymap of `names` (rules and options are not carried).
pub fn keymap_from_names(names: &KeymapNames) -> Result<String> {
    Ok(ferry_win::keymap::keymap_text(
        &ferry_win::keymap::XkbNames {
            model: names.model.clone(),
            layout: names.layout.clone(),
            variant: names.variant.clone(),
        },
    ))
}

/// The keymap of the active Windows layout.
pub fn system_keymap(_target: &crate::Target) -> Result<String> {
    Ok(ferry_win::keymap::keymap_text(
        &ferry_win::keymap::current_names(),
    ))
}

/// The identity: nothing here can compile XKB.
pub fn canonical_keymap(text: &str) -> Result<String> {
    Ok(text.to_owned())
}
