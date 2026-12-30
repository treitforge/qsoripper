use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use qsoripper_core::proto::qsoripper::{
    domain::ActivationStatus,
    services::{
        ResumeActivationRequest, SetQsoActivationRequest, StartActivationRequest,
        StopActivationRequest,
    },
};

use crate::{app::App, search_byte_index};

use super::{
    focus_worked, local,
    panel::{Focus, Panel},
    refs::Sites,
    rpc::{Job, Remote, PAGE},
};

pub(crate) fn handle(app: &mut App, key: KeyEvent, remote: Remote<'_>) {
    if let Some(mut spots) = app.portable.spots.take() {
        if !spots.handle(app, key, remote) {
            app.portable.spots = Some(spots);
        }
        return;
    }
    if app.portable.panel.is_none()
        && key.modifiers == KeyModifiers::CONTROL
        && matches!(key.code, KeyCode::Char('o' | 'O'))
    {
        app.portable.spots = Some(super::spots::Spots::open(remote));
        return;
    }
    let Some(mut panel) = app.portable.panel.take() else {
        if app.pending_save.is_some() || app.pending_create.is_some() {
            app.set_error("Wait for the current QSO save before changing visits");
        } else {
            let linked = app
                .editing_source_record
                .as_ref()
                .and_then(|qso| qso.activation_session_id.clone());
            app.portable.open(linked, remote);
        }
        return;
    };
    match panel.handle(app, key, remote) {
        Ok(true) => return,
        Ok(false) => {}
        Err(e) => panel.message = e.into(),
    }
    app.portable.panel = Some(panel);
}

