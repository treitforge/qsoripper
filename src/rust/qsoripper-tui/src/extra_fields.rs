//! Structured editor for extra QSO fields.

use std::collections::{HashMap, HashSet};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExtraFieldRow {
    pub(crate) key: String,
    pub(crate) value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Key,
    Value,
}

pub(crate) enum EditorAction {
    Continue,
    Cancel,
    Save(Vec<ExtraFieldRow>),
}

pub(crate) struct ExtraFieldsEditor {
    pub(crate) rows: Vec<ExtraFieldRow>,
    pub(crate) selected: usize,
    pub(crate) column: Column,
    pub(crate) cursor: usize,
    pub(crate) error: Option<String>,
    original: HashMap<String, String>,
}

impl ExtraFieldsEditor {
    pub(crate) fn new(fields: &HashMap<String, String>) -> Self {
        let mut rows = fields
            .iter()
            .map(|(key, value)| ExtraFieldRow {
                key: key.clone(),
                value: value.clone(),
            })
            .collect::<Vec<_>>();
        rows.sort_by(|left, right| left.key.cmp(&right.key));
        let cursor = rows.first().map_or(0, |row| row.key.chars().count());
        Self {
            rows,
            selected: 0,
            column: Column::Key,
            cursor,
            error: None,
            original: fields.clone(),
        }
    }

    fn selected_text(&self) -> Option<&str> {
        self.rows.get(self.selected).map(|row| match self.column {
            Column::Key => row.key.as_str(),
            Column::Value => row.value.as_str(),
        })
    }

    fn selected_text_mut(&mut self) -> Option<&mut String> {
        self.rows
            .get_mut(self.selected)
            .map(|row| match self.column {
                Column::Key => &mut row.key,
                Column::Value => &mut row.value,
            })
    }

    fn cursor_to_end(&mut self) {
        self.cursor = self.selected_text().map_or(0, |text| text.chars().count());
    }

    fn change_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.rows.len() - 1);
        self.cursor_to_end();
    }

    fn insert(&mut self, ch: char) {
        let cursor = self.cursor;
        if let Some(text) = self.selected_text_mut() {
            let index = char_to_byte(text, cursor);
            text.insert(index, ch);
            self.cursor += 1;
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> EditorAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return EditorAction::Cancel,
            KeyCode::Char('s' | 'S') if ctrl => match rows_to_map(&self.rows, Some(&self.original))
            {
                Ok(_) => return EditorAction::Save(self.rows.clone()),
                Err(error) => self.error = Some(error),
            },
            KeyCode::Char('n' | 'N') if ctrl => {
                self.rows.push(ExtraFieldRow {
                    key: String::new(),
                    value: String::new(),
                });
                self.selected = self.rows.len() - 1;
                self.column = Column::Key;
                self.cursor = 0;
                self.error = None;
            }
            KeyCode::Char('d' | 'D') if ctrl => {
                if !self.rows.is_empty() {
                    self.rows.remove(self.selected);
                    self.selected = self.selected.min(self.rows.len().saturating_sub(1));
                    self.cursor_to_end();
                    self.error = None;
                }
            }
            KeyCode::Up => self.change_selection(-1),
            KeyCode::Down => self.change_selection(1),
            KeyCode::Tab | KeyCode::BackTab => {
                self.column = if self.column == Column::Key {
                    Column::Value
                } else {
                    Column::Key
                };
                self.cursor_to_end();
            }
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor_to_end(),
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => {
                let len = self.selected_text().map_or(0, |text| text.chars().count());
                self.cursor = (self.cursor + 1).min(len);
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let cursor = self.cursor;
                if let Some(text) = self.selected_text_mut() {
                    let index = char_to_byte(text, cursor - 1);
                    text.remove(index);
                    self.cursor -= 1;
                }
            }
            KeyCode::Delete => {
                let cursor = self.cursor;
                if let Some(text) = self.selected_text_mut() {
                    let index = char_to_byte(text, cursor);
                    if index < text.len() {
                        text.remove(index);
                    }
                }
            }
            KeyCode::Enter if self.column == Column::Value => self.insert('\n'),
            KeyCode::Char(ch)
                if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) && !ch.is_control() =>
            {
                self.insert(ch);
            }
            _ => {}
        }
        EditorAction::Continue
    }
}

