//! Application event type and background-task spawning.

use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::time;
use tonic::transport::Channel;

use qsoripper_core::proto::qsoripper::services::{
    logbook_service_client::LogbookServiceClient, GetSyncStatusRequest,
};

use crate::app::{CallsignInfo, EngineStatus, RecentQso, RigInfo, SpaceWeatherInfo};
use crate::grpc;

const SPACE_WEATHER_REFRESH_INTERVAL: Duration = Duration::from_secs(60 * 60);
const RIG_POLL_INTERVAL: Duration = Duration::from_millis(100);
const ENGINE_HEALTH_INTERVAL: Duration = Duration::from_secs(5);
const ENGINE_HEALTH_TIMEOUT: Duration = Duration::from_millis(1500);

/// A callsign can occur on several drafts. Only the requesting draft owns the reply.
#[derive(Debug, Clone)]
pub(crate) struct LookupTarget {
    pub(crate) callsign: String,
    pub(crate) generation: u64,
}

pub(crate) type LookupSender = watch::Sender<Option<LookupTarget>>;
pub(crate) type LookupReceiver = watch::Receiver<Option<LookupTarget>>;

/// Events produced by background tasks and forwarded to the main event loop.
pub(crate) enum AppEvent {
    /// A key press received from the terminal.
    Key(crossterm::event::KeyEvent),
    /// 1-second clock tick for updating the time display.
    Tick,
    /// Result of a callsign lookup; `None` if not found or lookup failed.
    LookupResult {
        generation: u64,
        callsign: String,
        result: Result<Option<CallsignInfo>, String>,
    },
    /// Current space weather snapshot; `None` if unavailable.
    SpaceWeather(Option<SpaceWeatherInfo>),
    /// Current rig control snapshot; `None` if unavailable.
    RigSnapshot(Option<RigInfo>),
    /// A QSO was successfully logged; value is the assigned local ID.
    #[cfg(test)]
    QsoLogged(String),
    /// A QSO log attempt failed; value is the human-readable error message.
    #[cfg(test)]
    QsoLogFailed(String),
    QsoCreateIdentity(Result<String, String>),
    QsoCreateUnknown,
    QsoCreateCompleted(qsoripper_core::proto::qsoripper::services::LogQsoOnceResponse),
    /// A protected update committed a full QSO.
    QsoUpdateCommitted {
        submitted: Box<qsoripper_core::proto::qsoripper::domain::QsoRecord>,
        stored: Box<qsoripper_core::proto::qsoripper::domain::QsoRecord>,
    },
    /// The protected update requires operator choices.
    QsoUpdateConflict {
        base: Box<qsoripper_core::proto::qsoripper::domain::QsoRecord>,
        desired: Box<qsoripper_core::proto::qsoripper::domain::QsoRecord>,
        conflict: Box<qsoripper_core::proto::qsoripper::services::QsoMergeConflict>,
    },
    /// A QSO update attempt failed; value is the human-readable error message.
    QsoUpdateFailed(String),
    QsoUpdateUnknown,
    UploadsListed {
        session: u64,
        result: Result<
            (
                String,
                Vec<qsoripper_core::proto::qsoripper::services::UnresolvedUpload>,
            ),
            String,
        >,
    },
    UploadResolved {
        session: u64,
        result: Result<(), String>,
    },
    /// A QSO was successfully deleted; value is the deleted local ID.
    QsoDeleted(String),
    /// A QSO deletion attempt failed; value is the human-readable error message.
    QsoDeleteFailed(String),
    TrashListed(u64, Option<Vec<crate::trash::Row>>),
    RestoreFinished(bool),
    /// All soft-deleted QSOs were permanently purged; value is the purged count.
    PurgeComplete(u32),
    /// A purge attempt failed; value is the human-readable error message.
    PurgeFailed(String),
    /// Refreshed snapshot of recent QSOs.
    RecentQsos(Vec<RecentQso>),
    /// A recent QSO list request failed.
    RecentQsosFailed(String),
    /// Periodic engine reachability snapshot from the health probe task.
    EngineHealth(EngineStatus),
}