impl Panel {
    fn handle(
        &mut self,
        app: &mut App,
        key: KeyEvent,
        remote: Remote<'_>,
    ) -> Result<bool, &'static str> {
        if self.action != 0 {
            return Err("Waiting for the engine...");
        }
        if self.focus == Focus::Export {
            match key.code {
                KeyCode::Esc => {
                    self.set_focus(Focus::Visits);
                    self.message.clear();
                }
                KeyCode::Enter => self.accept(app, remote)?,
                _ => self.edit(key),
            }
            return Ok(false);
        }
        if self.confirm.is_some() {
            self.confirm_link(key, remote);
            return Ok(false);
        }
        let ctrl = key.modifiers == KeyModifiers::CONTROL;
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Esc => return Ok(true),
            KeyCode::F(2) => {
                self.summit = !self.summit;
                std::mem::swap(&mut self.refs, &mut self.other_refs);
                self.clear_results();
                self.set_focus(Focus::Local);
                self.catalog(remote, false);
            }
            KeyCode::F(4) => self.catalog(remote, true),
            KeyCode::F(5) => {
                app.portable.check(remote, true);
                self.load(remote, self.offset, self.selected_id());
                self.message = "Checking visits...".into();
            }
            KeyCode::F(6) => self.start(app, remote)?,
            KeyCode::F(7) => {
                let active = app
                    .portable
                    .state
                    .session
                    .as_ref()
                    .ok_or("No active visit.")?;
                self.submit(
                    remote,
                    Job::Stop(StopActivationRequest {
                        session_id: active.session_id.clone(),
                        expected_revision: active.revision,
                    }),
                );
            }
            KeyCode::F(8) => {
                ensure_idle(app)?;
                let session = self
                    .session()
                    .filter(|s| s.status() == ActivationStatus::Closed)
                    .ok_or("Select a stopped visit.")?;
                self.submit(
                    remote,
                    Job::Resume(ResumeActivationRequest {
                        session_id: session.session_id.clone(),
                        expected_revision: session.revision,
                    }),
                );
            }
            KeyCode::F(9) => self.prepare(app, false)?,
            KeyCode::F(10) => self.prepare(app, true)?,
            KeyCode::Char('f' | 'F') if ctrl => self.set_focus(Focus::Query),
            KeyCode::Char('l' | 'L') if ctrl => self.set_focus(Focus::Local),
            KeyCode::F(3) => self.set_focus(Focus::Visits),
            KeyCode::Char('e' | 'E') if ctrl => self.begin_export()?,
            KeyCode::Char('g' | 'G') if ctrl => {
                app.form.worked_sites = Sites::append(&app.form.worked_sites, self.site()?)?;
                focus_worked(app);
                return Ok(true);
            }
            KeyCode::Tab => self.tab(shift),
            KeyCode::BackTab => self.tab(true),
            KeyCode::Enter if ctrl => self.start(app, remote)?,
            KeyCode::Enter => self.accept(app, remote)?,
            KeyCode::Up | KeyCode::Down => self.navigate(key.code == KeyCode::Up, remote),
            KeyCode::PageUp if self.offset > 0 => {
                self.load(remote, self.offset.saturating_sub(PAGE), None);
            }
            KeyCode::PageDown => {
                if let Some(offset) = self.next_page {
                    self.load(remote, offset, None);
                }
            }
            _ => self.edit(key),
        }
        Ok(false)
    }

    fn confirm_link(&mut self, key: KeyEvent, remote: Remote<'_>) {
        match key.code {
            KeyCode::Char('y' | 'Y')
                if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
            {
                if let Some(request) = self.confirm.take() {
                    self.submit(remote, Job::Link(request));
                }
            }
            KeyCode::Esc | KeyCode::Char('n' | 'N') => {
                self.confirm = None;
                self.message = "Contact unchanged.".into();
            }
            _ => {}
        }
    }

    fn site(&self) -> Result<&str, &'static str> {
        self.sites
            .get(self.site_index)
            .map(|s| s.reference.as_str())
            .ok_or("Search for a site first with Ctrl+F.")
    }

    fn submit(&mut self, remote: Remote<'_>, job: Job) {
        self.action = remote.send(job);
        self.message = "Waiting for the engine...".into();
    }

    fn begin_export(&mut self) -> Result<(), &'static str> {
        let id = self.selected_id().ok_or("Select a visit first.")?;
        self.output = format!("activation-{id}.adi");
        self.set_focus(Focus::Export);
        self.message = "Enter a new file path. Enter saves ADIF. Esc cancels.".into();
        Ok(())
    }

    fn accept(&mut self, app: &mut App, remote: Remote<'_>) -> Result<(), &'static str> {
        match self.focus {
            Focus::Local | Focus::Notes => self.start(app, remote)?,
            Focus::Query => self.search(remote),
            Focus::Matches => {
                self.refs = if self.summit {
                    Sites::select_summit(&self.refs, self.site()?)
                } else {
                    Sites::append(&self.refs, self.site()?)?
                };
                self.set_focus(Focus::Local);
                self.message = "Check local references. F6 starts the visit.".into();
            }
            Focus::Visits => self.visit(self.index, remote),
            Focus::Export => {
                if self.output.trim().is_empty() {
                    return Err("Enter a new file path.");
                }
                let id = self.selected_id().ok_or("Select a visit first.")?;
                self.submit(remote, Job::Export(id, self.output.trim().into()));
            }
        }
        Ok(())
    }

    fn start(&mut self, app: &mut App, remote: Remote<'_>) -> Result<(), &'static str> {
        ensure_idle(app)?;
        if self.notes.len() > 4096 {
            return Err("Visit notes cannot exceed 4,096 UTF-8 bytes.");
        }
        let mut request = StartActivationRequest {
            operation_id: app
                .portable
                .retry
                .as_ref()
                .map(|r| r.operation_id.clone())
                .unwrap_or_default(),
            program: self.program().into(),
            references: Sites::parse(&self.refs)?.for_visit(self.program())?,
            notes: self.notes.clone(),
        };
        if app.portable.retry.as_ref() != Some(&request) {
            request.operation_id = uuid::Uuid::new_v4().to_string();
        }
        app.portable.retry = Some(request.clone());
        self.submit(remote, Job::Start(request));
        Ok(())
    }

    fn prepare(&mut self, app: &App, detach: bool) -> Result<(), &'static str> {
        let qso = app
            .editing_source_record
            .as_ref()
            .filter(|r| app.editing_local_id.as_ref() == Some(&r.local_id))
            .ok_or("Open a saved contact to change its visit.")?;
        if app.form.local_sites != local(qso)
            || !app.form.callsign.eq_ignore_ascii_case(&qso.worked_callsign)
        {
            return Err("Save local reference or callsign edits before changing the link.");
        }
        let session_id = if detach {
            None
        } else {
            Some(self.selected_id().ok_or("Select a visit first.")?)
        };
        if session_id == qso.activation_session_id {
            return Err("The contact already has this assignment.");
        }
        self.confirm = Some(SetQsoActivationRequest {
            local_id: qso.local_id.clone(),
            session_id,
            expected_session_id: qso.activation_session_id.clone(),
            replace_local_references: !detach,
        });
        Ok(())
    }

    pub(super) fn set_focus(&mut self, focus: Focus) {
        self.focus = focus;
        self.cursor = self.input().map_or(0, |s| s.chars().count());
        self.selected = self.cursor != 0;
    }

    fn tab(&mut self, back: bool) {
        let target = match (self.focus, back) {
            (Focus::Local, false) | (Focus::Query, true) => Focus::Notes,
            (Focus::Query, false) | (Focus::Visits, true) if !self.sites.is_empty() => {
                Focus::Matches
            }
            (Focus::Notes, false) | (Focus::Matches | Focus::Visits, true) => Focus::Query,
            (Focus::Local, true) | (Focus::Query | Focus::Matches, false) => Focus::Visits,
            _ => Focus::Local,
        };
        self.set_focus(target);
    }

    fn navigate(&mut self, up: bool, remote: Remote<'_>) {
        if self.focus == Focus::Matches || (self.focus == Focus::Query && !self.sites.is_empty()) {
            self.set_focus(Focus::Matches);
            self.site_index = if up {
                self.site_index.saturating_sub(1)
            } else {
                (self.site_index + 1).min(self.sites.len().saturating_sub(1))
            };
        } else {
            self.set_focus(Focus::Visits);
            self.visit(
                if up {
                    self.index.saturating_sub(1)
                } else {
                    self.index + 1
                },
                remote,
            );
        }
    }

    fn input(&mut self) -> Option<&mut String> {
        match self.focus {
            Focus::Local => Some(&mut self.refs),
            Focus::Notes => Some(&mut self.notes),
            Focus::Query => Some(&mut self.query),
            Focus::Export => Some(&mut self.output),
            Focus::Matches | Focus::Visits => None,
        }
    }

    fn edit(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let upper = self.focus == Focus::Local;
        let mut cursor = self.cursor;
        let selected = self.selected;
        let Some(text) = self.input() else { return };
        let len = text.chars().count();
        let before = text.clone();
        let pos = search_byte_index(text, cursor);
        match key.code {
            KeyCode::Char('a' | 'A') if ctrl => {
                self.selected = true;
                self.cursor = len;
                return;
            }
            KeyCode::Backspace | KeyCode::Delete if selected || ctrl => text.clear(),
            KeyCode::Char('h' | 'H' | 'u' | 'U') if ctrl => text.clear(),
            KeyCode::Home => cursor = 0,
            KeyCode::End => cursor = len,
            KeyCode::Left => cursor = cursor.saturating_sub(1),
            KeyCode::Right => cursor = (cursor + 1).min(len),
            KeyCode::Backspace if cursor > 0 => {
                cursor -= 1;
                text.remove(search_byte_index(text, cursor));
            }
            KeyCode::Delete if pos < text.len() => {
                text.remove(pos);
            }
            KeyCode::Char(ch)
                if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) && !ch.is_control() =>
            {
                if selected {
                    text.clear();
                    cursor = 0;
                }
                text.insert(
                    search_byte_index(text, cursor),
                    if upper { ch.to_ascii_uppercase() } else { ch },
                );
                cursor += 1;
            }
            _ => return,
        }
        let changed = *text != before;
        self.cursor = if text.is_empty() { 0 } else { cursor };
        self.selected = false;
        if changed {
            self.message.clear();
            if self.focus == Focus::Query {
                self.clear_results();
            }
        }
    }
}

fn ensure_idle(app: &App) -> Result<(), &'static str> {
    if app.portable.state.session.is_some() {
        return Err("Stop the active visit before starting or resuming another.");
    }
    Ok(())
}
