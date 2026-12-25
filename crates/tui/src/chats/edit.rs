//! A text field with a cursor, on one line or on many.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edit {
    pub text: String,
    /// In characters.
    pub cursor: usize,
}

/// Whether this key starts a new line in a box where Enter sends.
pub fn is_new_line(key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Enter => key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT),
        // Ctrl-J is the line feed every terminal sends.
        KeyCode::Char('j') => key.modifiers.contains(KeyModifiers::CONTROL),
        _ => false,
    }
}

impl Edit {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.chars().count();
        Self { text, cursor }
    }

    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn byte(&self, at: usize) -> usize {
        self.text
            .char_indices()
            .nth(at)
            .map_or(self.text.len(), |(byte, _)| byte)
    }

    /// Puts text at the cursor. What a terminal must not be sent is left out.
    pub fn insert(&mut self, text: &str, lines: bool) {
        let clean: String = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .map(|ch| if ch == '\n' && !lines { ' ' } else { ch })
            .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
            .collect();
        let at = self.byte(self.cursor);
        self.text.insert_str(at, &clean);
        self.cursor += clean.chars().count();
    }

    /// The start and the end of the line the cursor is on, in characters.
    fn line(&self) -> (usize, usize) {
        let mut start = 0;
        for (i, ch) in self.text.chars().enumerate() {
            if ch == '\n' {
                if i >= self.cursor {
                    return (start, i);
                }
                start = i + 1;
            }
        }
        (start, self.len())
    }

    /// `true` when the key was for the field.
    pub fn key(&mut self, key: KeyEvent, lines: bool) -> bool {
        if lines && is_new_line(key) {
            self.insert("\n", true);
            return true;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('u') => {
                    self.text.clear();
                    self.cursor = 0;
                }
                KeyCode::Char('a') => self.cursor = self.line().0,
                KeyCode::Char('e') => self.cursor = self.line().1,
                _ => return false,
            }
            return true;
        }
        if key.modifiers.contains(KeyModifiers::ALT) {
            return false;
        }
        match key.code {
            KeyCode::Char(ch) if !ch.is_control() => {
                let at = self.byte(self.cursor);
                self.text.insert(at, ch);
                self.cursor += 1;
            }
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    let at = self.byte(self.cursor);
                    self.text.remove(at);
                }
            }
            KeyCode::Delete => {
                let at = self.byte(self.cursor);
                if at < self.text.len() {
                    self.text.remove(at);
                }
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.len()),
            KeyCode::Home => self.cursor = self.line().0,
            KeyCode::End => self.cursor = self.line().1,
            KeyCode::Up if lines => {
                let (start, _) = self.line();
                let column = self.cursor - start;
                if start == 0 {
                    self.cursor = 0;
                } else {
                    self.cursor = start - 1;
                    let (start, end) = self.line();
                    self.cursor = (start + column).min(end);
                }
            }
            KeyCode::Down if lines => {
                let (start, end) = self.line();
                let column = self.cursor - start;
                if end == self.len() {
                    self.cursor = end;
                } else {
                    self.cursor = end + 1;
                    let (start, end) = self.line();
                    self.cursor = (start + column).min(end);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(edit: &mut Edit, code: KeyCode) {
        edit.key(KeyEvent::new(code, KeyModifiers::NONE), true);
    }

    #[test]
    fn it_edits_in_the_middle_of_wide_characters_and_between_lines() {
        let mut edit = Edit::new("漢字é");
        press(&mut edit, KeyCode::Left);
        press(&mut edit, KeyCode::Backspace);
        assert_eq!((edit.text.as_str(), edit.cursor), ("漢é", 1));
        press(&mut edit, KeyCode::Delete);
        assert_eq!(edit.text, "漢");
        edit.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT), true);
        edit.insert("two\r\nthree\u{1b}[31m", true);
        assert_eq!(edit.text, "漢\ntwo\nthree[31m");
        press(&mut edit, KeyCode::Up);
        press(&mut edit, KeyCode::Up);
        assert_eq!(edit.cursor, 1);
        press(&mut edit, KeyCode::Down);
        press(&mut edit, KeyCode::Char('x'));
        assert_eq!(edit.text, "漢\ntxwo\nthree[31m");
        press(&mut edit, KeyCode::End);
        press(&mut edit, KeyCode::Char('!'));
        assert!(edit.text.contains("txwo!\n"));
    }

    #[test]
    fn one_line_takes_no_line_break() {
        let mut edit = Edit::default();
        edit.insert("a\nb", false);
        assert_eq!(edit.text, "a b");
        assert!(!edit.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), false));
    }
}
