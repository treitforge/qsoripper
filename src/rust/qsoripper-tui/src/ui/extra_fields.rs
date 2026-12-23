//! Structured extra field editor.

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
    Frame,
};

use crate::extra_fields::{Column, ExtraFieldsEditor};

#[expect(
    clippy::too_many_lines,
    reason = "the editor layout is a single cohesive view"
)]
pub(super) fn render(frame: &mut Frame, area: Rect, editor: &ExtraFieldsEditor) {
    let popup = Rect {
        x: area.x.saturating_add(1),
        y: area.y.saturating_add(1),
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(2),
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Extra fields ");
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let [instructions, list, key_area, value_rect, errors] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(5),
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(inner);
    frame.render_widget(Paragraph::new("Ctrl+N Add  Ctrl+D Remove  Up/Down Select  Tab Key/Value\nCtrl+S Apply  Esc Cancel  Enter adds a value line"), instructions);

    let selected = editor.selected;
    let list_height = usize::from(list.height.saturating_sub(2));
    let start = selected.saturating_add(1).saturating_sub(list_height);
    let lines = editor
        .rows
        .iter()
        .enumerate()
        .skip(start)
        .take(list_height)
        .map(|(index, row)| {
            let preview = row.value.replace('\r', "\\r").replace('\n', "\\n");
            let style = if index == selected {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Line::from(Span::styled(
                format!(
                    "{} {} = {}",
                    if index == selected { ">" } else { " " },
                    row.key,
                    preview
                ),
                style,
            ))
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" Fields ")),
        list,
    );

    let row = editor.rows.get(selected);
    let key = row.map_or("", |row| row.key.as_str());
    let value = row.map_or("", |row| row.value.as_str());
    let active = Style::default().fg(Color::Cyan);
    let normal = Style::default().fg(Color::DarkGray);
    let key_inner = Block::bordered().inner(key_area);
    let key_prefix = key.chars().take(editor.cursor).collect::<String>();
    let key_column = Line::raw(key_prefix).width();
    let key_scroll = key_column
        .saturating_add(1)
        .saturating_sub(usize::from(key_inner.width));
    frame.render_widget(
        Paragraph::new(key)
            .scroll((0, u16::try_from(key_scroll).unwrap_or(u16::MAX)))
            .block(Block::bordered().title(" Key ").border_style(
                if editor.column == Column::Key {
                    active
                } else {
                    normal
                },
            )),
        key_area,
    );

    let value_area =
        Block::bordered()
            .title(" Value ")
            .border_style(if editor.column == Column::Value {
                active
            } else {
                normal
            });
    let value_inner = value_area.inner(value_rect);
    let prefix = value.chars().take(editor.cursor).collect::<String>();
    let cursor_line = prefix.chars().filter(|ch| *ch == '\n').count();
    let cursor_column = Line::raw(prefix.rsplit('\n').next().unwrap_or("")).width();
    let visible_height = usize::from(value_inner.height.max(1));
    let scroll = cursor_line.saturating_add(1).saturating_sub(visible_height);
    let horizontal = cursor_column
        .saturating_add(1)
        .saturating_sub(usize::from(value_inner.width));
    frame.render_widget(
        Paragraph::new(value).block(value_area).scroll((
            u16::try_from(scroll).unwrap_or(u16::MAX),
            u16::try_from(horizontal).unwrap_or(u16::MAX),
        )),
        value_rect,
    );
    if row.is_some() {
        let (x, y, width, height) = if editor.column == Column::Key {
            (key_inner.x, key_inner.y, key_inner.width, key_inner.height)
        } else {
            (
                value_inner.x,
                value_inner.y,
                value_inner.width,
                value_inner.height,
            )
        };
        let (column, line) = if editor.column == Column::Key {
            (key_column.saturating_sub(key_scroll), 0)
        } else {
            (
                cursor_column.saturating_sub(horizontal),
                cursor_line.saturating_sub(scroll),
            )
        };
        if width > 0 && height > 0 {
            let column = u16::try_from(column).unwrap_or(u16::MAX).min(width - 1);
            let line = u16::try_from(line).unwrap_or(u16::MAX).min(height - 1);
            frame.set_cursor_position((x + column, y + line));
        }
    }
    if let Some(error) = &editor.error {
        frame.render_widget(
            Paragraph::new(error.as_str()).style(Style::default().fg(Color::Red)),
            errors,
        );
    }
}
