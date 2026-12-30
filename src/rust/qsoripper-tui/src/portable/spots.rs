//! A spot is a suggestion. Only the normal save path can create a contact.

mod render;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use qsoripper_core::{
    domain::band::band_to_adif,
    proto::qsoripper::{
        domain::{Band, Spot, SpotSource},
        services::{GetSpotContextResponse, SpotSnapshot},
    },
};
use tokio::task::AbortHandle;

use super::{
    refs::Sites,
    rpc::{Job, Remote, Reply},
};
use crate::{
    app::App,
    form::{AdvancedTab, Field, BANDS, MODES},
    grpc::format_frequency_mhz,
};

#[derive(Default)]
pub(super) struct Spots {
    snapshot: SpotSnapshot,
    sampled: Option<Instant>,
    index: Option<usize>,
    loading: Option<u64>,
    checking: Option<(u64, AbortHandle)>,
    tuning: Option<u64>,
    context: Option<GetSpotContextResponse>,
    include: bool,
    notice: String,
    tune_result: String,
}

impl Spots {
    pub(super) fn open(remote: Remote<'_>) -> Self {
        let mut panel = Self::default();
        panel.refresh(remote);
        panel
    }

    pub(super) fn selected(&self) -> Option<&Spot> {
        self.snapshot.spots.get(self.index?)
    }

    fn cancel_check(&mut self) {
        if let Some((_, task)) = self.checking.take() {
            task.abort();
        }
        self.context = None;
        self.include = false;
        self.tune_result.clear();
    }

    fn refresh(&mut self, remote: Remote<'_>) {
        self.cancel_check();
        self.loading = Some(remote.send(Job::Spots));
        self.notice = "Reading POTA and SOTA spots...".into();
    }

    fn select(&mut self, index: Option<usize>, remote: Remote<'_>) {
        self.cancel_check();
        self.index = index;
        if let Some(spot) = self.selected() {
            // Arrow key repeats should not request QSO history for every intervening station.
            let job = Job::Context(Box::new(spot.clone()));
            self.checking = Some(remote.schedule(job, Duration::from_millis(60)));
            self.notice = "Checking this report and QSO history...".into();
        } else if self.snapshot.spots.is_empty() {
            self.notice = "No spots. Check the engine feeds and press F5.".into();
        } else {
            self.notice = "Report changed. Use the arrows to select a spot.".into();
        }
    }

    pub(super) fn receive(&mut self, id: u64, reply: Reply, remote: Remote<'_>) {
        match reply {
            Reply::Spots(result) if self.loading == Some(id) => {
                self.loading = None;
                let Ok(snapshot) = result else {
                    self.snapshot = SpotSnapshot::default();
                    self.index = None;
                    self.notice =
                        "Spots unavailable. F5 retries. Esc returns to manual logging.".into();
                    return;
                };
                let index = self.selected().map_or_else(
                    || (!snapshot.spots.is_empty()).then_some(0),
                    |old| snapshot.spots.iter().position(|s| same_report(old, s)),
                );
                self.snapshot = snapshot;
                self.sampled = Some(Instant::now());
                self.select(index, remote);
            }
            Reply::Context(result) if self.checking.as_ref().is_some_and(|(key, _)| id == *key) => {
                self.checking = None;
                self.context = result.ok();
                self.notice.clear();
            }
            Reply::Tuned(result) if self.tuning == Some(id) => {
                self.tuning = None;
                self.tune_result = match result {
                    Ok(response) => {
                        let mode = if response.radio_mode.is_empty() {
                            "Frequency only. Check mode."
                        } else {
                            &response.radio_mode
                        };
                        format!(
                            "Tuned {} MHz. {mode}",
                            format_frequency_mhz(response.frequency_hz)
                        )
                    }
                    Err(_) => "Tune failed. Check the radio. Manual logging is available.".into(),
                };
                self.notice.clone_from(&self.tune_result);
            }
            _ => {}
        }
    }

    fn stale(&self, spot: &Spot) -> bool {
        spot.stale
            || u64::from(spot.age_seconds) + self.sampled.map_or(0, |t| t.elapsed().as_secs())
                >= 900
    }

    fn current(&self) -> Option<&GetSpotContextResponse> {
        let row = self.selected()?;
        self.context
            .as_ref()
            .filter(|c| c.current && !self.stale(row))
    }

    pub(super) fn companion(&self) -> Option<&Spot> {
        self.current()?
            .companion
            .as_ref()
            .filter(|row| !self.stale(row))
    }

    fn can_tune(&self) -> bool {
        self.current().is_some_and(|c| c.tuning_enabled)
            && self
                .selected()
                .is_some_and(|s| s.band() != Band::Unspecified)
    }

    fn review(&self, spot: &Spot) -> String {
        let stale = self.stale(spot) || self.context.as_ref().is_some_and(|c| !c.current);
        let mode = if mode_index(spot).is_none() {
            "Check mode (unchanged). "
        } else if spot.mode_inferred {
            "Check inferred mode. "
        } else {
            ""
        };
        let history = match self.context.as_ref() {
            None => "History unavailable.",
            Some(c) if c.possible_duplicate && c.worked_this_visit => {
                "Possible duplicate this visit."
            }
            Some(c) if c.possible_duplicate => "Possible duplicate today.",
            Some(c) if c.worked_this_visit => "Worked this visit.",
            Some(c) if c.worked_before => "Worked before.",
            Some(_) => "No prior QSO.",
        };
        let prefix = if stale { "Stale spot. " } else { "" };
        format!("{prefix}{mode}{history}")
    }

