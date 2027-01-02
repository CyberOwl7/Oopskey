//! Reads and edits the focused text field through Windows UI Automation, the interface that
//! screen readers use. Nothing here records keystrokes.

use std::time::Duration;

use oopskey_core::{Correction, Issue, with_plain_spaces};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::{BSTR, Interface, Result};

use crate::hold::Hold;
use crate::keys::OWN;
use crate::system;

/// Longest stretch of text checked at once, in UTF-16 units. Visible text is far shorter.
const MAX_TEXT: i32 = 20_000;
/// Text behind a mistake is typed again along with it, if it is no longer than this.
const MOST_RETYPED: usize = 40;

pub type Range = IUIAutomationTextRange;

pub struct Reader {
    uia: IUIAutomation,
}

/// The text field that has the keyboard focus.
pub struct Field {
    element: IUIAutomationElement,
    pub bounds: RECT,
    /// The visible text, or all of it when the field can't say which part is visible.
    pub text: String,
    /// Where the caret is in `text`, in `char`s.
    pub caret: Option<usize>,
    /// Whether some of the text is selected. Then the next key replaces it.
    pub has_selection: bool,
    access: Access,
}

#[derive(Clone)]
enum Access {
    /// The field can say where each word is on screen.
    Ranges { pattern: IUIAutomationTextPattern, visible: Range },
    /// The field only offers its whole value.
    Value(IUIAutomationValuePattern),
}

impl Reader {
    /// Must be created and used on one thread, which this turns into a COM worker thread.
    pub fn new() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            // An app that hangs must not hang Oopskey with it.
            let limits: IUIAutomation2 = uia.cast()?;
            limits.SetConnectionTimeout(1000)?;
            limits.SetTransactionTimeout(1000)?;
            Ok(Self { uia })
        }
    }

    /// The focused field, or `None` when the focus is not on editable, non-secret text.
    pub fn focused(&self) -> Option<Field> {
        let element = unsafe { self.uia.GetFocusedElement() }.ok()?;
        Field::read(element)
    }

    pub fn is_same_field(&self, a: &Field, b: &Field) -> bool {
        unsafe { self.uia.CompareElements(&a.element, &b.element) }.is_ok_and(|same| same.as_bool())
    }
}

impl Field {
    fn read(element: IUIAutomationElement) -> Option<Self> {
        unsafe {
            // When a field can't say whether it is a password, treat it as one.
            if element.CurrentIsPassword().map_or(true, |p| p.as_bool()) {
                return None;
            }
            let bounds = element.CurrentBoundingRectangle().ok()?;
            let value: Option<IUIAutomationValuePattern> =
                element.GetCurrentPatternAs(UIA_ValuePatternId).ok();
            let pattern: Option<IUIAutomationTextPattern> =
                element.GetCurrentPatternAs(UIA_TextPatternId).ok();

            let read_only = value.as_ref().and_then(|v| v.CurrentIsReadOnly().ok());
            if read_only.is_some_and(|r| r.as_bool()) {
                return None;
            }
            if let Some(pattern) = pattern
                && let Ok(document) = pattern.DocumentRange()
            {
                if read_only.is_none() && !accepts_typing(&element, &document) {
                    return None;
                }
                let visible = visible_range(&pattern).unwrap_or(document);
                let text = string(visible.GetText(MAX_TEXT).ok()?);
                let (caret, has_selection) = match caret_in(&pattern, &visible) {
                    Some((caret, has_selection)) => (Some(caret), has_selection),
                    None => (None, false),
                };
                // The editor of Discord has an invisible character as long as it is empty.
                let is_empty = text.contains('\u{feff}')
                    && text.chars().all(|c| matches!(c, '\u{feff}' | '\r' | '\n'));
                let (text, caret) =
                    if is_empty { (String::new(), caret.and(Some(0))) } else { (text, caret) };
                let access = Access::Ranges { pattern, visible };
                return Some(Self { element, bounds, text, caret, has_selection, access });
            }
            let value = value?;
            if element.CurrentControlType().ok()? != UIA_EditControlTypeId {
                return None;
            }
            let text = string(value.CurrentValue().ok()?);
            if text.len() > MAX_TEXT as usize {
                return None;
            }
            let access = Access::Value(value);
            Some(Self { element, bounds, text, caret: None, has_selection: false, access })
        }
    }

    pub fn knows_positions(&self) -> bool {
        matches!(self.access, Access::Ranges { .. })
    }

    /// Finds an issue in the live field. Apps count characters in different ways, so every
    /// candidate is accepted only if it holds exactly the flagged text.
    pub fn locate(&self, issue: &Issue) -> Option<Range> {
        self.locate_text(issue.start, &issue.text)
    }