/// Spawn a blocking OS thread that reads crossterm key events and forwards them to `tx`.
pub(crate) fn spawn_key_task(tx: mpsc::UnboundedSender<AppEvent>) {
    std::thread::spawn(move || loop {
        match crossterm::event::poll(Duration::from_millis(100)) {
            Ok(true) => match crossterm::event::read() {
                Ok(crossterm::event::Event::Key(key)) => {
                    // Only handle Press events; crossterm on Windows also emits
                    // Release/Repeat which would double every character.
                    if key.kind != crossterm::event::KeyEventKind::Press {
                        continue;
                    }
                    if tx.send(AppEvent::Key(key)).is_err() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            },
            Ok(false) => {
                if tx.is_closed() {
                    break;
                }
            }
            Err(_) => break,
        }
    });
}

/// Spawn a tokio task that sends a [`AppEvent::Tick`] every second.
pub(crate) fn spawn_clock_task(tx: mpsc::UnboundedSender<AppEvent>) {
    tokio::spawn(async move {
        let mut interval = time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            if tx.send(AppEvent::Tick).is_err() {
                break;
            }
        }
    });
}

/// Spawn the callsign lookup debounce task.
///
/// Watches for callsign changes on `lookup_rx`, debounces by 250 ms, then fires a
/// gRPC lookup and sends [`AppEvent::LookupResult`] to `event_tx`.
pub(crate) fn spawn_lookup_task(
    lookup_rx: LookupReceiver,
    event_tx: mpsc::UnboundedSender<AppEvent>,
    channel: Channel,
) {
    spawn_lookup_task_with(lookup_rx, event_tx, move |callsign| {
        let channel = channel.clone();
        async move {
            grpc::lookup_callsign(channel, &callsign)
                .await
                .map_err(|_| "Callsign lookup failed".to_string())
        }
    });
}

fn spawn_lookup_task_with<F, Fut>(
    mut lookup_rx: LookupReceiver,
    event_tx: mpsc::UnboundedSender<AppEvent>,
    lookup: F,
) where
    F: Fn(String) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<Option<CallsignInfo>, String>> + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            if lookup_rx.changed().await.is_err() {
                break;
            }
            loop {
                let Some(LookupTarget {
                    callsign,
                    generation,
                }) = lookup_rx.borrow_and_update().clone()
                else {
                    break;
                };
                if callsign.len() < 3 {
                    break;
                }
                tokio::select! {
                    changed = lookup_rx.changed() => {
                        if changed.is_err() { return; }
                        continue;
                    }
                    () = time::sleep(Duration::from_millis(250)) => {}
                }
                let result = tokio::select! {
                    biased;
                    changed = lookup_rx.changed() => {
                        if changed.is_err() { return; }
                        continue;
                    }
                    result = lookup(callsign.clone()) => result,
                };
                if event_tx
                    .send(AppEvent::LookupResult {
                        callsign,
                        generation,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
                break;
            }
        }
    });
}

/// Spawn a background task that fetches space weather once per hour.
///
/// Fires immediately on startup and then every [`SPACE_WEATHER_REFRESH_INTERVAL`]. Errors and
/// empty responses are silently discarded so stale data is never cleared by a transient failure.
pub(crate) fn spawn_space_weather_task(
    event_tx: mpsc::UnboundedSender<AppEvent>,
    channel: Channel,
) {
    tokio::spawn(async move {
        let mut interval = time::interval(SPACE_WEATHER_REFRESH_INTERVAL);
        loop {
            interval.tick().await;
            if event_tx.is_closed() {
                break;
            }
            if let Ok(Some(sw)) = grpc::get_space_weather(channel.clone()).await {
                if event_tx.send(AppEvent::SpaceWeather(Some(sw))).is_err() {
                    break;
                }
            }
        }
    });
}