fn char_to_byte(text: &str, cursor: usize) -> usize {
    text.char_indices()
        .nth(cursor)
        .map_or(text.len(), |(index, _)| index)
}

pub(crate) fn rows_to_map(
    rows: &[ExtraFieldRow],
    _original: Option<&HashMap<String, String>>,
) -> Result<HashMap<String, String>, String> {
    let mut seen = HashSet::new();
    for row in rows {
        if !seen.insert(&row.key) {
            return Err(format!("Duplicate key: {}", row.key));
        }
    }
    Ok(rows
        .iter()
        .map(|row| (row.key.clone(), row.value.clone()))
        .collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
    fn control(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    #[test]
    fn structured_rows_preserve_multiline_equals_whitespace_and_unicode() {
        let fields = HashMap::from([
            (
                "APP_A".to_string(),
                "  hello\nOTHER=value\r\n雪  ".to_string(),
            ),
            ("APP_B".to_string(), String::new()),
        ]);
        let mut editor = ExtraFieldsEditor::new(&fields);
        editor.handle_key(control('n'));
        for ch in "APP_C".chars() {
            editor.handle_key(key(KeyCode::Char(ch)));
        }
        editor.handle_key(key(KeyCode::Tab));
        for ch in "new".chars() {
            editor.handle_key(key(KeyCode::Char(ch)));
        }
        editor.handle_key(key(KeyCode::Enter));
        editor.handle_key(key(KeyCode::Char('=')));
        let EditorAction::Save(rows) = editor.handle_key(control('s')) else {
            panic!("save should succeed");
        };
        let result = rows_to_map(&rows, Some(&fields)).unwrap();
        assert_eq!(result["APP_A"], "  hello\nOTHER=value\r\n雪  ");
        assert_eq!(result["APP_B"], "");
        assert_eq!(result["APP_C"], "new\n=");
    }

    #[test]
    fn duplicate_keys_are_rejected_without_losing_rows() {
        let mut editor = ExtraFieldsEditor::new(&HashMap::from([("APP".into(), "one".into())]));
        editor.handle_key(control('n'));
        for ch in "APP".chars() {
            editor.handle_key(key(KeyCode::Char(ch)));
        }
        assert!(matches!(
            editor.handle_key(control('s')),
            EditorAction::Continue
        ));
        assert_eq!(editor.rows.len(), 2);
        assert!(editor.error.as_deref().unwrap().contains("Duplicate"));
    }

    #[test]
    fn unchanged_legacy_keys_remain_valid_and_rows_can_be_removed() {
        let original = HashMap::from([("legacy key".into(), " old ".into())]);
        let mut editor = ExtraFieldsEditor::new(&original);
        assert!(matches!(
            editor.handle_key(control('s')),
            EditorAction::Save(_)
        ));
        editor.handle_key(control('d'));
        let EditorAction::Save(rows) = editor.handle_key(control('s')) else {
            panic!("remove should save");
        };
        assert!(rows.is_empty());
    }

    #[test]
    fn editing_one_value_preserves_arbitrary_and_case_distinct_keys() {
        let original = HashMap::from([
            ("legacy key".into(), "first".into()),
            ("A=B".into(), "second".into()),
            ("KEY".into(), "upper".into()),
            ("key".into(), "lower".into()),
        ]);
        let mut editor = ExtraFieldsEditor::new(&original);
        editor
            .rows
            .iter_mut()
            .find(|row| row.key == "KEY")
            .unwrap()
            .value = "changed".into();
        let result = rows_to_map(&editor.rows, Some(&original)).unwrap();
        assert_eq!(result["legacy key"], "first");
        assert_eq!(result["A=B"], "second");
        assert_eq!(result["KEY"], "changed");
        assert_eq!(result["key"], "lower");
    }

    #[test]
    fn unicode_cursor_and_cancel_do_not_damage_values() {
        let original = HashMap::from([("A".into(), "雪é".into())]);
        let mut editor = ExtraFieldsEditor::new(&original);
        editor.handle_key(key(KeyCode::Tab));
        editor.handle_key(key(KeyCode::Left));
        editor.handle_key(key(KeyCode::Backspace));
        assert_eq!(editor.rows[0].value, "é");
        assert!(matches!(
            editor.handle_key(key(KeyCode::Esc)),
            EditorAction::Cancel
        ));
        assert_eq!(original["A"], "雪é");
    }
}
