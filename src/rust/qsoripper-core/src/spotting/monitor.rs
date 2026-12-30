use super::provider;
use crate::{
    geodesy::{distance_km, initial_bearing_deg},
    proto::qsoripper::{
        domain::{Band, GeoPoint, Spot, SpotFeedHealth, SpotFeedStatus, SpotSource},
        services::{SpotFilter, SpotSnapshot},
    },
    utc::{from_timestamp, to_timestamp},
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
use time::OffsetDateTime;
use tokio::{sync::watch, task::JoinSet};

const CAPACITY: usize = 512;
const SOURCES: [SpotSource; 4] = [
    SpotSource::DxCluster,
    SpotSource::DxWeb,
    SpotSource::Pota,
    SpotSource::Sota,
];

#[derive(Clone, Default)]
struct Buffer {
    health: SpotFeedHealth,
    rows: Arc<Vec<Spot>>,
}

type SortKey<'a> = (Reverse<(i64, i32)>, i32, &'a str, u64, &'a [String]);

fn order(s: &Spot) -> SortKey<'_> {
    (
        Reverse(
            s.spotted_at
                .as_ref()
                .map_or((0, 0), |t| (t.seconds, t.nanos)),
        ),
        s.source,
        &s.callsign,
        s.frequency_hz,
        &s.references,
    )
}

fn trim(rows: &mut Vec<Spot>) {
    rows.sort_by(|a, b| order(a).cmp(&order(b)));
    rows.dedup_by(|a, b| order(a) == order(b));
    rows.truncate(CAPACITY);
}

#[derive(Clone)]
pub(super) struct Publisher {
    buffers: Arc<std::sync::Mutex<BTreeMap<SpotSource, Buffer>>>,
    change: watch::Sender<()>,
}

impl Publisher {
    fn new() -> Self {
        let buffers = SOURCES
            .into_iter()
            .map(|s| {
                (
                    s,
                    Buffer {
                        health: SpotFeedHealth {
                            source: s.into(),
                            status: SpotFeedStatus::Disabled.into(),
                            ..SpotFeedHealth::default()
                        },
                        ..Buffer::default()
                    },
                )
            })
            .collect();
        Self {
            buffers: Arc::new(std::sync::Mutex::new(buffers)),
            change: watch::channel(()).0,
        }
    }

    fn buffers(&self) -> std::sync::MutexGuard<'_, BTreeMap<SpotSource, Buffer>> {
        self.buffers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn status(&self, source: SpotSource, status: SpotFeedStatus, detail: &str) {
        if let Some(b) = self.buffers().get_mut(&source) {
            b.health.status = status.into();
            detail.clone_into(&mut b.health.detail);
            if status == SpotFeedStatus::Connected {
                b.health.last_success = Some(to_timestamp(OffsetDateTime::now_utc()));
            }
        }
        self.change.send_replace(());
    }

    pub(super) fn publish(&self, source: SpotSource, mut rows: Vec<Spot>) {
        if source != SpotSource::DxCluster {
            trim(&mut rows);
        }
        if let Some(b) = self.buffers().get_mut(&source) {
            if source == SpotSource::DxCluster {
                let old = Arc::make_mut(&mut b.rows);
                old.append(&mut rows);
                trim(old);
            } else {
                b.rows = Arc::new(rows);
            }
            b.health.status = SpotFeedStatus::Connected.into();
            b.health.detail.clear();
            b.health.last_success = Some(to_timestamp(OffsetDateTime::now_utc()));
        }
        self.change.send_replace(());
    }
}

/// A validated filter, optionally restricted to one RPC family.
pub struct SpotQuery(SpotFilter);

