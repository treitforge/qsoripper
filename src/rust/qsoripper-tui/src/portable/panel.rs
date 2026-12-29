use qsoripper_core::proto::qsoripper::{
    domain::{ActivationSession, ActivityCatalogStatus, ActivityLocation, ActivityProgram},
    services::SetQsoActivationRequest,
};

use super::rpc::{Job, Remote, Reply, PAGE};

pub(super) fn catalog_text(status: &ActivityCatalogStatus) -> String {
    if status.refreshing {
        return "Updating catalog. Exact references work offline.".into();
    }
    if status.location_count == 0 {
        return if status.last_error.is_some() {
            "Update failed. Enter a reference offline.".into()
        } else {
            "No local sites. Exact references work offline.".into()
        };
    }
    format!(
        "{} sites  {}{}",
        status.location_count,
        if status.stale { "Stale" } else { "Cached" },
        if status.last_error.is_some() {
            "  Last update failed"
        } else {
            ""
        }
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Focus {
    #[default]
    Local,
    Notes,
    Query,
    Matches,
    Visits,
    Export,
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) focus: Focus,
    pub(super) summit: bool,
    pub(super) refs: String,
    pub(super) other_refs: String,
    pub(super) notes: String,
    pub(super) query: String,
    pub(super) output: String,
    pub(super) cursor: usize,
    pub(super) selected: bool,
    pub(super) sites: Vec<ActivityLocation>,
    pub(super) site_index: usize,
    pub(super) sessions: Vec<ActivationSession>,
    pub(super) index: usize,
    pub(super) offset: u32,
    pub(super) next_page: Option<u32>,
    pub(super) count: Option<u64>,
    pub(super) status: String,
    pub(super) message: String,
    pub(super) confirm: Option<SetQsoActivationRequest>,
    pub(super) action: u64,
    pub(super) searching: u64,
    page: u64,
    catalog_id: u64,
    detail: u64,
    select: Option<String>,
    refreshing: bool,
}

impl Panel {
    pub(super) fn program(&self) -> ActivityProgram {
        if self.summit {
            ActivityProgram::Sota
        } else {
            ActivityProgram::Pota
        }
    }

    pub(super) fn selected_id(&self) -> Option<String> {
        self.session().map(|s| s.session_id.clone())
    }

    pub(super) fn session(&self) -> Option<&ActivationSession> {
        self.sessions.get(self.index)
    }

    pub(super) fn visit(&mut self, index: usize, remote: Remote<'_>) {
        self.index = index.min(self.sessions.len().saturating_sub(1));
        self.confirm = None;
        self.count = None;
        self.detail = self
            .selected_id()
            .map_or(0, |id| remote.send(Job::Details(id)));
    }

    pub(super) fn load(&mut self, remote: Remote<'_>, offset: u32, select: Option<String>) {
        self.select = select;
        self.page = remote.send(Job::Page(offset));
    }

    pub(super) fn catalog(&mut self, remote: Remote<'_>, refresh: bool) {
        if refresh && self.refreshing {
            return;
        }
        self.refreshing = refresh;
        self.status = if refresh {
            "Updating catalog. Logging is available."
        } else {
            "Checking local catalog..."
        }
        .into();
        self.catalog_id = remote.send(Job::Catalog(self.program(), refresh));
    }

    pub(super) fn clear_results(&mut self) {
        self.searching = 0;
        self.site_index = 0;
        self.sites.clear();
    }

    pub(super) fn search(&mut self, remote: Remote<'_>) {
        self.clear_results();
        if self.query.trim().is_empty() {
            self.message = "Enter part of a reference or site name.".into();
        } else {
            self.searching =
                remote.send(Job::Search(self.program(), self.query.trim().to_string()));
            self.message = "Searching local catalog...".into();
        }
    }

    pub(super) fn receive(&mut self, id: u64, reply: Reply, remote: Remote<'_>) {
        match reply {
            Reply::Page(offset, result) if self.page == id => {
                if self.message == "Checking visits..." {
                    self.message.clear();
                }
                let mut rows = match result {
                    Ok(rows) => rows,
                    Err(e) => {
                        self.message = e.into();
                        return;
                    }
                };
                self.offset = offset;
                self.next_page = (rows.len() > PAGE as usize).then(|| offset.saturating_add(PAGE));
                rows.truncate(PAGE as usize);
                self.sessions = rows;
                let index = self
                    .sessions
                    .iter()
                    .position(|s| Some(&s.session_id) == self.select.as_ref())
                    .unwrap_or(0);
                self.visit(index, remote);
            }
            Reply::Details(count) if self.detail == id => {
                self.count = count.unwrap_or_default();
            }
            Reply::Catalog(result) if self.catalog_id == id => {
                self.status = match result {
                    Ok(status) => catalog_text(&status),
                    Err(_) => "Catalog unavailable. Exact references still work.".into(),
                };
                if self.refreshing && !self.query.is_empty() && self.focus == Focus::Matches {
                    self.search(remote);
                }
                self.refreshing = false;
            }
            Reply::Search(result) if self.searching == id => {
                self.searching = 0;
                match result {
                    Ok(sites) if !sites.is_empty() => {
                        self.sites = sites;
                        self.message =
                            "Enter adds a local site. Ctrl+G uses the selected worked site.".into();
                        if self.focus == Focus::Query {
                            self.set_focus(Focus::Matches);
                        }
                    }
                    Ok(_) => {
                        self.message =
                            "No local matches. You can enter the exact reference.".into();
                    }
                    Err(_) => {
                        self.message = "Search failed. You can enter the exact reference.".into();
                    }
                }
            }
            Reply::Changed(Err(e)) | Reply::Linked(Err(e)) | Reply::Exported(Err(e))
                if self.action == id =>
            {
                self.action = 0;
                self.message = e.into();
            }
            Reply::Exported(Ok(())) if self.action == id => {
                self.action = 0;
                self.message = "ADIF saved. No upload started.".into();
                self.set_focus(Focus::Visits);
            }
            _ => {}
        }
    }
}
