//! Portable visits belong to the engine. A new QSO carries only explicit operator input.

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod interaction_tests;
mod keys;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod live;
mod panel;
mod refs;
mod render;
mod rpc;
mod spots;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;

use std::time::{Duration, Instant};

use qsoripper_core::proto::qsoripper::{
    domain::{ActivationSession, ActivityLocation, QsoRecord},
    services::{GetActiveActivationResponse, StartActivationRequest},
};

use crate::{
    app::App,
    form::{AdvancedTab, Field},
};

pub(crate) use keys::handle;
pub(crate) use refs::{apply_sites, local, worked};
pub(crate) use rpc::{Message, Remote};

use panel::Panel;
use refs::Sites;
use rpc::{Job, Reply};

#[derive(Default)]
pub(crate) struct Portable {
    panel: Option<Panel>,
    spots: Option<spots::Spots>,
    state: GetActiveActivationResponse,
    check: u64,
    error: Option<&'static str>,
    checked: Option<Instant>,
    hint: Hint,
    retry: Option<StartActivationRequest>,
}

#[derive(Default)]
struct Hint {
    text: String,
    id: u64,
    message: String,
    site: Option<ActivityLocation>,
    pending: Option<tokio::task::AbortHandle>,
}

impl Hint {
    fn update(&mut self, text: &str, remote: Remote<'_>) {
        if self.text == text {
            return;
        }
        if let Some(old) = self.pending.take() {
            old.abort();
        }
        *self = Self {
            text: text.to_string(),
            ..Self::default()
        };
        match Sites::parse(text) {
            Err(e) => self.message = e.into(),
            Ok(sites) => {
                if let Some((program, reference)) = sites.primary() {
                    let (id, task) = remote.schedule(
                        Job::Hint(program, reference.into()),
                        Duration::from_millis(220),
                    );
                    self.id = id;
                    self.pending = Some(task);
                }
            }
        }
    }
}

impl Portable {
    pub(crate) fn is_open(&self) -> bool {
        self.panel.is_some() || self.spots.is_some()
    }

    pub(crate) fn check(&mut self, remote: Remote<'_>, force: bool) {
        if force
            || self
                .checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            self.check = remote.send(Job::Active);
            self.checked = Some(Instant::now());
        }
    }

    pub(crate) fn records_changed(&mut self, remote: Remote<'_>) {
        if self.state.session.is_some() {
            self.check(remote, true);
        }
    }

    pub(crate) fn after_event(app: &mut App, remote: Remote<'_>) {
        let form = &app.form;
        let local = form.focused == Field::LocalSites;
        let text = if local {
            &form.local_sites
        } else {
            &form.worked_sites
        };
        app.portable.hint.update(text, remote);
        app.portable.check(remote, false);
    }

    fn open(&mut self, linked: Option<String>, remote: Remote<'_>) {
        self.check(remote, true);
        let mut panel = Panel::default();
        panel.load(
            remote,
            0,
            linked.or_else(|| self.state.session.as_ref().map(|s| s.session_id.clone())),
        );
        panel.catalog(remote, false);
        self.panel = Some(panel);
    }

    pub(crate) fn receive(app: &mut App, message: Message, remote: Remote<'_>) {
        let Message { id, reply } = message;
        let state = &mut app.portable;
        match reply {
            Reply::Spots(_) | Reply::Context(_) | Reply::Tuned(_) => {
                if let Some(spots) = &mut state.spots {
                    spots.receive(id, reply, remote);
                }
            }
            Reply::Active(result) if id == state.check => {
                state.error = result.as_ref().err().copied();
                state.state = result.unwrap_or_default();
            }
            Reply::Hint(result) if id == state.hint.id => {
                state.hint.pending = None;
                match result {
                    Ok(Some(site)) => state.hint.site = Some(site),
                    Ok(None) => state.hint.message = "Reference only. No local match.".into(),
                    Err(_) => {
                        state.hint.message =
                            "Catalog unavailable. Exact references still work.".into();
                    }
                }
            }
            Reply::Linked(Ok(record)) if state.panel.as_ref().is_some_and(|p| p.action == id) => {
                apply_link(app, &record);
                if let Some(panel) = &mut app.portable.panel {
                    panel.action = 0;
                    panel.message = if record.activation_session_id.is_some() {
                        "Contact assigned. Original station snapshot retained."
                    } else {
                        "Contact detached. Local references retained."
                    }
                    .into();
                    panel.load(remote, panel.offset, panel.selected_id());
                }
                crate::refresh_recent_qsos(app, remote.events, remote.channel);
            }
            Reply::Changed(Ok(session)) if state.panel.as_ref().is_some_and(|p| p.action == id) => {
                state.changed(&session, remote);
            }
            other => {
                if let Some(panel) = &mut state.panel {
                    panel.receive(id, other, remote);
                }
            }
        }
    }

    fn changed(&mut self, session: &ActivationSession, remote: Remote<'_>) {
        self.check(remote, true);
        if let Some(panel) = self.panel.as_mut() {
            if self
                .retry
                .as_ref()
                .is_some_and(|r| r.operation_id == session.start_operation_id)
            {
                self.retry = None;
                panel.refs.clear();
                panel.notes.clear();
                panel.cursor = 0;
            }
            panel.action = 0;
            panel.message = render::heading(session, true);
            panel.load(remote, 0, Some(session.session_id.clone()));
        }
    }
}

pub(crate) fn focus_worked(app: &mut App) {
    app.qso_list_focused = false;
    app.search_focused = false;
    app.form.advanced_tab = AdvancedTab::Core;
    app.form.focused = Field::WorkedSites;
    app.form.field_selected = !app.form.worked_sites.is_empty();
    app.form.field_cursor = app.form.focused_text_len();
}

pub(crate) fn protect_worked_grid(app: &mut App) {
    if !app.form.worked_sites.trim().is_empty()
        && app.lookup_owned_fields.contains(&Field::WorkedGrid)
    {
        app.form.worked_grid.clear();
        app.lookup_owned_fields.retain(|f| *f != Field::WorkedGrid);
    }
}

fn apply_link(app: &mut App, row: &QsoRecord) {
    let Some(base) = app
        .editing_source_record
        .as_mut()
        .filter(|b| b.local_id == row.local_id)
    else {
        return;
    };
    // Keep the original merge base for any unrelated fields another client has changed.
    base.activation_session_id
        .clone_from(&row.activation_session_id);
    base.my_pota_refs.clone_from(&row.my_pota_refs);
    base.my_sota_ref.clone_from(&row.my_sota_ref);
    app.form.local_sites = local(row);
    if let Some(initial) = app.editing_initial_form.as_mut() {
        initial.local_sites.clone_from(&app.form.local_sites);
    }
}
