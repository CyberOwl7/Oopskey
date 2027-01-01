//! Keyboard shortcuts as people write them, such as "Ctrl+Alt+O".

/// A key with the keys held along with it. Letters and digits have their own character as `key`, as
/// Windows numbers them, and F1 to F24 follow from 0x70.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: u32,
}

const F1: u32 = 0x70;
const F24: u32 = F1 + 23;

impl Shortcut {
    /// None for a key that can't be part of a shortcut, or one that is needed for typing.
    pub fn new(ctrl: bool, alt: bool, shift: bool, key: u32) -> Option<Self> {
        let is_plain = matches!(key, 0x30..=0x39 | 0x41..=0x5A) && (ctrl || alt);
        // F12 alone belongs to debuggers.
        let is_function = (F1..=F24).contains(&key) && (ctrl || alt || shift || key != F1 + 11);
        (is_plain || is_function).then_some(Self { ctrl, alt, shift, key })
    }

    pub fn parse(text: &str) -> Option<Self> {
        let (mut ctrl, mut alt, mut shift, mut key) = (false, false, false, None);
        for part in text.split('+').map(|part| part.trim().to_ascii_uppercase()) {
            match part.as_str() {
                "CTRL" => ctrl = true,
                "ALT" => alt = true,
                "SHIFT" => shift = true,
                _ if key.is_some() => return None,
                name if name.len() == 1 => key = Some(name.as_bytes()[0] as u32),
                name => {
                    let number: u32 = name.strip_prefix('F')?.parse().ok()?;
                    key = Some(F1.checked_add(number.checked_sub(1)?)?);
                }
            }
        }
        Self::new(ctrl, alt, shift, key?)
    }
}

impl std::fmt::Display for Shortcut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (held, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if held {
                f.write_str(name)?;
            }
        }
        match self.key {
            F1..=F24 => write!(f, "F{}", self.key - F1 + 1),
            key => write!(f, "{}", key as u8 as char),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes() {
        for text in ["Ctrl+Alt+O", "Ctrl+Shift+1", "Alt+F4", "F8", "Ctrl+Alt+Shift+F24"] {
            assert_eq!(Shortcut::parse(text).unwrap().to_string(), text);
        }
        assert_eq!(Shortcut::parse(" ctrl + alt + o "), Shortcut::parse("Ctrl+Alt+O"));
    }

    #[test]
    fn refuses_what_is_no_shortcut() {
        for text in
            ["", "O", "Shift+O", "Ctrl", "Ctrl+Alt", "Ctrl+O+P", "Ctrl+Ö", "F0", "F25", "F12"]
        {
            assert_eq!(Shortcut::parse(text), None, "{text}");
        }
    }
}