    pub(super) fn handle(&mut self, app: &mut App, key: KeyEvent, remote: Remote<'_>) -> bool {
        if key.modifiers != KeyModifiers::NONE {
            return false;
        }
        if key.code == KeyCode::Esc {
            self.cancel_check();
            if self.tuning.is_some() {
                app.set_status("Tune requested. Check the radio before logging.");
            }
            return true;
        }
        if self.loading.is_some() || self.tuning.is_some() {
            return false;
        }
        let last = self.snapshot.spots.len().saturating_sub(1);
        match key.code {
            KeyCode::F(5) => self.refresh(remote),
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End
                if !self.snapshot.spots.is_empty() =>
            {
                let index = match key.code {
                    KeyCode::Home => 0,
                    KeyCode::End => last,
                    KeyCode::Up => self.index.unwrap_or(0).saturating_sub(1),
                    KeyCode::PageUp => self.index.unwrap_or(0).saturating_sub(10),
                    KeyCode::PageDown => self.index.map_or(0, |i| (i + 10).min(last)),
                    _ => self.index.map_or(0, |i| (i + 1).min(last)),
                };
                if Some(index) != self.index {
                    self.select(Some(index), remote);
                }
            }
            KeyCode::Char(' ') if self.companion().is_some() => self.include = !self.include,
            KeyCode::F(6) if self.can_tune() => {
                if let Some(row) = self.selected() {
                    self.tuning = Some(remote.send(Job::Tune(Box::new(row.clone()))));
                    self.notice = "Tuning...".into();
                }
            }
            KeyCode::Enter if self.checking.is_none() => match self.prepare(app) {
                Ok(()) => return true,
                Err(reason) => self.notice = reason.into(),
            },
            _ => {}
        }
        false
    }
}

fn mode_index(spot: &Spot) -> Option<usize> {
    let mode = match spot.mode.as_str() {
        "USB" | "LSB" => "SSB",
        "CWR" => "CW",
        other => other,
    };
    MODES.iter().position(|&m| m == mode)
}

fn same_report(a: &Spot, b: &Spot) -> bool {
    a.source == b.source
        && a.callsign == b.callsign
        && a.frequency_hz == b.frequency_hz
        && a.spotted_at == b.spotted_at
        && a.references == b.references
        && a.mode == b.mode
        && a.mode_inferred == b.mode_inferred
}

impl Spots {
    fn prepare(&self, app: &mut App) -> Result<(), &'static str> {
        let spot = self.selected().ok_or("Select a spot first.")?;
        if app.editing_local_id.is_some()
            || app.pending_save.is_some()
            || app.pending_create.is_some()
            || !app.form.callsign.trim().is_empty()
            || !app.form.worked_sites.trim().is_empty()
            || app
                .recovered_draft
                .as_ref()
                .is_some_and(|(_, _, session)| *session == app.draft_session)
            || app
                .unresolved_draft_generations
                .iter()
                .any(|(_, _, session)| *session == app.draft_session)
        {
            return Err("Finish or clear the current contact before preparing a new one.");
        }
        let band = band_to_adif(spot.band())
            .and_then(|band| BANDS.iter().position(|&b| b == band))
            .ok_or("Unsupported band. Check the frequency and enter it manually.")?;
        let mut refs = spot.references.clone();
        if self.include {
            let other = self
                .companion()
                .ok_or("The matching report expired. Press F5.")?;
            if spot.source() == SpotSource::Sota {
                refs.splice(0..0, other.references.clone());
            } else {
                refs.extend(other.references.iter().cloned());
            }
        }
        let sites = refs.join(",");
        Sites::parse(&sites)?
            .primary()
            .ok_or("Check the worked references.")?;
        let form = &mut app.form;
        if !app.qso_timer_active {
            form.refresh_automatic_timestamp();
        }
        form.band_idx = band;
        if let Some(mode) = mode_index(spot) {
            form.mode_idx = mode;
            form.submode_override.clear();
            form.on_mode_change();
        }
        form.frequency_mhz = format_frequency_mhz(spot.frequency_hz);
        form.rig_frequency_rx_hz = None;
        form.rig_band_rx = None;
        app.last_rig_split = None;
        if app.last_auto_rig_tx_power.take().as_ref() == Some(&form.tx_power) {
            form.tx_power.clear();
        }
        form.callsign.clone_from(&spot.callsign);
        form.worked_sites = sites;
        form.prepare_review(self.review(spot));
        app.search_focused = false;
        app.qso_list_focused = false;
        form.advanced_tab = AdvancedTab::Core;
        form.focused = Field::Callsign;
        form.field_cursor = form.focused_text_len();
        form.field_selected = false;
        if self.tune_result.is_empty() {
            app.set_status("QSO prepared. Review the fields and press F10 to log.");
        } else {
            app.set_status(self.tune_result.clone());
        }
        Ok(())
    }
}
