//! CDP keyboard/chord parsing, screenshot image dimension parsing, and screencast frame types.

use serde::{Deserialize, Serialize};

/// Maximum wait duration permitted for `browser_wait` (30 seconds).
pub const MAX_WAIT_MS: u64 = 30_000;

/// CDP modifier bitmask flags (`Input.dispatchKeyEvent` / `Input.dispatchMouseEvent`).
pub const MODIFIER_ALT: u32 = 1;
pub const MODIFIER_CTRL: u32 = 2;
pub const MODIFIER_META: u32 = 4;
pub const MODIFIER_SHIFT: u32 = 8;

/// Parsed key press specification for CDP `Input.dispatchKeyEvent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedKeyChord {
    pub key: String,
    pub code: String,
    pub windows_virtual_key_code: u32,
    pub modifiers: u32,
    pub text: Option<String>,
}

/// Captured screenshot returned by [`crate::BrowserSession::capture_screenshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedScreenshot {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub url: String,
    pub title: String,
}

/// Raw CDP `Page.screencastFrame` event forwarded from a browser target session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreencastFrame {
    pub tab_id: String,
    pub session_id: String,
    pub screencast_session_id: i64,
    pub data_base64: String,
    pub width: u32,
    pub height: u32,
    pub timestamp_ms: i64,
}

/// Parses a key or key chord such as `"Enter"`, `"Tab"`, `"Escape"`, `"Control+a"`,
/// `"Control+Shift+r"`, `"Meta+c"`, `"Alt+ArrowLeft"`, or a single character.
pub fn parse_key_chord(chord: &str, extra_modifiers: u32) -> Result<ParsedKeyChord, String> {
    let trimmed = chord.trim();
    if trimmed.is_empty() {
        return Err("key must not be empty".to_owned());
    }

    let mut modifiers = extra_modifiers;
    let mut main_key: Option<&str> = None;

    if trimmed == "+" {
        main_key = Some("+");
    } else {
        let parts: Vec<&str> = trimmed.split('+').collect();
        for (idx, raw_part) in parts.iter().enumerate() {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            let is_last = idx + 1 == parts.len();
            if !is_last {
                match part.to_ascii_lowercase().as_str() {
                    "alt" | "option" => modifiers |= MODIFIER_ALT,
                    "control" | "ctrl" => modifiers |= MODIFIER_CTRL,
                    "meta" | "cmd" | "command" | "super" => modifiers |= MODIFIER_META,
                    "shift" => modifiers |= MODIFIER_SHIFT,
                    other => {
                        return Err(format!("unknown modifier `{other}` in key chord `{chord}`"));
                    }
                }
            } else {
                main_key = Some(part);
            }
        }
    }

    let raw_key = main_key.ok_or_else(|| format!("missing key in chord `{chord}`"))?;
    let (key, code, vk, text) = match raw_key.to_ascii_lowercase().as_str() {
        "enter" | "return" => (
            "Enter".to_owned(),
            "Enter".to_owned(),
            13,
            Some("\r".into()),
        ),
        "tab" => ("Tab".to_owned(), "Tab".to_owned(), 9, None),
        "escape" | "esc" => ("Escape".to_owned(), "Escape".to_owned(), 27, None),
        "backspace" => ("Backspace".to_owned(), "Backspace".to_owned(), 8, None),
        "delete" | "del" => ("Delete".to_owned(), "Delete".to_owned(), 46, None),
        "space" | " " => (" ".to_owned(), "Space".to_owned(), 32, Some(" ".into())),
        "arrowup" | "up" => ("ArrowUp".to_owned(), "ArrowUp".to_owned(), 38, None),
        "arrowdown" | "down" => ("ArrowDown".to_owned(), "ArrowDown".to_owned(), 40, None),
        "arrowleft" | "left" => ("ArrowLeft".to_owned(), "ArrowLeft".to_owned(), 37, None),
        "arrowright" | "right" => ("ArrowRight".to_owned(), "ArrowRight".to_owned(), 39, None),
        "home" => ("Home".to_owned(), "Home".to_owned(), 36, None),
        "end" => ("End".to_owned(), "End".to_owned(), 35, None),
        "pageup" => ("PageUp".to_owned(), "PageUp".to_owned(), 33, None),
        "pagedown" => ("PageDown".to_owned(), "PageDown".to_owned(), 34, None),
        "insert" => ("Insert".to_owned(), "Insert".to_owned(), 45, None),
        "f1" => ("F1".to_owned(), "F1".to_owned(), 112, None),
        "f2" => ("F2".to_owned(), "F2".to_owned(), 113, None),
        "f3" => ("F3".to_owned(), "F3".to_owned(), 114, None),
        "f4" => ("F4".to_owned(), "F4".to_owned(), 115, None),
        "f5" => ("F5".to_owned(), "F5".to_owned(), 116, None),
        "f6" => ("F6".to_owned(), "F6".to_owned(), 117, None),
        "f7" => ("F7".to_owned(), "F7".to_owned(), 118, None),
        "f8" => ("F8".to_owned(), "F8".to_owned(), 119, None),
        "f9" => ("F9".to_owned(), "F9".to_owned(), 120, None),
        "f10" => ("F10".to_owned(), "F10".to_owned(), 121, None),
        "f11" => ("F11".to_owned(), "F11".to_owned(), 122, None),
        "f12" => ("F12".to_owned(), "F12".to_owned(), 123, None),
        "control" | "ctrl" => {
            modifiers |= MODIFIER_CTRL;
            ("Control".to_owned(), "ControlLeft".to_owned(), 17, None)
        }
        "shift" => {
            modifiers |= MODIFIER_SHIFT;
            ("Shift".to_owned(), "ShiftLeft".to_owned(), 16, None)
        }
        "alt" => {
            modifiers |= MODIFIER_ALT;
            ("Alt".to_owned(), "AltLeft".to_owned(), 18, None)
        }
        "meta" => {
            modifiers |= MODIFIER_META;
            ("Meta".to_owned(), "MetaLeft".to_owned(), 91, None)
        }
        _ => {
            let mut chars = raw_key.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                let (code, vk) = if ch.is_ascii_alphabetic() {
                    let upper = ch.to_ascii_uppercase();
                    (format!("Key{upper}"), upper as u32)
                } else if ch.is_ascii_digit() {
                    (format!("Digit{ch}"), ch as u32)
                } else {
                    (raw_key.to_owned(), ch as u32)
                };
                let printable = (modifiers & (MODIFIER_CTRL | MODIFIER_ALT | MODIFIER_META) == 0)
                    .then(|| ch.to_string());
                (raw_key.to_owned(), code, vk, printable)
            } else {
                (raw_key.to_owned(), raw_key.to_owned(), 0, None)
            }
        }
    };

    Ok(ParsedKeyChord {
        key,
        code,
        windows_virtual_key_code: vk,
        modifiers,
        text,
    })
}