/// Spawn a rig control polling task that fetches rig snapshots every 100 ms.
///
/// The poll is gated by `enabled_rx`: when the value is `false`, the task pauses
/// polling and sends `None` snapshots. This avoids leaking multiple poll loops on toggle.
pub(crate) fn spawn_rig_poll_task(
    mut enabled_rx: watch::Receiver<bool>,
    event_tx: mpsc::UnboundedSender<AppEvent>,
    channel: Channel,
) {
    tokio::spawn(async move {
        let mut interval = time::interval(RIG_POLL_INTERVAL);
        loop {
            interval.tick().await;
            if event_tx.is_closed() {
                break;
            }

            let enabled = *enabled_rx.borrow_and_update();
            if !enabled {
                continue;
            }
            let result = grpc::get_rig_snapshot(channel.clone()).await.ok().flatten();
            if event_tx.send(AppEvent::RigSnapshot(result)).is_err() {
                break;
            }
        }
    });
}

/// Probe the engine's `get_sync_status` RPC once and classify the outcome.
///
/// Used both by the startup probe and by the periodic health task. A short
/// per-call timeout is applied so the TUI never stalls waiting on a dead engine.
pub(crate) async fn probe_engine_health(channel: Channel) -> EngineStatus {
    let mut client = LogbookServiceClient::new(channel);
    let mut request = tonic::Request::new(GetSyncStatusRequest {});
    request.set_timeout(ENGINE_HEALTH_TIMEOUT);
    match client.get_sync_status(request).await {
        Ok(_) => EngineStatus::Connected,
        Err(status) => EngineStatus::Unreachable {
            message: status.message().to_string(),
        },
    }
}

/// Spawn a background task that probes engine reachability every
/// [`ENGINE_HEALTH_INTERVAL`]. Sends [`AppEvent::EngineHealth`] on every
/// iteration so the UI can flip between Connected/Unreachable states.
pub(crate) fn spawn_engine_health_task(
    channel: Channel,
    event_tx: mpsc::UnboundedSender<AppEvent>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = time::interval(ENGINE_HEALTH_INTERVAL);
        // Skip the immediate first tick — `main` already runs a synchronous
        // startup probe, so the first periodic update should fire one interval
        // later instead of racing the startup probe.
        interval.tick().await;
        loop {
            interval.tick().await;
            if event_tx.is_closed() {
                break;
            }
            let status = probe_engine_health(channel.clone()).await;
            if event_tx.send(AppEvent::EngineHealth(status)).is_err() {
                break;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn slow_lookup_does_not_block_a_new_callsign() -> Result<(), Box<dyn std::error::Error>> {
        let (callsigns, receiver) = watch::channel(None);
        let (events, mut results) = mpsc::unbounded_channel();
        let (started, mut requests) = mpsc::unbounded_channel();
        spawn_lookup_task_with(receiver, events, move |callsign| {
            let started = started.clone();
            async move {
                let _ = started.send(callsign.clone());
                if callsign == "W1AAA" {
                    std::future::pending::<()>().await;
                }
                Ok(None)
            }
        });

        callsigns.send(Some(LookupTarget {
            callsign: "W1AAA".into(),
            generation: 1,
        }))?;
        assert_eq!(
            time::timeout(Duration::from_secs(2), requests.recv())
                .await?
                .ok_or("lookup task stopped")?,
            "W1AAA"
        );
        callsigns.send(Some(LookupTarget {
            callsign: "W1BBB".into(),
            generation: 2,
        }))?;
        assert_eq!(
            time::timeout(Duration::from_secs(2), requests.recv())
                .await?
                .ok_or("lookup task stopped")?,
            "W1BBB"
        );
        let result = time::timeout(Duration::from_secs(2), results.recv())
            .await?
            .ok_or("lookup task stopped")?;
        assert!(
            matches!(result, AppEvent::LookupResult { callsign, generation: 2, result: Ok(None) } if callsign == "W1BBB")
        );
        Ok(())
    }

    #[test]
    fn rig_poll_interval_stays_interactive() {
        assert!(
            RIG_POLL_INTERVAL <= Duration::from_millis(100),
            "TUI rig polling must stay fast enough for CAT changes to feel immediate"
        );
    }
}
