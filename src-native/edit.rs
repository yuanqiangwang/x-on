//! UTF-16 editing buffer for the custom-drawn single-line input.
//!
//! Committed text and the uncommitted IME composition string live in separate
//! buffers. This keeps IME cancellation lossless and matches DirectWrite's UTF-16
//! `textPosition` indices without ever slicing inside a surrogate pair.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditBuffer {
    text: Vec<u16>,
    caret: usize,
    anchor: usize,
    pub comp: Vec<u16>,
    pub comp_cursor: usize,
    pub composing: bool,
}

impl EditBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        // Clear through volatile writes: edit buffers may hold a typed password.
        xon_core::snippets::crypto::zeroize_u16(&mut self.text);
        self.text.clear();
        self.caret = 0;
        self.anchor = 0;
        xon_core::snippets::crypto::zeroize_u16(&mut self.comp);
        self.comp.clear();
        self.comp_cursor = 0;
        self.composing = false;
    }

    pub fn text_string(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Rendered UTF-16 buffer (`committed[..caret] + comp + committed[caret..]`),
    /// optional composition range in that buffer, and visual caret offset.
    pub fn rendered(&self) -> (Vec<u16>, Option<(usize, usize)>, usize) {
        let mut out = Vec::with_capacity(self.text.len() + self.comp.len());
        out.extend_from_slice(&self.text[..self.caret]);
        let comp_start = out.len();
        out.extend_from_slice(&self.comp);
        out.extend_from_slice(&self.text[self.caret..]);
        let range = if self.comp.is_empty() {
            None
        } else {
            Some((comp_start, self.comp.len()))
        };
        (out, range, comp_start + self.comp_cursor)
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        if self.anchor == self.caret {
            None
        } else {
            Some((self.anchor.min(self.caret), self.anchor.max(self.caret)))
        }
    }

    pub fn selected_string(&self) -> String {
        match self.selection() {
            Some((a, b)) => String::from_utf16_lossy(&self.text[a..b]),
            None => String::new(),
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    pub fn begin_composition(&mut self) {
        self.composing = true;
        self.comp.clear();
        self.comp_cursor = 0;
        self.anchor = self.caret;
    }

    /// Replace the composition string. `cursor_chars` is a character index (as
    /// reported by GCS_CURSORPOS); clamped to the composition length.
    pub fn set_composition(&mut self, comp: Vec<u16>, cursor_chars: Option<usize>) {
        let len_chars = comp.iter().filter(|u| !is_low_surrogate(**u)).count();
        let chars = cursor_chars.unwrap_or(len_chars).min(len_chars);
        let cursor_units = char_index_to_utf16(&comp, chars);
        self.comp = comp;
        self.comp_cursor = cursor_units;
        self.composing = true;
        self.anchor = self.caret;
    }

    pub fn set_composition_cursor_units(&mut self, cursor_units: usize) {
        self.comp_cursor = floor_boundary(&self.comp, cursor_units.min(self.comp.len()));
    }

    /// Cancel uncommitted composition only; committed text is never touched.
    pub fn cancel_composition(&mut self) {
        self.comp.clear();
        self.comp_cursor = 0;
        self.composing = false;
    }

    pub fn commit_result(&mut self, units: Vec<u16>) {
        self.comp.clear();
        self.comp_cursor = 0;
        self.composing = false;
        self.insert_committed(&units);
    }

    pub fn insert_str(&mut self, s: &str) {
        self.insert_committed(&s.encode_utf16().collect::<Vec<_>>());
    }

    pub fn insert_committed(&mut self, units: &[u16]) {
        let clean: Vec<u16> = units
            .iter()
            .copied()
            .filter(|u| *u != 13 && *u != 10 && *u >= 32 || *u == 9)
            .collect();
        let range = self.selection().unwrap_or((self.caret, self.caret));
        let start = range.0;
        let end = range.1;
        let mut next = Vec::with_capacity(self.text.len() - (end - start) + clean.len());
        next.extend_from_slice(&self.text[..start]);
        next.extend_from_slice(&clean);
        let new_caret = start + clean.len();
        next.extend_from_slice(&self.text[end..]);
        self.text = next;
        self.caret = new_caret;
        self.anchor = new_caret;
        self.comp.clear();
        self.comp_cursor = 0;
        self.composing = false;
    }

    pub fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            self.text.drain(a..b);
            self.caret = a;
            self.anchor = a;
            true
        } else {
            false
        }
    }

    pub fn backspace(&mut self) -> bool {
        if self.composing && !self.comp.is_empty() {
            // IME normally handles Backspace via DefWindowProc; fallback for CJK.
            let new_end = prev_boundary(&self.comp, self.comp_cursor);
            self.comp.drain(new_end..self.comp_cursor);
            self.comp_cursor = new_end;
            self.anchor = self.caret;
            return true;
        }
        if self.delete_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let prev = prev_boundary(&self.text, self.caret);
        self.text.drain(prev..self.caret);
        self.caret = prev;
        self.anchor = prev;
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let next = next_boundary(&self.text, self.caret);
        self.text.drain(self.caret..next);
        true
    }

    pub fn move_left(&mut self, extend: bool) {
        self.caret = prev_boundary(&self.text, self.caret);
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        self.caret = next_boundary(&self.text, self.caret);
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn move_home(&mut self, extend: bool) {
        self.caret = 0;
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn move_end(&mut self, extend: bool) {
        self.caret = self.text.len();
        if !extend {
            self.anchor = self.caret;
        }
    }

    /// Set caret from a UTF-16 offset in the rendered string. Offsets inside the
    /// composition string move `comp_cursor`; offsets outside map to committed text.
    pub fn set_caret_rendered(&mut self, rendered_pos: usize, extend: bool) {
        if self.comp.is_empty() {
            let pos = floor_boundary(&self.text, rendered_pos.min(self.text.len()));
            self.caret = pos;
            if !extend {
                self.anchor = pos;
            }
            return;
        }
        let start = self.caret;
        let end = start + self.comp.len();
        if rendered_pos < start {
            let pos = floor_boundary(&self.text, rendered_pos);
            self.caret = pos;
            if !extend {
                self.anchor = pos;
            }
        } else if rendered_pos >= end {
            let pos = floor_boundary(&self.text, rendered_pos - self.comp.len());
            self.caret = pos;
            if !extend {
                self.anchor = pos;
            }
        } else {
            self.comp_cursor = floor_boundary(&self.comp, rendered_pos - start);
            if !extend {
                self.anchor = self.caret;
            }
        }
    }
}

fn is_low_surrogate(u: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&u)
}

fn is_high_surrogate(u: u16) -> bool {
    (0xD800..=0xDBFF).contains(&u)
}

fn is_boundary(s: &[u16], pos: usize) -> bool {
    if pos == 0 || pos >= s.len() {
        return true;
    }
    !(is_high_surrogate(s[pos - 1]) && is_low_surrogate(s[pos]))
}

pub fn floor_boundary(s: &[u16], mut pos: usize) -> usize {
    pos = pos.min(s.len());
    while pos > 0 && !is_boundary(s, pos) {
        pos -= 1;
    }
    pos
}

fn prev_boundary(s: &[u16], pos: usize) -> usize {
    let mut p = pos.min(s.len());
    if p == 0 {
        return 0;
    }
    p -= 1;
    while p > 0 && !is_boundary(s, p) {
        p -= 1;
    }
    p
}

fn next_boundary(s: &[u16], pos: usize) -> usize {
    if pos >= s.len() {
        return s.len();
    }
    let mut p = pos + 1;
    while p < s.len() && !is_boundary(s, p) {
        p += 1;
    }
    p
}

fn char_index_to_utf16(s: &[u16], chars: usize) -> usize {
    let mut count = 0;
    for (i, u) in s.iter().enumerate() {
        if !is_low_surrogate(*u) {
            if count == chars {
                return i;
            }
            count += 1;
        }
    }
    s.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_compose_commit_then_compose_more_preserves_text() {
        let mut e = EditBuffer::new();
        e.begin_composition();
        e.set_composition("ni".encode_utf16().collect(), None);
        assert_eq!(e.rendered().0, "ni".encode_utf16().collect::<Vec<_>>());
        e.commit_result("你".encode_utf16().collect());
        e.begin_composition();
        e.set_composition("hao".encode_utf16().collect(), None);
        assert_eq!(e.rendered().2, 4); // 你 (1 UTF-16 unit) + 3 ASCII letters
        e.commit_result("好".encode_utf16().collect());
        assert_eq!(e.text_string(), "你好");
        assert!(e.comp.is_empty());
        assert!(!e.composing);
        assert_eq!(e.text_string(), "你好");
    }

    #[test]
    fn ime_cancel_keeps_committed_text() {
        let mut e = EditBuffer::new();
        e.insert_str("ab你");
        e.begin_composition();
        e.set_composition("csh".encode_utf16().collect(), None);
        e.cancel_composition();
        assert_eq!(e.text_string(), "ab你");
        assert_eq!(e.caret(), 3);
    }

    #[test]
    fn cursor_position_is_character_index_with_surrogate_pair() {
        let mut e = EditBuffer::new();
        let emoji = "🙂";
        e.begin_composition();
        e.set_composition("🙂abc".encode_utf16().collect(), Some(1));
        assert_eq!(e.rendered().2, 2); // emoji = 2 UTF-16 units
        let _ = emoji;
    }

    #[test]
    fn insert_char_temp_replaced_by_result() {
        let mut e = EditBuffer::new();
        e.insert_str("前");
        e.begin_composition();
        // CS_INSERTCHAR puts temporary char into composition buffer.
        e.set_composition("x".encode_utf16().collect(), Some(1));
        assert_eq!(String::from_utf16_lossy(&e.rendered().0), "前x");
        e.commit_result("选".encode_utf16().collect());
        assert_eq!(e.text_string(), "前选");
    }

    #[test]
    fn selection_replace_and_select_all() {
        let mut e = EditBuffer::new();
        e.insert_str("hello世界");
        e.select_all();
        assert_eq!(e.selected_string(), "hello世界");
        e.insert_str("新");
        assert_eq!(e.text_string(), "新");
    }

    #[test]
    fn shift_left_keeps_anchor_without_corruption() {
        let mut e = EditBuffer::new();
        e.insert_str("abcd");
        e.move_left(false);
        e.move_left(true);
        assert_eq!(e.selected_string(), "c");
        e.insert_str("X");
        assert_eq!(e.text_string(), "abXd");
    }

    #[test]
    fn surrogate_pair_never_split_by_move_or_delete() {
        let mut e = EditBuffer::new();
        e.insert_str("a🙂b");
        assert_eq!(e.caret(), 4);
        e.move_left(false);
        assert_eq!(e.caret(), 3);
        e.move_left(false);
        assert_eq!(e.caret(), 1);
        e.move_right(false);
        assert_eq!(e.caret(), 3);
        e.backspace();
        assert_eq!(e.text_string(), "ab");
    }

    #[test]
    fn paste_strips_newlines_and_control_chars() {
        let mut e = EditBuffer::new();
        e.insert_str("a\r\nb\u{0}c\td");
        assert_eq!(e.text_string(), "abc\td");
    }
}