/// Extracts `(width, height)` from raw PNG or JPEG header bytes without extra image-decoding crates.
pub fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG: 8-byte signature + IHDR chunk (width at 16..20, height at 20..24, big-endian).
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some((width, height));
    }
    // JPEG: scan segments for SOF0/SOF1/SOF2 (0xFFC0..=0xFFC2).
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut idx = 2usize;
        while idx + 4 < bytes.len() {
            if bytes[idx] != 0xFF {
                idx += 1;
                continue;
            }
            while idx < bytes.len() && bytes[idx] == 0xFF {
                idx += 1;
            }
            if idx >= bytes.len() {
                break;
            }
            let marker = bytes[idx];
            idx += 1;
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
                continue;
            }
            if idx + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[idx], bytes[idx + 1]]) as usize;
            if seg_len < 2 || idx + seg_len > bytes.len() {
                break;
            }
            if matches!(
                marker,
                0xC0 | 0xC1
                    | 0xC2
                    | 0xC3
                    | 0xC5
                    | 0xC6
                    | 0xC7
                    | 0xC9
                    | 0xCA
                    | 0xCB
                    | 0xCD
                    | 0xCE
                    | 0xCF
            ) && seg_len >= 7
            {
                let height = u16::from_be_bytes([bytes[idx + 3], bytes[idx + 4]]) as u32;
                let width = u16::from_be_bytes([bytes[idx + 5], bytes[idx + 6]]) as u32;
                return Some((width, height));
            }
            idx += seg_len;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_key_chords_and_modifiers() {
        let enter = parse_key_chord("Enter", 0).unwrap();
        assert_eq!(enter.key, "Enter");
        assert_eq!(enter.windows_virtual_key_code, 13);
        assert_eq!(enter.modifiers, 0);

        let select_all = parse_key_chord("Control+a", 0).unwrap();
        assert_eq!(select_all.key, "a");
        assert_eq!(select_all.code, "KeyA");
        assert_eq!(select_all.modifiers, MODIFIER_CTRL);
        assert_eq!(select_all.text, None);

        let reload = parse_key_chord("Control+Shift+r", 0).unwrap();
        assert_eq!(reload.modifiers, MODIFIER_CTRL | MODIFIER_SHIFT);
        assert_eq!(reload.code, "KeyR");
    }

    #[test]
    fn extracts_png_dimensions() {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1280u32.to_be_bytes());
        png.extend_from_slice(&720u32.to_be_bytes());
        assert_eq!(image_dimensions(&png), Some((1280, 720)));
    }
}
