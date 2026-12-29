//! QSO entry form rendering.

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
    Frame,
};

use crate::app::App;
use crate::form::Field;

/// Fixed display width for the callsign field.
const CALLSIGN_WIDTH: usize = 12;
/// Fixed display width for RST fields.
const RST_WIDTH: usize = 5;
/// Fixed display width for the frequency field.
const FREQ_WIDTH: usize = 12;
/// Fixed display width for the date field.
const DATE_WIDTH: usize = 10;
/// Fixed display width for the time field.
const TIME_WIDTH: usize = 8;

/// Render the QSO log entry form into `area`.
pub(super) fn render(app: &App, frame: &mut Frame, area: Rect) {
    let title = if app.editing_local_id.is_some() {
        " Edit QSO "
    } else {
        " New QSO "
    };
    let block = Block::bordered()
        .title(title)
        .title_top(Line::from(app.portable.label()).right_aligned())
        .title_bottom(app.portable.site_hint(app))
        .title_style(super::TITLE)
        .border_style(Style::default().fg(Color::Yellow));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 9 {
        return;
    }

    let layout = Layout::vertical([
        Constraint::Length(1), // callsign
        Constraint::Length(1), // band / mode
        Constraint::Length(1), // rst sent / rst rcvd
        Constraint::Length(1), // comment
        Constraint::Length(1), // notes
        Constraint::Length(1), // freq / date / time
        Constraint::Length(1), // QSO duration
        Constraint::Fill(1),   // padding
        Constraint::Length(1), // action hints
    ])
    .split(inner);

    let cs_area = layout.first().copied().unwrap_or(inner);
    let band_mode_area = layout.get(1).copied().unwrap_or(inner);
    let rst_area = layout.get(2).copied().unwrap_or(inner);
    let comment_area = layout.get(3).copied().unwrap_or(inner);
    let notes_area = layout.get(4).copied().unwrap_or(inner);
    let freq_area = layout.get(5).copied().unwrap_or(inner);
    let duration_area = layout.get(6).copied().unwrap_or(inner);
    let hints_area = layout.get(8).copied().unwrap_or(inner);

    let form = &app.form;
    let active = !app.search_focused
        && !app.qso_list_focused
        && matches!(app.view, crate::app::View::LogEntry);

    render_callsign_row(frame, cs_area, form, active);
    render_band_mode_row(frame, band_mode_area, form, active);
    render_rst_row(frame, rst_area, form, active);
    render_comment_row(frame, comment_area, form, active);
    render_notes_row(frame, notes_area, form, active);
    render_freq_row(frame, freq_area, form, active);
    render_duration_row(frame, duration_area, app);
    if active {
        render_hints_row(frame, hints_area, app.editing_local_id.is_some());
    }
}