    fn locate_text(&self, start: usize, text: &str) -> Option<Range> {
        let Access::Ranges { visible, .. } = &self.access else {
            return None;
        };
        let before = &self.text[..byte_index(&self.text, start)];
        let utf16 = before.encode_utf16().count();
        let line_breaks_as_one = utf16 - before.matches("\r\n").count();
        let mut tried = Vec::new();
        for offset in [utf16, line_breaks_as_one, start] {
            if tried.contains(&offset) {
                continue;
            }
            tried.push(offset);
            if let Ok(range) = range_at(visible, offset, text)
                && holds(&range, text)
            {
                return Some(range);
            }
        }
        let nth = before.matches(text).count();
        find_nth(visible, text, nth)
    }

    /// Where a range is on screen, one rectangle for each line, cut to the visible field.
    pub fn rects(&self, range: &Range) -> Vec<RECT> {
        let Ok(array) = (unsafe { range.GetBoundingRectangles() }) else {
            return Vec::new();
        };
        doubles(array)
            .as_chunks::<4>()
            .0
            .iter()
            .filter_map(|r| {
                let rect = RECT {
                    left: (r[0] as i32).max(self.bounds.left),
                    top: (r[1] as i32).max(self.bounds.top),
                    right: ((r[0] + r[2]) as i32).min(self.bounds.right),
                    bottom: ((r[1] + r[3]) as i32).min(self.bounds.bottom),
                };
                (rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
            })
            .collect()
    }

    /// Replaces the flagged text. Returns false, changing nothing, if the field has moved on.
    pub fn apply(&self, issue: &Issue, range: Option<&Range>, replacement: &str) -> bool {
        match (&self.access, range) {
            (Access::Ranges { pattern, visible }, Some(range)) => unsafe {
                if !holds(range, &issue.text) {
                    return false;
                }
                let at_end = self.caret_is_at_end(pattern, visible);
                if range.Select().is_err() || !selection_becomes(pattern, &issue.text) {
                    return false;
                }
                // Typing over the selection keeps the app's own undo working.
                let mut keys = typed(replacement);
                if at_end {
                    keys.extend(ctrl_end());
                }
                SendInput(&keys, size_of::<INPUT>() as i32) == keys.len() as u32
            },
            (Access::Value(value), _) => unsafe {
                if value.CurrentValue().is_ok_and(|now| string(now) != self.text) {
                    return false;
                }
                let mut text = self.text.clone();
                let span = byte_index(&text, issue.start)..byte_index(&text, issue.end);
                text.replace_range(span, replacement);
                value.SetValue(&BSTR::from(text)).is_ok()
            },
            _ => false,
        }
    }

    /// Whether text can be corrected here while it is typed. An address bar completes what is typed,
    /// so there it has to be a search with several words.
    pub fn is_for_prose(&self) -> bool {
        let name = |name: Result<BSTR>| name.map(string).unwrap_or_default().to_lowercase();
        let (class, id) = unsafe {
            (name(self.element.CurrentClassName()), name(self.element.CurrentAutomationId()))
        };
        let is_address_bar = class.contains("omnibox") || id.contains("urlbar");
        self.knows_positions() && (!is_address_bar || is_search(&self.text))
    }

    /// The field as it will be once a space has been typed at `caret`, if a `correction` can then be
    /// made with keys alone, which the app gets in the right order.
    pub fn after_space(&self, caret: usize, correction: &Correction) -> Option<Self> {
        if correction.behind > MOST_RETYPED || system::is_text_box(&self.class()) {
            return None;
        }
        let mut text = self.text.clone();
        text.insert(byte_index(&text, caret), ' ');
        let (element, access) = (self.element.clone(), self.access.clone());
        let caret = Some(caret + 1);
        let field =
            Self { element, bounds: self.bounds, text, caret, has_selection: false, access };
        field.is_for_prose().then_some(field)
    }

    fn class(&self) -> String {
        unsafe { self.element.CurrentClassName() }.map(string).unwrap_or_default()
    }

    /// Corrects what was typed just before the caret, and puts the caret back. `is_quiet` says whether
    /// still nothing else was typed.
    pub fn correct(&self, correction: &Correction, is_quiet: impl Fn() -> bool) -> bool {
        if correction.behind <= MOST_RETYPED {
            self.retype(correction, is_quiet)
        } else {
            is_quiet() && self.replace(correction)
        }
    }

    /// Deletes from the caret back to the first wrong letter and types all of that again. Selecting it
    /// would be easier to take back, but everybody would see it flash.
    fn retype(&self, correction: &Correction, is_quiet: impl Fn() -> bool) -> bool {
        let (wrong, kept) = (correction.wrong.chars().count(), correction.kept());
        let length = wrong - kept + correction.behind;
        let behind = self.text.chars().skip(correction.start + wrong);
        // Web pages turn a space into this one where they need it.
        let behind = behind.take(correction.behind).map(|c| if c == '\u{a0}' { ' ' } else { c });
        let right: String = correction.right.chars().skip(kept).chain(behind).collect();
        system::end_undo_step();
        // No keys, nothing to see. Rich text boxes would also ignore arrow keys that come this fast.
        if system::is_text_box(&self.class()) {
            return system::replace_before_caret(length, &right, is_quiet);
        }
        // Moving the caret ends a step of "undo". Without that, taking the correction back would also
        // take back what was typed before it.
        let mut keys: Vec<INPUT> = [VK_LEFT, VK_RIGHT].into_iter().flat_map(press).collect();
        keys.extend((0..length).flat_map(|_| press(VK_BACK)));
        keys.extend(typed(&right));
        // Everything that takes time is done, so the next key can hardly come before these.
        if !is_quiet() {
            return false;
        }
        let sent = unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
        sent == keys.len() as u32
    }

    /// What was replaced stays selected when it is taken back, and the next key would overwrite it.
    /// This puts the caret back to where it was before the `correction`. Does nothing unless exactly
    /// what was replaced is selected.
    pub fn deselect(&self, correction: &Correction, is_quiet: impl Fn() -> bool) -> bool {
        let Access::Ranges { pattern, .. } = &self.access else { return false };
        let selected = unsafe {
            pattern
                .GetSelection()
                .and_then(|ranges| ranges.GetElement(0))
                .and_then(|range| range.GetText(MAX_TEXT))
        };
        let Ok(selected) = selected.map(|selected| with_plain_spaces(&string(selected))) else {
            return false;
        };
        let length = correction.wrong.chars().count() + correction.behind;
        let kept = correction.kept();
        let text = self.text.chars().skip(correction.start + kept).take(length - kept);
        let text: String = text.collect();
        // Far behind the caret, only the mistake itself was replaced.
        let steps = if selected.is_empty() {
            return false;
        } else if selected == with_plain_spaces(&text) {
            0
        } else if selected == with_plain_spaces(&correction.wrong) {
            correction.behind
        } else {
            return false;
        };
        let _hold = Hold::start();
        if system::is_text_box(&self.class()) && steps == 0 {
            return is_quiet() && system::end_selection();
        }
        // The first one only goes to the end of the selection.
        let keys: Vec<INPUT> = (0..=steps).flat_map(|_| press(VK_RIGHT)).collect();
        is_quiet() && unsafe { SendInput(&keys, size_of::<INPUT>() as i32) } == keys.len() as u32
    }

    /// Selects only the mistake, which takes a moment, and then moves the caret back.
    fn replace(&self, correction: &Correction) -> bool {
        let Access::Ranges { pattern, .. } = &self.access else {
            return false;
        };
        let Some(range) = self.locate_text(correction.start, &correction.wrong) else {
            return false;
        };
        unsafe {
            if range.Select().is_err() || !selection_becomes(pattern, &correction.wrong) {
                return false;
            }
            system::end_undo_step();
            // Rich text boxes ignore arrow keys that come right behind text.
            let has_arrows = !system::is_rich_text_box(&self.class());
            let mut keys = typed(&correction.right);
            if has_arrows {
                keys.extend((0..correction.behind).flat_map(|_| press(VK_RIGHT)));
            }
            if SendInput(&keys, size_of::<INPUT>() as i32) != keys.len() as u32 {
                return false;
            }
            put_caret_back(pattern, correction, has_arrows);
            system::end_undo_step();
            true
        }
    }

    /// True when the person is typing at the very end, where the caret should return to.
    unsafe fn caret_is_at_end(&self, pattern: &IUIAutomationTextPattern, visible: &Range) -> bool {
        let Ok(document) = (unsafe { pattern.DocumentRange() }) else {
            return false;
        };
        let end = TextPatternRangeEndpoint_End;
        self.caret == Some(self.text.chars().count())
            && unsafe { visible.CompareEndpoints(end, &document, end) }.is_ok_and(|d| d == 0)
    }
}

/// For fields that have no "value", such as word processors. Web pages and other read-only
/// documents answer that they are read-only, or give no answer.
unsafe fn accepts_typing(element: &IUIAutomationElement, document: &Range) -> bool {
    unsafe {
        let answer = document.GetAttributeValue(UIA_IsReadOnlyAttributeId).ok();
        match answer.and_then(|v| bool::try_from(&v).ok()) {
            Some(read_only) => !read_only,
            None => element.CurrentControlType().is_ok_and(|t| t == UIA_EditControlTypeId),
        }
    }
}

/// One range from the first visible paragraph to the last one.
unsafe fn visible_range(pattern: &IUIAutomationTextPattern) -> Option<Range> {
    let (start, end) = (TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End);
    unsafe {
        let parts = pattern.GetVisibleRanges().ok()?;
        let count = parts.Length().ok()?;
        let first = parts.GetElement(0).ok()?;
        let last = parts.GetElement(count - 1).ok()?;
        let whole = first.Clone().ok()?;
        whole.MoveEndpointByRange(end, &last, end).ok()?;

        // Start at a paragraph, or a half-scrolled sentence would look like a mistake.
        if let Ok(paragraph) = first.Clone()
            && paragraph.ExpandToEnclosingUnit(TextUnit_Paragraph).is_ok()
            && paragraph.CompareEndpoints(start, &whole, start).is_ok_and(|d| d < 0)
        {
            let _ = whole.MoveEndpointByRange(start, &paragraph, start);
        }
        // The same at the end. Rich text boxes also leave out the line that was just begun.
        if let Ok(paragraph) = last.Clone()
            && paragraph.ExpandToEnclosingUnit(TextUnit_Paragraph).is_ok()
            && paragraph.CompareEndpoints(end, &whole, end).is_ok_and(|d| d > 0)
        {
            let _ = whole.MoveEndpointByRange(end, &paragraph, end);
        }
        Some(whole)
    }
}

/// Where the caret is, and whether something is selected.
unsafe fn caret_in(pattern: &IUIAutomationTextPattern, visible: &Range) -> Option<(usize, bool)> {
    let (start, end) = (TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End);
    unsafe {
        let selection = pattern.GetSelection().ok()?.GetElement(0).ok()?;
        if selection.CompareEndpoints(start, visible, start).ok()? < 0
            || selection.CompareEndpoints(end, visible, end).ok()? > 0
        {
            return None;
        }
        let before = visible.Clone().ok()?;
        before.MoveEndpointByRange(end, &selection, end).ok()?;
        let has_selection = selection.CompareEndpoints(start, &selection, end).ok()? != 0;
        Some((string(before.GetText(MAX_TEXT).ok()?).chars().count(), has_selection))
    }
}

fn range_at(visible: &Range, offset: usize, text: &str) -> Result<Range> {
    let (start, end) = (TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End);
    let length = text.encode_utf16().count() as i32;
    unsafe {
        let range = visible.Clone()?;
        range.MoveEndpointByRange(end, visible, start)?;
        range.MoveEndpointByUnit(end, TextUnit_Character, offset as i32)?;
        range.MoveEndpointByRange(start, &range, end)?;
        range.MoveEndpointByUnit(end, TextUnit_Character, length)?;
        Ok(range)
    }
}

fn find_nth(visible: &Range, text: &str, nth: usize) -> Option<Range> {
    let (start, end) = (TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End);
    let wanted = BSTR::from(text);
    unsafe {
        let rest = visible.Clone().ok()?;
        for _ in 0..nth {
            let hit = rest.FindText(&wanted, false, false).ok()?;
            rest.MoveEndpointByRange(start, &hit, end).ok()?;
        }
        rest.FindText(&wanted, false, false).ok()
    }
}

fn holds(range: &Range, text: &str) -> bool {
    let limit = text.encode_utf16().count() as i32 + 1;
    unsafe { range.GetText(limit) }.is_ok_and(|found| string(found) == text)
}

/// Waits until the caret is back behind everything that was typed. Without arrow keys, or where they
/// are ignored, it is still behind the correction once that has arrived, and has to be moved in
/// another way. That has to be quick, because the next key goes to where the caret is.
unsafe fn put_caret_back(
    pattern: &IUIAutomationTextPattern,
    correction: &Correction,
    has_arrows: bool,
) {
    let (tries, wait, enough) = if has_arrows { (15, 15, 2) } else { (100, 2, 1) };
    let stuck = correction.start + correction.right.chars().count();
    let wanted = stuck + correction.behind;
    let mut times_stuck = 0;
    for _ in 0..tries {
        std::thread::sleep(Duration::from_millis(wait));
        let Some(visible) = (unsafe { visible_range(pattern) }) else { return };
        let caret = unsafe { caret_in(pattern, &visible) };
        if caret == Some((wanted, false)) {
            return;
        }
        let right = correction.right.as_str();
        let has_arrived = unsafe { visible.GetText(MAX_TEXT) }.map(string).is_ok_and(|text| {
            // A range from the middle of the change ends too early, before the caret's place.
            text.chars().count() >= wanted
                && text[byte_index(&text, correction.start)..].starts_with(right)
        });
        times_stuck =
            if has_arrived && caret == Some((stuck, false)) { times_stuck + 1 } else { 0 };
        if times_stuck == enough {
            if let Some(range) = unsafe { place(&visible, wanted) } {
                let _ = unsafe { range.Select() };
            }
            return;
        }
    }
}

/// An empty range behind that many characters.
unsafe fn place(visible: &Range, at: usize) -> Option<Range> {
    let (start, end) = (TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End);
    let text = string(unsafe { visible.GetText(MAX_TEXT) }.ok()?);
    let before = &text[..byte_index(&text, at)];
    let utf16 = before.encode_utf16().count();
    [utf16, utf16 - before.matches("\r\n").count(), at].into_iter().find_map(|offset| unsafe {
        let range = range_at(visible, offset, "").ok()?;
        let until = visible.Clone().ok()?;
        until.MoveEndpointByRange(end, &range, start).ok()?;
        (string(until.GetText(MAX_TEXT).ok()?) == before).then_some(range)
    })
}

/// Browsers move the selection a moment after they are asked to.
unsafe fn selection_becomes(pattern: &IUIAutomationTextPattern, text: &str) -> bool {
    for _ in 0..30 {
        let selected = unsafe { pattern.GetSelection().and_then(|s| s.GetElement(0)) };
        if selected.is_ok_and(|range| holds(&range, text)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn string(text: BSTR) -> String {
    String::from_utf16_lossy(&text)
}

fn byte_index(text: &str, char_index: usize) -> usize {
    text.char_indices().nth(char_index).map_or(text.len(), |(i, _)| i)
}

/// Copies an array of numbers from UI Automation and frees it.
fn doubles(array: *mut SAFEARRAY) -> Vec<f64> {
    if array.is_null() {
        return Vec::new();
    }
    unsafe {
        let count = SafeArrayGetUBound(array, 1).map_or(0, |last| last + 1).max(0) as usize;
        let mut data = std::ptr::null_mut();
        let mut out = Vec::new();
        if count > 0 && SafeArrayAccessData(array, &mut data).is_ok() {
            out = std::slice::from_raw_parts(data as *const f64, count).to_vec();
            let _ = SafeArrayUnaccessData(array);
        }
        let _ = SafeArrayDestroy(array);
        out
    }
}

fn typed(text: &str) -> Vec<INPUT> {
    if text.is_empty() {
        return press(VK_DELETE).to_vec();
    }
    text.encode_utf16()
        .flat_map(|unit| {
            let down = KEYEVENTF_UNICODE;
            [key(VIRTUAL_KEY(0), unit, down), key(VIRTUAL_KEY(0), unit, down | KEYEVENTF_KEYUP)]
        })
        .collect()
}

fn ctrl_end() -> [INPUT; 4] {
    let [down, up] = press(VK_END);
    [key(VK_CONTROL, 0, KEYBD_EVENT_FLAGS(0)), down, up, key(VK_CONTROL, 0, KEYEVENTF_KEYUP)]
}

/// Presses a navigation key, which Windows tells from the number pad by the "extended" flag.
fn press(vk: VIRTUAL_KEY) -> [INPUT; 2] {
    let down = KEYEVENTF_EXTENDEDKEY;
    [key(vk, 0, down), key(vk, 0, down | KEYEVENTF_KEYUP)]
}

/// `unit` is the character to type, or zero for a key.
fn key(vk: VIRTUAL_KEY, unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    // Some programs look at where the key is on the keyboard.
    let place = || unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let unit = if vk.0 == 0 { unit } else { place() };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: unit, dwFlags: flags, time: 0, dwExtraInfo: OWN },
        },
    }
}

/// Whether this is what somebody looks for, and not an address or a command of the browser.
fn is_search(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let is_plain = |word: &str| !word.contains(['.', ':', '/', '\\', '@']);
    words.next().is_some_and(is_plain)
        && (words.next().is_some() || text.ends_with([' ', '\u{a0}']))
}

#[cfg(test)]
mod tests {
    use super::is_search;

    #[test]
    fn tells_searches_from_addresses() {
        for text in ["helo my friend.", "recieved ", "how to fix example.com"] {
            assert!(is_search(text), "{text}");
        }
        for text in
            ["", "recieved", "example.com", "example.com teh", "file:///C:/teh page", "@tabs teh "]
        {
            assert!(!is_search(text), "{text}");
        }
    }
}
