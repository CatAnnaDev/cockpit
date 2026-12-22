use std::collections::HashMap;
use std::ffi::c_void;
use std::thread;
use std::time::Duration;

type Ref = *const c_void;

const SHIFT: u64 = 1 << 17;
const CONTROL: u64 = 1 << 18;
const OPTION: u64 = 1 << 19;
const COMMAND: u64 = 1 << 20;
const HID_TAP: u32 = 0;
const HID_STATE: i32 = 1;
const KEY_ACTION_DOWN: u16 = 0;
const NO_DEAD_KEYS: u32 = 1;
const PRINTABLE_KEYS: u16 = 51;
const ENTER: u16 = 36;
const TYPED_UNITS: usize = 16;
const TYPING_PAUSE: Duration = Duration::from_millis(8);

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: Ref;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> Ref;
    fn TISGetInputSourceProperty(source: Ref, key: Ref) -> Ref;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        key: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead_keys: *mut u32,
        capacity: usize,
        length: *mut usize,
        text: *mut u16,
    ) -> i32;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
    fn CGEventSourceCreate(state: i32) -> Ref;
    fn CGEventCreateKeyboardEvent(source: Ref, key: u16, down: bool) -> Ref;
    fn CGEventSetFlags(event: Ref, flags: u64);
    fn CGEventPost(tap: u32, event: Ref);
    fn CGEventKeyboardSetUnicodeString(event: Ref, length: usize, text: *const u16);
}

unsafe extern "C" {
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
    fn CFRelease(object: Ref);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    key: u16,
    flags: u64,
}

pub struct Layout {
    keys: HashMap<char, Shortcut>,
}

fn named_key(name: &str) -> Option<u16> {
    Some(match name {
        "enter" | "return" => 36,
        "tab" => 48,
        "space" => 49,
        "backspace" => 51,
        "escape" | "esc" => 53,
        "delete" => 117,
        "home" => 115,
        "end" => 119,
        "pageup" => 116,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        _ => return None,
    })
}

impl Layout {
    pub fn current() -> Self {
        let mut keys = HashMap::new();
        let source = unsafe { TISCopyCurrentKeyboardLayoutInputSource() };
        if source.is_null() {
            return Self { keys };
        }
        let data = unsafe { TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) };
        if !data.is_null() {
            let layout = unsafe { CFDataGetBytePtr(data) };
            let keyboard = u32::from(unsafe { LMGetKbdType() });
            for (modifiers, flags) in [(0, 0), (2, SHIFT)] {
                for key in 0..PRINTABLE_KEYS {
                    let (mut dead, mut length, mut text) = (0, 0, [0u16; 4]);
                    let status = unsafe {
                        UCKeyTranslate(
                            layout,
                            key,
                            KEY_ACTION_DOWN,
                            modifiers,
                            keyboard,
                            NO_DEAD_KEYS,
                            &mut dead,
                            text.len(),
                            &mut length,
                            text.as_mut_ptr(),
                        )
                    };
                    if status == 0
                        && length == 1
                        && let Some(character) = char::from_u32(u32::from(text[0]))
                    {
                        keys.entry(character).or_insert(Shortcut { key, flags });
                    }
                }
            }
        }
        unsafe { CFRelease(source) };
        Self { keys }
    }

    pub fn parse(&self, text: &str) -> Option<Shortcut> {
        let mut parts: Vec<_> = text.split('+').map(|part| part.trim().to_lowercase()).collect();
        let last = parts.pop()?;
        let mut flags = 0;
        for modifier in parts {
            flags |= match modifier.as_str() {
                "cmd" | "command" => COMMAND,
                "shift" => SHIFT,
                "ctrl" | "control" => CONTROL,
                "alt" | "option" => OPTION,
                _ => return None,
            };
        }
        if let Some(key) = named_key(&last) {
            return Some(Shortcut { key, flags });
        }
        let mut characters = last.chars();
        let character = characters.next().filter(|_| characters.next().is_none())?;
        let base = self.keys.get(&character)?;
        Some(Shortcut { key: base.key, flags: flags | base.flags })
    }
}

pub fn is_authorized() -> bool {
    unsafe { CGPreflightPostEventAccess() || CGRequestPostEventAccess() }
}

pub fn send(shortcut: Shortcut) {
    unsafe {
        let source = CGEventSourceCreate(HID_STATE);
        for down in [true, false] {
            let event = CGEventCreateKeyboardEvent(source, shortcut.key, down);
            if event.is_null() {
                continue;
            }
            CGEventSetFlags(event, shortcut.flags);
            CGEventPost(HID_TAP, event);
            CFRelease(event);
        }
        if !source.is_null() {
            CFRelease(source);
        }
    }
}

fn chunks(text: &str) -> Vec<Vec<u16>> {
    let mut chunks: Vec<Vec<u16>> = Vec::new();
    for character in text.chars() {
        let mut units = [0; 2];
        let units = character.encode_utf16(&mut units);
        match chunks.last_mut().filter(|chunk| chunk.len() + units.len() <= TYPED_UNITS) {
            Some(chunk) => chunk.extend_from_slice(units),
            None => chunks.push(units.to_vec()),
        }
    }
    chunks
}

pub fn type_text(text: &str) {
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            send(Shortcut { key: ENTER, flags: 0 });
            thread::sleep(TYPING_PAUSE);
        }
        for chunk in chunks(line) {
            unsafe {
                let source = CGEventSourceCreate(HID_STATE);
                for down in [true, false] {
                    let event = CGEventCreateKeyboardEvent(source, 0, down);
                    if event.is_null() {
                        continue;
                    }
                    CGEventSetFlags(event, 0);
                    CGEventKeyboardSetUnicodeString(event, chunk.len(), chunk.as_ptr());
                    CGEventPost(HID_TAP, event);
                    CFRelease(event);
                }
                if !source.is_null() {
                    CFRelease(source);
                }
            }
            thread::sleep(TYPING_PAUSE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_is_cut_without_splitting_a_character() {
        let text = "\u{1f600}".repeat(9) + "end";
        let chunks = chunks(&text);
        assert!(chunks.iter().all(|chunk| chunk.len() <= TYPED_UNITS));
        assert!(chunks.iter().all(|chunk| String::from_utf16(chunk).is_ok()));
        assert_eq!(String::from_utf16(&chunks.concat()).unwrap(), text);
    }

    #[test]
    fn shortcuts_combine_modifiers_with_the_layout() {
        let keys = HashMap::from([
            ('t', Shortcut { key: 17, flags: 0 }),
            ('3', Shortcut { key: 20, flags: SHIFT }),
        ]);
        let layout = Layout { keys };
        assert_eq!(layout.parse("cmd+T"), Some(Shortcut { key: 17, flags: COMMAND }));
        assert_eq!(layout.parse("cmd+3"), Some(Shortcut { key: 20, flags: COMMAND | SHIFT }));
        assert_eq!(layout.parse("ctrl + up"), Some(Shortcut { key: 126, flags: CONTROL }));
        assert_eq!(layout.parse("hyper+t"), None);
        assert_eq!(layout.parse("cmd+"), None);
    }
}
