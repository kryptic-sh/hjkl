//! X11 atom interning and `MimeType` / `Selection` conversions.

use crate::{
    ClipboardError,
    MimeType,
    Selection,
};

use super::super::x11::Atoms;
use super::X11State;

/// Intern an atom by name on the bg thread, caching in state.custom_atoms.
///
/// Uses `only_if_exists=0` so the atom is created if it doesn't exist yet,
/// matching how xcb_intern_atom is used for our pre-interned set at startup.
fn intern_atom(state: &mut X11State, name: &str) -> Result<u32, ClipboardError> {
    if let Some(&atom) = state.custom_atoms.get(name) {
        return Ok(atom);
    }
    let fns = state.conn.fns();
    let raw = state.conn.raw();
    // SAFETY: name is a valid UTF-8 string; name_len fits in u16 (checked).
    let name_len = name.len().min(u16::MAX as usize) as u16;
    let cookie = unsafe {
        (fns.xcb_intern_atom)(
            raw,
            0, // only_if_exists=0: create if absent
            name_len,
            name.as_ptr() as *const std::ffi::c_char,
        )
    };
    // SAFETY: cookie is valid; null error pointer → null reply on error.
    let reply = unsafe { (fns.xcb_intern_atom_reply)(raw, cookie, std::ptr::null_mut()) };
    if reply.is_null() {
        return Err(ClipboardError::io_other(
            "xcb_intern_atom_reply returned null",
        ));
    }
    // SAFETY: reply is non-null xcb_intern_atom_reply_t; atom field at offset 8.
    let atom = unsafe { (*reply).atom };
    // SAFETY: reply was malloc'd by xcb.
    unsafe { libc::free(reply.cast()) };
    state.custom_atoms.insert(name.to_owned(), atom);
    Ok(atom)
}

/// Resolve a mime descriptor to an atom: use mime_atom if non-zero, otherwise
/// intern mime_name on the bg thread.
pub(super) fn resolve_mime_atom(
    state: &mut X11State,
    mime_atom: u32,
    mime_name: Option<String>,
) -> Result<u32, ClipboardError> {
    if mime_atom != 0 {
        return Ok(mime_atom);
    }
    match mime_name {
        Some(name) => intern_atom(state, &name),
        None => Err(ClipboardError::UnsupportedMime),
    }
}

// ---------------------------------------------------------------------------
// MimeType -> atom mapping
// ---------------------------------------------------------------------------

/// Map a known MimeType to its pre-interned atom.
///
/// Returns `None` for `Custom` (requires live intern) and for unknown future
/// variants.
pub fn mime_to_atom_static(atoms: &Atoms, mime: &MimeType) -> Option<u32> {
    match mime {
        MimeType::Text => Some(atoms.utf8_string),
        MimeType::Html => Some(atoms.text_html),
        MimeType::Rtf => Some(atoms.text_rtf),
        MimeType::UriList => Some(atoms.text_uri_list),
        MimeType::Png => Some(atoms.image_png),
        MimeType::Custom(_) => None,
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/// Map a MimeType to (mime_atom, mime_name):
///   - Known types return (atom, None).
///   - Custom(s) returns (0, Some(s)) so the bg thread can intern lazily.
pub fn mime_to_atom_or_name(atoms: &Atoms, mime: &MimeType) -> (u32, Option<String>) {
    match mime_to_atom_static(atoms, mime) {
        Some(atom) => (atom, None),
        None => {
            let name = match mime {
                MimeType::Custom(s) => Some(s.clone()),
                _ => None,
            };
            (0, name)
        }
    }
}

/// Map a raw atom back to a MimeType, returning None for unknown atoms.
///
/// Custom atoms set by us are not included here — available() only reports
/// the known pre-interned types. Unknown atoms are silently dropped from
/// available() results (Phase 8 / v0.5 can add reverse xcb_get_atom_name
/// lookup for full fidelity).
pub fn atom_to_mime(atoms: &Atoms, atom: u32) -> Option<MimeType> {
    if atom == atoms.utf8_string || atom == atoms.text_plain_utf8 || atom == atoms.string {
        Some(MimeType::Text)
    } else if atom == atoms.text_html {
        Some(MimeType::Html)
    } else if atom == atoms.text_rtf {
        Some(MimeType::Rtf)
    } else if atom == atoms.text_uri_list {
        Some(MimeType::UriList)
    } else if atom == atoms.image_png {
        Some(MimeType::Png)
    } else {
        None
    }
}

pub fn sel_to_atom(atoms: &Atoms, sel: Selection) -> u32 {
    match sel {
        Selection::Clipboard => atoms.clipboard,
        Selection::Primary => atoms.primary,
    }
}