impl SpotQuery {
    /// Validate the client-supplied filter and apply a per-method source restriction.
    /// # Errors
    /// Reject unknown enums, unbounded fields, and conflicting source selections.
    pub fn new(filter: Option<SpotFilter>, sources: &[SpotSource]) -> Result<Self, &'static str> {
        let mut f = filter.unwrap_or_default();
        f.mode = f.mode.trim().to_ascii_uppercase();
        f.callsign_pattern = f.callsign_pattern.trim().to_ascii_uppercase();
        if f.max_age_seconds > 3600
            || f.limit > 1000
            || f.mode.len() > 16
            || f.callsign_pattern.len() > 32
            || f.sources.len() > 4
            || Band::try_from(f.band).is_err()
            || !f
                .callsign_pattern
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/*?".contains(&b))
            || !f
                .mode
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err("Invalid spot filter. Maximum age is 3600 seconds and limit is 1000.");
        }
        if f.sources.is_empty() {
            f.sources.extend(sources.iter().copied().map(i32::from));
        }
        if f.sources.iter().any(|v| {
            !SOURCES
                .iter()
                .any(|s| i32::from(*s) == *v && (sources.is_empty() || sources.contains(s)))
        }) {
            return Err("Invalid spot source for this request.");
        }
        if f.max_age_seconds == 0 {
            f.max_age_seconds = 3600;
        }
        if f.limit == 0 {
            f.limit = 200;
        }
        Ok(Self(f))
    }

    fn includes(&self, s: &Spot) -> bool {
        let f = &self.0;
        (f.sources.is_empty() || f.sources.contains(&s.source))
            && (f.band == 0 || s.band == f.band)
            && (f.mode.is_empty() || f.mode == s.mode)
            && (f.callsign_pattern.is_empty() || glob(&f.callsign_pattern, &s.callsign))
    }
}

fn glob(pattern: &str, call: &str) -> bool {
    let (mut i, mut j, mut star) = (0, 0, None);
    let p = pattern.as_bytes();
    while let Some(c) = call.as_bytes().get(j) {
        match p.get(i) {
            Some(b'*') => {
                i += 1;
                star = Some((i, j));
            }
            Some(t) if *t == b'?' || t == c => {
                i += 1;
                j += 1;
            }
            _ => {
                let Some((after, last)) = star else {
                    return false;
                };
                i = after;
                j = last + 1;
                star = Some((i, j));
            }
        }
    }
    p.get(i..)
        .is_some_and(|tail| tail.iter().all(|c| *c == b'*'))
}

/// A bounded cache shared by all clients. Dropping it stops the feed tasks.
pub struct SpotMonitor {
    publisher: Publisher,
    jobs: JoinSet<()>,
}

impl SpotMonitor {
    /// Start enabled feeds in the current runtime. Disabled feeds never start a task.
    #[must_use]
    pub fn start() -> Self {
        Self::from_value_provider(|name| std::env::var(name).ok())
    }

    /// Read settings once before the tasks start. No provider accesses global settings after startup.
    #[must_use]
    pub fn from_value_provider(read: impl Fn(&str) -> Option<String>) -> Self {
        let setting = |name: &str| {
            read(&format!("QSORIPPER_SPOTTING_{name}"))
                .or_else(|| read(&format!("SPOTTING_{name}")))
        };
        let mut monitor = Self {
            publisher: Publisher::new(),
            jobs: JoinSet::new(),
        };
        for source in SOURCES {
            provider::start(
                source,
                monitor.publisher.clone(),
                &mut monitor.jobs,
                &setting,
            );
        }
        monitor
    }

    /// Receive coalesced changes. Slow clients always read the latest snapshot.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.publisher.change.subscribe()
    }

    /// Report all sources, including disabled and retrying providers.
    #[must_use]
    pub fn feeds(&self) -> Vec<SpotFeedHealth> {
        self.publisher
            .buffers()
            .values()
            .map(|b| b.health.clone())
            .collect()
    }

    /// Return a fresh, filtered view. Geometry uses the current station, never a cached home location.
    #[must_use]
    pub fn snapshot(
        &self,
        query: &SpotQuery,
        origin: Option<&GeoPoint>,
        now: OffsetDateTime,
    ) -> SpotSnapshot {
        let buffers = self.publisher.buffers().clone();
        let feeds = buffers.values().map(|b| b.health.clone()).collect();
        let mut candidates: Vec<_> = buffers
            .values()
            .flat_map(|b| b.rows.iter())
            .filter(|s| query.includes(s))
            .collect();
        candidates.sort_by(|a, b| order(a).cmp(&order(b)));
        let mut latest = HashMap::new();
        let mut spots = Vec::new();
        for item in candidates {
            let Some(at) = item.spotted_at.as_ref().and_then(from_timestamp) else {
                continue;
            };
            let Ok(age) = u32::try_from((now - at).whole_seconds()) else {
                continue;
            };
            if age >= query.0.max_age_seconds || at > now {
                continue;
            }
            // DX web and TCP reports share a key. A distinct portable site must never disappear.
            let key = (&item.callsign, item.frequency_hz, &item.references);
            if latest
                .get(&key)
                .is_some_and(|last: &u32| age.saturating_sub(*last) < 120)
            {
                continue;
            }
            latest.insert(key, age);
            let mut spot = item.clone();
            spot.age_seconds = age;
            spot.stale = age >= 900
                || buffers
                    .get(&item.source())
                    .is_none_or(|b| b.health.status() != SpotFeedStatus::Connected);
            if let (Some(from), Some(to)) = (origin, spot.position.as_ref()) {
                spot.distance_km = Some(distance_km(from, to));
                spot.bearing_deg = initial_bearing_deg(from, to);
            }
            spots.push(spot);
            if spots.len() >= query.0.limit as usize {
                break;
            }
        }
        SpotSnapshot {
            spots,
            feeds,
            sampled_at: Some(to_timestamp(now)),
        }
    }
}

#[cfg(test)]
impl SpotMonitor {
    pub(super) fn example() -> (Self, Publisher) {
        let publisher = Publisher::new();
        (
            Self {
                publisher: publisher.clone(),
                jobs: JoinSet::new(),
            },
            publisher,
        )
    }
}
