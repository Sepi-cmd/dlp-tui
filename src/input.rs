//! A small single-line text input with a character-indexed cursor.

#[derive(Debug, Clone, Default)]
pub struct TextInput {
    pub value: String,
    /// Cursor position in Unicode scalar values (`0..=char_count`).
    pub cursor: usize,
}

impl TextInput {
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let cursor = value.chars().count();
        Self { value, cursor }
    }

    pub fn set(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.cursor = self.value.chars().count();
    }

    /// Byte offset of the cursor; always on a UTF-8 boundary.
    pub fn cursor_byte(&self) -> usize {
        self.value
            .char_indices()
            .nth(self.cursor)
            .map(|(idx, _)| idx)
            .unwrap_or(self.value.len())
    }

    pub fn insert_char(&mut self, ch: char) {
        let byte = self.cursor_byte();
        self.value.insert(byte, ch);
        self.cursor += 1;
    }

    /// Insert pasted or typed text, flattening newlines and tabs to spaces.
    pub fn insert_str(&mut self, text: &str) {
        let clean: String = text
            .chars()
            .map(|c| match c {
                '\n' | '\r' | '\t' => ' ',
                c if c.is_control() => '\0',
                c => c,
            })
            .filter(|c| *c != '\0')
            .collect();
        if clean.is_empty() {
            return;
        }
        let byte = self.cursor_byte();
        self.value.insert_str(byte, &clean);
        self.cursor += clean.chars().count();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let end = self.cursor_byte();
        self.cursor -= 1;
        let start = self.cursor_byte();
        self.value.replace_range(start..end, "");
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.value.chars().count() {
            return;
        }
        let start = self.cursor_byte();
        let end = self.value[start..]
            .char_indices()
            .nth(1)
            .map(|(idx, _)| start + idx)
            .unwrap_or(self.value.len());
        self.value.replace_range(start..end, "");
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.value.chars().count());
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.chars().count();
    }

    /// Delete the word before the cursor (Ctrl+W).
    pub fn delete_word_back(&mut self) {
        let chars: Vec<char> = self.value.chars().collect();
        if chars.is_empty() || self.cursor == 0 {
            return;
        }
        let mut i = self.cursor;
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !chars[i - 1].is_whitespace() {
            i -= 1;
        }
        let start = self
            .value
            .char_indices()
            .nth(i)
            .map(|(b, _)| b)
            .unwrap_or(self.value.len());
        let end = self
            .value
            .char_indices()
            .nth(self.cursor)
            .map(|(b, _)| b)
            .unwrap_or(self.value.len());
        self.value.replace_range(start..end, "");
        self.cursor = i;
    }

    /// Delete from the start of the line to the cursor (Ctrl+U).
    pub fn delete_to_start(&mut self) {
        let end = self.cursor_byte();
        self.value.replace_range(0..end, "");
        self.cursor = 0;
    }

    /// Delete from the cursor to the end of the line (Ctrl+K).
    pub fn delete_to_end(&mut self) {
        let start = self.cursor_byte();
        self.value.truncate(start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_handles_unicode() {
        let mut input = TextInput::new("Привет");
        assert_eq!(input.cursor, 6);
        input.home();
        input.delete();
        assert_eq!(input.value, "ривет");
        input.end();
        input.insert_str(", мир");
        assert_eq!(input.value, "ривет, мир");
        input.backspace();
        assert_eq!(input.value, "ривет, ми");
        input.insert_char('р');
        assert_eq!(input.value, "ривет, мир");
    }

    #[test]
    fn paste_flattens_control_characters() {
        let mut input = TextInput::new("");
        input.insert_str("https://a\nhttps://b\tc\r");
        assert_eq!(input.value, "https://a https://b c ");
        assert_eq!(input.cursor, input.value.chars().count());
    }

    #[test]
    fn word_and_line_deletion() {
        let mut input = TextInput::new("one two three");
        input.delete_word_back();
        assert_eq!(input.value, "one two ");
        input.delete_to_start();
        assert_eq!(input.value, "");
        assert_eq!(input.cursor, 0);

        let mut input = TextInput::new("abcdef");
        input.home();
        input.move_right();
        input.move_right();
        input.delete_to_end();
        assert_eq!(input.value, "ab");
        input.end();
        input.delete();
        assert_eq!(input.value, "ab");
    }
}