/// Render the callsign row.
fn render_callsign_row(frame: &mut Frame, area: Rect, form: &crate::form::LogForm, active: bool) {
    let cs_focused = active && form.focused == Field::Callsign;
    let cs_selected = cs_focused && form.field_selected;
    let cs_val = field_value(
        &form.callsign,
        cs_focused,
        cs_selected,
        form.field_cursor,
        CALLSIGN_WIDTH,
    );
    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.extend(label_m("", 'C', "allsign "));
    spans.push(styled_field(cs_val, cs_focused, cs_selected));
    let focused = active && form.focused == Field::WorkedSites;
    let selected = focused && form.field_selected;
    spans.push(Span::raw("   Worked Ctrl+G "));
    let width = usize::from(area.width).saturating_sub(CALLSIGN_WIDTH + 26);
    spans.push(styled_field(
        field_value(
            &form.worked_sites,
            focused,
            selected,
            form.field_cursor,
            width,
        ),
        focused,
        selected,
    ));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Render the band / mode row.
fn render_band_mode_row(frame: &mut Frame, area: Rect, form: &crate::form::LogForm, active: bool) {
    let band_val = cycle_value(form.band_str(), active && form.focused == Field::Band);
    let mode_val = cycle_value(form.mode_str(), active && form.focused == Field::Mode);
    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.extend(label_m("", 'B', "and "));
    spans.push(styled_cycle(
        band_val,
        active && form.focused == Field::Band,
    ));
    spans.push(Span::raw("  "));
    spans.extend(label_m("", 'M', "ode "));
    spans.push(styled_cycle(
        mode_val,
        active && form.focused == Field::Mode,
    ));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Render the RST sent / RST received row.
fn render_rst_row(frame: &mut Frame, area: Rect, form: &crate::form::LogForm, active: bool) {
    let sent_focused = active && form.focused == Field::RstSent;
    let sent_selected = sent_focused && form.field_selected;
    let rcvd_focused = active && form.focused == Field::RstRcvd;
    let rcvd_selected = rcvd_focused && form.field_selected;
    let sent_val = field_value(
        &form.rst_sent,
        sent_focused,
        sent_selected,
        form.field_cursor,
        RST_WIDTH,
    );
    let rcvd_val = field_value(
        &form.rst_rcvd,
        rcvd_focused,
        rcvd_selected,
        form.field_cursor,
        RST_WIDTH,
    );
    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.extend(label_m("RST ", 'S', "nt "));
    spans.push(styled_field(sent_val, sent_focused, sent_selected));
    spans.push(Span::raw(" "));
    spans.extend(label_m("RST ", 'R', "cvd "));
    spans.push(styled_field(rcvd_val, rcvd_focused, rcvd_selected));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Render the comment row.
fn render_comment_row(frame: &mut Frame, area: Rect, form: &crate::form::LogForm, active: bool) {
    let label_len: usize = 9;
    let width = (area.width as usize).saturating_sub(label_len + 2).max(10);
    let focused = active && form.focused == Field::Comment;
    let selected = focused && form.field_selected;
    let val = field_value(&form.comment, focused, selected, form.field_cursor, width);
    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.extend(label_m("C", 'o', "mment  "));
    spans.push(styled_field(val, focused, selected));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Render the notes row.
fn render_notes_row(frame: &mut Frame, area: Rect, form: &crate::form::LogForm, active: bool) {
    let label_len: usize = 9;
    let width = (area.width as usize).saturating_sub(label_len + 2).max(10);
    let focused = active && form.focused == Field::Notes;
    let selected = focused && form.field_selected;
    let val = field_value(&form.notes, focused, selected, form.field_cursor, width);
    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.extend(label_m("", 'N', "otes    "));
    spans.push(styled_field(val, focused, selected));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Render the frequency / date / time row.
fn render_freq_row(frame: &mut Frame, area: Rect, form: &crate::form::LogForm, active: bool) {
    let freq_focused = active && form.focused == Field::FrequencyMhz;
    let freq_selected = freq_focused && form.field_selected;
    let date_focused = active && form.focused == Field::Date;
    let date_selected = date_focused && form.field_selected;
    let time_focused = active && form.focused == Field::Time;
    let time_selected = time_focused && form.field_selected;
    let freq_val = field_value(
        &form.frequency_mhz,
        freq_focused,
        freq_selected,
        form.field_cursor,
        FREQ_WIDTH,
    );
    let date_val = field_value(
        &form.date,
        date_focused,
        date_selected,
        form.field_cursor,
        DATE_WIDTH,
    );
    let time_val = field_value(
        &form.time,
        time_focused,
        time_selected,
        form.field_cursor,
        TIME_WIDTH,
    );
    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.extend(label_m("", 'F', "req MHz "));
    spans.push(styled_field(freq_val, freq_focused, freq_selected));
    spans.push(Span::raw("  "));
    spans.extend(label_m("", 'D', "ate "));
    spans.push(styled_field(date_val, date_focused, date_selected));
    spans.push(Span::raw("  "));
    spans.extend(label_m("", 'T', "ime "));
    spans.push(styled_field(time_val, time_focused, time_selected));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Render the live QSO duration row.
fn render_duration_row(frame: &mut Frame, area: Rect, app: &App) {
    let (label, style) = match app.qso_duration_str() {
        Some(d) => (d, Style::default().add_modifier(Modifier::BOLD)),
        None if app.form.callsign.is_empty() => ("---".to_string(), Style::default()),
        None => ("Press F7 to start timer".to_string(), Style::default()),
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::raw("QSO duration  "),
            Span::styled(label, style),
        ])),
        area,
    );
}

/// Render the action keyboard-hints row.
fn render_hints_row(frame: &mut Frame, area: Rect, editing: bool) {
    let cancel = if editing { "Cancel edit" } else { "Clear QSO" };
    let hints = [
        ("F7", "Timer"),
        ("Ctrl+A", "Select"),
        ("Ctrl+U", "Clear field"),
        ("Ctrl+L", "Lookup"),
        ("Esc", cancel),
    ];
    super::footer::render_hints(frame, area, &hints);
}

/// Keep shortcuts visible even when terminal colors are disabled.
fn label_m(before: &'static str, mnemonic: char, after: &'static str) -> [Span<'static>; 3] {
    let label_style = Style::default();
    [
        Span::styled(before, label_style),
        Span::styled(
            mnemonic.to_string(),
            label_style.add_modifier(Modifier::UNDERLINED),
        ),
        Span::styled(after, label_style),
    ]
}

/// Format a text field value with a fixed display width.
///
/// When `selected`, shows text padded to width without a cursor.
/// When focused (not selected), appends `|` cursor and scrolls right when long.
pub(crate) fn field_value(
    text: &str,
    focused: bool,
    selected: bool,
    cursor: usize,
    width: usize,
) -> String {
    if selected {
        let len = text.chars().count();
        if len >= width {
            text.chars().take(width).collect()
        } else {
            format!("{text:<width$}")
        }
    } else {
        let s = if focused {
            text_with_cursor(text, cursor)
        } else {
            text.to_string()
        };
        let len = s.chars().count();
        if len > width {
            let skip = if focused {
                cursor.saturating_add(1).saturating_sub(width)
            } else {
                len - width
            };
            s.chars().skip(skip).take(width).collect()
        } else {
            format!("{s:<width$}")
        }
    }
}

fn text_with_cursor(text: &str, cursor: usize) -> String {
    let cursor = cursor.min(text.chars().count());
    let mut value = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx == cursor {
            value.push('|');
        }
        value.push(ch);
    }
    if cursor == text.chars().count() {
        value.push('|');
    }
    value
}

/// Format a cycle selector value with arrow hints.
pub(super) fn cycle_value(text: &str, focused: bool) -> String {
    if focused {
        format!("< {text} >")
    } else {
        format!("  {text}  ")
    }
}

/// Styled span for a text-input field value.
pub(super) fn styled_field(text: String, focused: bool, selected: bool) -> Span<'static> {
    if selected {
        Span::styled(text, super::SELECTION)
    } else if focused {
        Span::styled(text, super::EMPHASIS)
    } else {
        Span::raw(text)
    }
}

pub(super) fn styled_cycle(text: String, focused: bool) -> Span<'static> {
    if focused {
        Span::styled(text, super::SELECTION)
    } else {
        Span::raw(text)
    }
}

#[cfg(test)]
mod tests {
    use super::{field_value, FREQ_WIDTH};

    #[test]
    fn frequency_field_width_preserves_precise_mhz_value() {
        let value = field_value("1296.123456", false, false, 0, FREQ_WIDTH);
        assert_eq!(value.trim_end(), "1296.123456");
    }
}
