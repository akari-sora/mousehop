//! What each key does to the modifiers in the compositor's own keymap.
//!
//! A virtual keyboard reports its modifier state itself, so it has to know
//! what a key means. A fixed table is wrong for every remapped key: with
//! `compose:caps` a tap on Caps Lock left the virtual keyboard in capitals
//! for good, with `ctrl:nocaps` it was no Control, and AltGr counted as Alt.
//! The keymap that the compositor hands out has the answer for any layout and
//! any option, so every key is tried once in it.

use std::collections::HashMap;
use std::ffi::CString;
use std::fs::File;
use std::os::fd::BorrowedFd;
use std::os::unix::fs::FileExt;

use xkbcommon_dl::{
    XkbCommon, xkb_context_flags, xkb_key_direction, xkb_keymap, xkb_keymap_compile_flags,
    xkb_keymap_format, xkb_state_component, xkbcommon_option,
};

/// XKB keycodes are the evdev codes plus 8.
const EVDEV_OFFSET: u32 = 8;
/// Shift, Lock, Control and Mod1 to Mod5: what the protocol carries.
const REAL_MODIFIERS: u32 = 0xff;

/// Modifier bits as in `wl_keyboard.modifiers`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct KeyEffect {
    /// set while the key is down
    pub(crate) held: u32,
    /// locked or unlocked by one tap
    pub(crate) toggled: u32,
}

/// By evdev code; a key that is not in here changes no modifier.
pub(crate) type KeyEffects = HashMap<u32, KeyEffect>;

/// Reads the keymap that `wl_keyboard.keymap` delivered. `None` without
/// libxkbcommon or when the keymap is not usable.
pub(crate) fn from_keymap_fd(format: u32, fd: BorrowedFd<'_>, size: u32) -> Option<KeyEffects> {
    if format != xkb_keymap_format::XKB_KEYMAP_FORMAT_TEXT_V1 as u32 {
        return None;
    }
    let file = File::from(fd.try_clone_to_owned().ok()?);
    let mut text = vec![0; size as usize];
    // The descriptor is shared with the virtual keyboards: leave its offset alone.
    file.read_exact_at(&mut text, 0).ok()?;
    text.truncate(text.iter().position(|b| *b == 0).unwrap_or(text.len()));
    let text = CString::new(text).ok()?;

    let xkb = xkbcommon_option()?;
    // SAFETY: every pointer is checked before it is used and released once;
    // `text` outlives the call that reads it.
    unsafe {
        let context = (xkb.xkb_context_new)(xkb_context_flags::XKB_CONTEXT_NO_FLAGS);
        if context.is_null() {
            return None;
        }
        let keymap = (xkb.xkb_keymap_new_from_string)(
            context,
            text.as_ptr(),
            xkb_keymap_format::XKB_KEYMAP_FORMAT_TEXT_V1,
            xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS,
        );
        let effects = (!keymap.is_null()).then(|| {
            let effects = try_every_key(xkb, keymap);
            (xkb.xkb_keymap_unref)(keymap);
            effects
        });
        (xkb.xkb_context_unref)(context);
        effects
    }
}

