//! Read-only trash and confirmed restore, independent of the active log and its draft.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use qsoripper_core::{proto::qsoripper::domain::QsoRecord, utc};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    widgets::{Block, Paragraph, Row as TableRow, Table, TableState},
    Frame,
};
use tokio::{sync::mpsc::UnboundedSender, time::timeout};
use tonic::transport::Channel;

use crate::{events::AppEvent, grpc};

pub(crate) struct Row {
    id: String,
    callsign: String,
    band: String,
    mode: String,
    contact: String,
    deleted: String,
    pending: bool,
}

impl Row {
    pub(crate) fn from_record(qso: QsoRecord) -> Self {
        let deleted = qso
            .deleted_at
            .as_ref()
            .and_then(utc::from_timestamp)
            .map_or_else(|| "-".into(), utc::format_datetime);
        let pending = qso.pending_remote_delete;
        let row = grpc::recent_qso_from_record(qso);
        Self {
            id: row.local_id,
            callsign: row.callsign,
            band: row.band,
            mode: row.mode,
            contact: format!("{} {}", row.date, row.utc),
            deleted,
            pending,
        }
    }
}

#[derive(Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Unknown,
    Loading,
    Ready,
    Confirm,
    Restoring,
    ConfirmPurge,
    Purging,
    Unavailable,
}

#[derive(Default)]
pub(crate) struct Trash {
    pub(crate) open: bool,
    phase: Phase,
    generation: u64,
    rows: Vec<Row>,
    pending: usize,
    selected: usize,
    message: String,
}

pub(crate) fn toggle(key: KeyEvent) -> bool {
    key.modifiers == KeyModifiers::CONTROL && matches!(key.code, KeyCode::Char('t' | 'T'))
}

impl Trash {
    pub(crate) fn indicator(&self) -> String {
        match self.phase {
            Phase::Unknown | Phase::Loading if self.rows.is_empty() => " Ctrl+T Trash ".into(),
            Phase::Unavailable => " Ctrl+T Trash unavailable ".into(),
            _ => format!(
                " Ctrl+T Trash {} / {} QRZ pending ",
                self.rows.len(),
                self.pending
            ),
        }
    }

    pub(crate) fn refresh(&mut self, tx: &UnboundedSender<AppEvent>, channel: &Channel) {
        if matches!(
            self.phase,
            Phase::Confirm | Phase::Restoring | Phase::ConfirmPurge | Phase::Purging
        ) {
            return;
        }
        self.phase = Phase::Loading;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let tx = tx.clone();
        let channel = channel.clone();
        tokio::spawn(async move {
            let rows = timeout(Duration::from_secs(20), grpc::list_deleted_qsos(channel))
                .await
                .ok()
                .and_then(Result::ok);
            let _ = tx.send(AppEvent::TrashListed(generation, rows));
        });
    }

    pub(crate) fn listed(&mut self, generation: u64, rows: Option<Vec<Row>>) {
        if generation != self.generation || self.phase != Phase::Loading {
            return;
        }
        let Some(mut rows) = rows else {
            self.rows.clear();
            self.phase = Phase::Unavailable;
            return;
        };
        rows.retain(|row| !row.id.trim().is_empty());
        rows.sort_by(|a, b| b.deleted.cmp(&a.deleted));
        let selected = self
            .rows
            .get(self.selected)
            .and_then(|old| rows.iter().position(|row| row.id == old.id));
        self.selected = selected.unwrap_or_else(|| self.selected.min(rows.len().saturating_sub(1)));
        self.pending = rows.iter().filter(|q| q.pending).count();
        self.rows = rows;
        self.phase = Phase::Ready;
    }

    pub(crate) fn restored(&mut self, success: bool) {
        self.phase = Phase::Ready;
        self.message = if success {
            "QSO restored to the active log.".into()
        } else {
            "Restore unconfirmed. Check the active log and trash before retrying.".into()
        };
    }