/// # Safety
/// `keymap` must be a valid keymap.
unsafe fn try_every_key(xkb: &XkbCommon, keymap: *mut xkb_keymap) -> KeyEffects {
    let mut effects = KeyEffects::new();
    unsafe {
        let first = (xkb.xkb_keymap_min_keycode)(keymap).max(EVDEV_OFFSET);
        for code in first..=(xkb.xkb_keymap_max_keycode)(keymap) {
            // A state of its own for each key: no key sees what another one locked.
            let state = (xkb.xkb_state_new)(keymap);
            if state.is_null() {
                continue;
            }
            let mods = |component| (xkb.xkb_state_serialize_mods)(state, component);
            (xkb.xkb_state_update_key)(state, code, xkb_key_direction::XKB_KEY_DOWN);
            let held = mods(xkb_state_component::XKB_STATE_MODS_DEPRESSED);
            (xkb.xkb_state_update_key)(state, code, xkb_key_direction::XKB_KEY_UP);
            let toggled = mods(xkb_state_component::XKB_STATE_MODS_LOCKED) & REAL_MODIFIERS;
            (xkb.xkb_state_unref)(state);

            let held = held & REAL_MODIFIERS & !toggled;
            if held | toggled != 0 {
                effects.insert(code - EVDEV_OFFSET, KeyEffect { held, toggled });
            }
        }
    }
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::io::Write;
    use std::os::fd::AsFd;
    use xkbcommon_dl::xkb_rule_names;

    const SHIFT: u32 = 1;
    const LOCK: u32 = 1 << 1;
    const CONTROL: u32 = 1 << 2;
    const MOD1: u32 = 1 << 3;
    const MOD5: u32 = 1 << 7;
    const ESC: u32 = 1;
    const LEFT_SHIFT: u32 = 42;
    const A: u32 = 30;
    const CAPS_LOCK: u32 = 58;
    const RIGHT_ALT: u32 = 100;

    /// The effects in a real keymap, through a file as the compositor sends
    /// it. `None` on a machine without libxkbcommon or keyboard data.
    fn effects(layout: &str, options: &str) -> Option<KeyEffects> {
        let xkb = xkbcommon_option()?;
        let (layout, options) = (
            CString::new(layout).unwrap(),
            CString::new(options).unwrap(),
        );
        let text = unsafe {
            let context = (xkb.xkb_context_new)(xkb_context_flags::XKB_CONTEXT_NO_FLAGS);
            let names = xkb_rule_names {
                rules: c"evdev".as_ptr(),
                model: c"pc105".as_ptr(),
                layout: layout.as_ptr(),
                variant: c"".as_ptr(),
                options: options.as_ptr(),
            };
            let keymap = (xkb.xkb_keymap_new_from_names)(
                context,
                &names,
                xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS,
            );
            if keymap.is_null() {
                eprintln!("no keyboard data here: nothing compared");
                return None;
            }
            let text = (xkb.xkb_keymap_get_as_string)(
                keymap,
                xkb_keymap_format::XKB_KEYMAP_FORMAT_TEXT_V1,
            );
            CStr::from_ptr(text).to_bytes_with_nul().to_vec()
        };
        let path = std::env::temp_dir().join(format!(
            "mousehop-keymap-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        File::create(&path).unwrap().write_all(&text).unwrap();
        let file = File::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let effects = from_keymap_fd(1, file.as_fd(), text.len() as u32);
        assert!(effects.is_some(), "{layout:?} {options:?}");
        effects
    }

    fn effect(effects: &KeyEffects, key: u32) -> (u32, u32) {
        let effect = effects.get(&key).copied().unwrap_or_default();
        (effect.held, effect.toggled)
    }

    #[test]
    fn caps_lock_does_what_the_keymap_says() {
        for (options, caps, esc) in [
            ("", (0, LOCK), (0, 0)),
            ("compose:caps", (0, 0), (0, 0)),
            ("compose:caps,shift:both_capslock_cancel", (0, 0), (0, 0)),
            ("caps:none", (0, 0), (0, 0)),
            ("ctrl:nocaps", (CONTROL, 0), (0, 0)),
            ("caps:swapescape", (0, 0), (0, LOCK)),
        ] {
            let Some(effects) = effects("us", options) else {
                return;
            };
            assert_eq!(effect(&effects, CAPS_LOCK), caps, "{options}");
            assert_eq!(effect(&effects, ESC), esc, "{options}");
            assert_eq!(effect(&effects, LEFT_SHIFT), (SHIFT, 0), "{options}");
            assert_eq!(effect(&effects, A), (0, 0), "{options}");
        }
    }

    #[test]
    fn right_alt_is_alt_or_altgr_by_layout() {
        for (layout, held) in [("us", MOD1), ("de", MOD5)] {
            let Some(effects) = effects(layout, "") else {
                return;
            };
            assert_eq!(effect(&effects, RIGHT_ALT), (held, 0), "{layout}");
        }
    }

    #[test]
    fn an_unusable_keymap_gives_none() {
        let path = std::env::temp_dir().join(format!("mousehop-keymap-{}-bad", std::process::id()));
        std::fs::write(&path, b"no keymap\0").unwrap();
        let file = File::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(from_keymap_fd(1, file.as_fd(), 10), None);
        assert_eq!(from_keymap_fd(1, file.as_fd(), 4096), None);
        assert_eq!(from_keymap_fd(0, file.as_fd(), 10), None);
    }
}