    pub(crate) fn purged(&mut self, count: Option<u32>) {
        self.phase = Phase::Ready;
        self.message = count.map_or_else(
            || "Purge unconfirmed. Check trash before retrying.".into(),
            |count| match count {
                1 => "Purged 1 QSO.".into(),
                _ => format!("Purged {count} QSOs."),
            },
        );
    }

    fn purge_ids(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|row| !row.pending && !row.id.trim().is_empty())
            .map(|row| row.id.clone())
            .collect()
    }

    fn confirm_purge(&mut self, key: KeyEvent, tx: &UnboundedSender<AppEvent>, channel: &Channel) {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'N')) {
            self.phase = Phase::Ready;
        } else if matches!(key.code, KeyCode::Char('y' | 'Y'))
            && !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
        {
            self.phase = Phase::Purging;
            let ids = self.purge_ids();
            let tx = tx.clone();
            let channel = channel.clone();
            tokio::spawn(async move {
                let count = timeout(
                    Duration::from_secs(16),
                    grpc::purge_deleted_qsos(channel, ids),
                )
                .await
                .ok()
                .and_then(Result::ok);
                let _ = tx.send(AppEvent::PurgeFinished(count));
            });
        }
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        tx: &UnboundedSender<AppEvent>,
        channel: &Channel,
    ) {
        if matches!(self.phase, Phase::Restoring | Phase::Purging) {
            return;
        }
        if self.phase == Phase::ConfirmPurge {
            self.confirm_purge(key, tx, channel);
            return;
        }
        if self.phase == Phase::Confirm {
            if matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'N')) {
                self.phase = Phase::Ready;
            } else if matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter)
                && !key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
            {
                if let Some(row) = self.rows.get(self.selected) {
                    self.phase = Phase::Restoring;
                    let id = row.id.clone();
                    let tx = tx.clone();
                    let channel = channel.clone();
                    tokio::spawn(async move {
                        let success = matches!(
                            timeout(Duration::from_secs(16), grpc::restore_qso(channel, id)).await,
                            Ok(Ok(()))
                        );
                        let _ = tx.send(AppEvent::RestoreFinished(success));
                    });
                }
            }
            return;
        }

        if toggle(key) || key.code == KeyCode::Esc {
            self.open = false;
            self.message.clear();
            return;
        }
        if key.code == KeyCode::F(5) && self.phase != Phase::Loading {
            self.message.clear();
            self.refresh(tx, channel);
            return;
        }
        if self.phase != Phase::Ready || self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected = (self.selected + 1).min(last),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(10),
            KeyCode::PageDown => self.selected = (self.selected + 10).min(last),
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = last,
            KeyCode::Char('p' | 'P')
                if !key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL) =>
            {
                if self.rows.len() == self.pending {
                    self.message = "No eligible QSOs. Pending QRZ deletes stay in trash.".into();
                    return;
                }
                self.phase = Phase::ConfirmPurge;
            }
            KeyCode::Char('r' | 'R')
                if !key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL) =>
            {
                self.phase = Phase::Confirm;
            }
            _ => return,
        }
        self.message.clear();
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect) {
        let [table_area, status, keys] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(2),
            Constraint::Length(1),
        ])
        .areas(area);
        let visible = usize::from(table_area.height.saturating_sub(3));
        let start = self.selected.saturating_sub(visible.saturating_sub(1));
        let rows = self.rows.iter().skip(start).take(visible).map(|row| {
            TableRow::new([
                row.callsign.as_str(),
                &row.band,
                &row.mode,
                &row.contact,
                &row.deleted,
                if row.pending { "Pending" } else { "-" },
            ])
        });
        let table = Table::new(
            rows,
            [
                Constraint::Fill(1),
                Constraint::Length(5),
                Constraint::Length(6),
                Constraint::Length(16),
                Constraint::Length(19),
                Constraint::Length(10),
            ],
        )
        .header(
            TableRow::new([
                "Callsign",
                "Band",
                "Mode",
                "Contact UTC",
                "Deleted UTC",
                "QRZ delete",
            ])
            .style(Style::default().add_modifier(Modifier::BOLD)),
        )
        .block(Block::bordered().title(self.indicator()))
        .highlight_symbol("> ")
        .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
        let mut state = TableState::default().with_selected(Some(self.selected - start));
        frame.render_stateful_widget(table, table_area, &mut state);

        let subject = self
            .rows
            .get(self.selected)
            .map_or("", |row| row.callsign.as_str());
        let prompt = match self.phase {
            Phase::Unknown | Phase::Loading => "Loading trash...".into(),
            Phase::Unavailable => "Cannot load trash. Press F5 to retry.".into(),
            Phase::Restoring => format!("Restoring {subject}..."),
            Phase::ConfirmPurge => {
                let count = self.rows.len().saturating_sub(self.pending);
                let records = if count == 1 { "QSO" } else { "QSOs" };
                format!(
                    "Permanently purge {count} {records}? You cannot undo this.\nExcluded: {} pending QRZ.",
                    self.pending
                )
            }
            Phase::Purging => "Purging reviewed QSOs...".into(),
            Phase::Confirm => format!(
                "Restore {subject} to the active log?\nThis cancels any pending QRZ delete."
            ),
            Phase::Ready if !self.message.is_empty() => self.message.clone(),
            Phase::Ready if self.rows.is_empty() => "Trash is empty.".into(),
            Phase::Ready => {
                format!("Selected: {subject}\nRestore before sync to cancel a pending QRZ delete.")
            }
        };
        let hint = match self.phase {
            Phase::Confirm => "Y / Enter Confirm restore    N / Esc Cancel",
            Phase::ConfirmPurge => "Y Purge    N / Esc Cancel",
            Phase::Restoring | Phase::Purging => "Waiting for the engine",
            Phase::Ready if !self.rows.is_empty() => {
                "Up/Down Select    R Restore    P Purge    F5 Refresh    Esc Close"
            }
            Phase::Loading => "Esc Close",
            _ => "F5 Refresh    Esc Close",
        };
        frame.render_widget(Paragraph::new(prompt), status);
        frame.render_widget(
            Paragraph::new(hint).style(Style::default().add_modifier(Modifier::BOLD)),
            keys,
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    fn row(id: &str, seconds: i64, pending: bool) -> Row {
        Row::from_record(QsoRecord {
            local_id: id.into(),
            worked_callsign: id.into(),
            deleted_at: Some(prost_types::Timestamp { seconds, nanos: 0 }),
            pending_remote_delete: pending,
            ..Default::default()
        })
    }

    fn screen(trash: &Trash, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| trash.render(frame, frame.area()))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect()
    }

    #[tokio::test]
    async fn purge_requires_y_and_never_includes_pending_rows() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:0").unwrap();
        let mut trash = Trash {
            open: true,
            phase: Phase::Loading,
            ..Default::default()
        };
        trash.listed(
            0,
            Some(vec![
                row("W1AW", 1, false),
                row("K1ABC", 2, true),
                row(" ", 3, false),
            ]),
        );
        let press = |trash: &mut Trash, code| {
            trash.handle_key(KeyEvent::new(code, KeyModifiers::NONE), &tx, &channel);
        };
        for cancel in [KeyCode::Esc, KeyCode::Char('n')] {
            press(&mut trash, KeyCode::Char('p'));
            let prompt = screen(&trash, 80, 24);
            assert!(prompt.contains("Permanently purge 1 QSO?"));
            assert!(prompt.contains("1 pending QRZ"));
            press(&mut trash, KeyCode::Enter);
            trash.handle_key(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL),
                &tx,
                &channel,
            );
            trash.refresh(&tx, &channel);
            assert!(screen(&trash, 120, 36).contains("Y Purge"));
            press(&mut trash, cancel);
            assert!(trash.open);
            assert!(trash.phase == Phase::Ready);
            assert!(rx.try_recv().is_err());
        }
        assert_eq!(trash.purge_ids(), ["W1AW"]);
        press(&mut trash, KeyCode::Char('P'));
        press(&mut trash, KeyCode::Char('y'));
        press(&mut trash, KeyCode::Char('y'));
        press(&mut trash, KeyCode::Esc);
        assert!(trash.phase == Phase::Purging);
        assert!(trash.open);
        let result = timeout(Duration::from_secs(2), rx.recv()).await.unwrap();
        assert!(matches!(result, Some(AppEvent::PurgeFinished(None))));
        assert!(rx.try_recv().is_err());
        trash.purged(None);
        assert!(screen(&trash, 80, 24).contains("Purge unconfirmed"));
        trash.purged(Some(1));
        assert!(screen(&trash, 80, 24).contains("Purged 1"));
        trash.rows.retain(|row| row.pending);
        press(&mut trash, KeyCode::Char('p'));
        assert!(trash.phase == Phase::Ready);
        assert!(screen(&trash, 80, 24).contains("No eligible"));
        assert!(grpc::purge_deleted_qsos(channel, vec![]).await.is_err());
    }

    #[tokio::test]
    async fn pending_rows_restore_only_after_an_explicit_confirmation() {
        let mut trash = Trash {
            open: true,
            phase: Phase::Loading,
            ..Default::default()
        };
        trash.listed(
            0,
            Some(vec![row("W1AW", 1, false), row("K1ABC/P", 70, true)]),
        );
        assert!(trash.indicator().contains("Trash 2 / 1 QRZ pending"));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let channel = grpc::create_channel("http://127.0.0.1:0").unwrap();
        let key = |trash: &mut Trash, code| {
            trash.handle_key(KeyEvent::new(code, KeyModifiers::NONE), &tx, &channel);
        };
        for (width, height) in [(80, 24), (120, 36)] {
            let text = screen(&trash, width, height);
            for label in [
                "Deleted UTC",
                "1970-01-01 00:01:10",
                "QRZ delete",
                "Pending",
                "K1ABC/P",
                "R Restore",
            ] {
                assert!(text.contains(label), "{label}: {text}");
            }
            key(&mut trash, KeyCode::Char('r'));
            key(&mut trash, KeyCode::Down);
            key(&mut trash, KeyCode::F(5));
            assert!(screen(&trash, width, height).contains("Restore K1ABC/P"));
            key(&mut trash, KeyCode::Esc);
            assert!(trash.open);
            assert!(rx.try_recv().is_err());
        }
        for code in [
            KeyCode::Down,
            KeyCode::Char('R'),
            KeyCode::Char('y'),
            KeyCode::Enter,
            KeyCode::Esc,
        ] {
            key(&mut trash, code);
        }
        assert!(trash.phase == Phase::Restoring);
        assert!(trash.open);
        let event = timeout(Duration::from_secs(3), rx.recv()).await.unwrap();
        assert!(matches!(event, Some(AppEvent::RestoreFinished(false))));
        assert!(rx.try_recv().is_err());
        trash.restored(false);
        assert!(screen(&trash, 80, 24).contains("Restore unconfirmed"));
        key(&mut trash, KeyCode::Esc);
        assert!(!trash.open);
    }

    #[test]
    fn trash_refresh_ignores_old_replies_and_tracks_the_selection_by_id() {
        let mut trash = Trash {
            phase: Phase::Loading,
            generation: 2,
            ..Default::default()
        };
        trash.listed(1, None);
        assert!(trash.phase == Phase::Loading);
        trash.listed(2, Some(vec![row("W1AW", 5, false)]));
        trash.phase = Phase::Loading;
        trash.listed(2, Some(vec![row("W1AW", 5, false), row("W1XYZ", 10, true)]));
        assert_eq!(trash.selected, 1);
        trash.phase = Phase::Loading;
        trash.listed(2, None);
        assert!(trash.rows.is_empty());
        assert!(trash.indicator().contains("unavailable"));
        assert!(screen(&trash, 80, 24).contains("Press F5"));
    }
}
