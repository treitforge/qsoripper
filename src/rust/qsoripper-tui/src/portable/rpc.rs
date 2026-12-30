//! Keep catalog, history and ADIF operations off the terminal event loop.

use std::{future::Future, io::Write, path::Path, time::Duration};

use qsoripper_core::proto::qsoripper::{
    domain::{
        ActivationSession, ActivityCatalogStatus, ActivityLocation, ActivityProgram, QsoRecord,
        Spot, SpotSource,
    },
    services::{
        activation_service_client::ActivationServiceClient,
        activity_catalog_service_client::ActivityCatalogServiceClient,
        spotting_service_client::SpottingServiceClient, ExportActivationAdifRequest,
        GetActivationRequest, GetActiveActivationRequest, GetActiveActivationResponse,
        GetActivityCatalogStatusRequest, GetSpotContextRequest, GetSpotContextResponse,
        GetSpotsRequest, ListActivationsRequest, LookupActivityRequest,
        RefreshActivityCatalogRequest, ResumeActivationRequest, SearchActivitiesRequest,
        SetQsoActivationRequest, SpotFilter, SpotSnapshot, StartActivationRequest,
        StopActivationRequest, TuneSpotRequest, TuneSpotResponse,
    },
};
use tokio::sync::mpsc::UnboundedSender;
use tonic::{transport::Channel, Code, Status};

use crate::events::AppEvent;

pub(super) const PAGE: u32 = 50;
type Outcome<T> = Result<T, &'static str>;
type Visits = ActivationServiceClient<Channel>;

pub(super) enum Job {
    Spots,
    Context(Box<Spot>),
    Tune(Box<Spot>),
    Active,
    Page(u32),
    Details(String),
    Catalog(ActivityProgram, bool),
    Search(ActivityProgram, String),
    Hint(ActivityProgram, String),
    Start(StartActivationRequest),
    Stop(StopActivationRequest),
    Resume(ResumeActivationRequest),
    Link(SetQsoActivationRequest),
    Export(String, String),
}

pub(super) enum Reply {
    Spots(Outcome<SpotSnapshot>),
    Context(Outcome<GetSpotContextResponse>),
    Tuned(Outcome<TuneSpotResponse>),
    Active(Outcome<GetActiveActivationResponse>),
    Page(u32, Outcome<Vec<ActivationSession>>),
    Details(Outcome<Option<u64>>),
    Catalog(Outcome<ActivityCatalogStatus>),
    Search(Outcome<Vec<ActivityLocation>>),
    Hint(Outcome<Option<ActivityLocation>>),
    Changed(Outcome<ActivationSession>),
    Linked(Outcome<Box<QsoRecord>>),
    Exported(Outcome<()>),
}

pub(crate) struct Message {
    pub(super) id: u64,
    pub(super) reply: Reply,
}

#[derive(Clone, Copy)]
pub(crate) struct Remote<'a> {
    pub(crate) channel: &'a Channel,
    pub(crate) events: &'a UnboundedSender<AppEvent>,
}

impl Remote<'_> {
    pub(super) fn send(self, job: Job) -> u64 {
        self.schedule(job, Duration::ZERO).0
    }

    pub(super) fn schedule(self, job: Job, delay: Duration) -> (u64, tokio::task::AbortHandle) {
        use std::sync::atomic::{AtomicU64, Ordering};
        // A late reply from a closed panel must not affect a new panel on the same channel.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let events = self.events.clone();
        let channel = self.channel.clone();
        let task = tokio::spawn(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            let reply = job.run(channel).await;
            let _ = events.send(AppEvent::Portable(Box::new(Message { id, reply })));
        });
        (id, task.abort_handle())
    }
}

fn explain(status: &Status) -> &'static str {
    match status.code() {
        Code::AlreadyExists => "Another visit or start ID is in use. F5 checks the current visit.",
        Code::FailedPrecondition => "Check the station profile, contact and local references.",
        Code::InvalidArgument => "Check the references and station settings.",
        Code::Aborted => "The record changed. Reopen the QSO or press F5 before retrying.",
        Code::Unimplemented => "This engine does not support activations.",
        Code::NotFound => "The visit or contact is unavailable. F5 refreshes the list.",
        _ => "Engine unavailable. Check the result with F5 before retrying.",
    }
}

async fn call<T>(
    seconds: u64,
    future: impl Future<Output = Result<tonic::Response<T>, Status>>,
) -> Outcome<T> {
    tokio::time::timeout(Duration::from_secs(seconds), future)
        .await
        .map_err(|_| "Request timed out. Press F5 to check the result.")?
        .map(tonic::Response::into_inner)
        .map_err(|s| explain(&s))
}

async fn catalog(
    sites: &mut ActivityCatalogServiceClient<Channel>,
    program: ActivityProgram,
    refresh: bool,
) -> Outcome<ActivityCatalogStatus> {
    let program = program.into();
    let status = if refresh {
        call(
            120,
            sites.refresh_activity_catalog(RefreshActivityCatalogRequest { program }),
        )
        .await?
        .status
    } else {
        call(
            5,
            sites.get_activity_catalog_status(GetActivityCatalogStatusRequest { program }),
        )
        .await?
        .status
    };
    status.ok_or("Catalog unavailable. Exact references still work.")
}

async fn read_spots(mut spots: SpottingServiceClient<Channel>) -> Reply {
    let missing = "No result from the engine. Press F5 to check.";
    let filter = SpotFilter {
        sources: vec![SpotSource::Pota.into(), SpotSource::Sota.into()],
        limit: 1000,
        ..Default::default()
    };
    Reply::Spots(
        call(
            5,
            spots.get_spots(GetSpotsRequest {
                filter: Some(filter),
            }),
        )
        .await
        .and_then(|r| r.snapshot.ok_or(missing)),
    )
}

impl Job {
    async fn run(self, channel: Channel) -> Reply {
        let mut visits = Visits::new(channel.clone());
        let mut spots = SpottingServiceClient::new(channel.clone());
        let mut sites = ActivityCatalogServiceClient::new(channel);
        let missing = "No result from the engine. Press F5 to check.";
        match self {
            Self::Spots => read_spots(spots).await,
            Self::Context(spot) => Reply::Context(
                call(
                    5,
                    spots.get_spot_context(GetSpotContextRequest { spot: Some(*spot) }),
                )
                .await,
            ),
            Self::Tune(spot) => {
                Reply::Tuned(call(5, spots.tune_spot(TuneSpotRequest { spot: Some(*spot) })).await)
            }
            Self::Active => Reply::Active(
                call(
                    5,
                    visits.get_active_activation(GetActiveActivationRequest {}),
                )
                .await,
            ),
            Self::Page(offset) => Reply::Page(
                offset,
                call(
                    5,
                    visits.list_activations(ListActivationsRequest {
                        limit: PAGE + 1,
                        offset,
                    }),
                )
                .await
                .map(|r| r.sessions),
            ),
            Self::Details(session_id) => Reply::Details(
                call(
                    5,
                    visits.get_activation(GetActivationRequest { session_id }),
                )
                .await
                .map(|r| r.qso_count),
            ),
            Self::Catalog(program, refresh) => {
                Reply::Catalog(catalog(&mut sites, program, refresh).await)
            }
            Self::Search(program, query) => Reply::Search(
                call(
                    5,
                    sites.search_activities(SearchActivitiesRequest {
                        program: program.into(),
                        query,
                        limit: 20,
                    }),
                )
                .await
                .map(|r| r.locations),
            ),
            Self::Hint(program, reference) => Reply::Hint(
                call(
                    5,
                    sites.lookup_activity(LookupActivityRequest {
                        program: program.into(),
                        reference,
                    }),
                )
                .await
                .map(|r| r.location),
            ),
            Self::Start(request) => Reply::Changed(
                call(5, visits.start_activation(request))
                    .await
                    .and_then(|r| r.session.ok_or(missing)),
            ),
            Self::Stop(request) => Reply::Changed(
                call(5, visits.stop_activation(request))
                    .await
                    .and_then(|r| r.session.ok_or(missing)),
            ),
            Self::Resume(request) => Reply::Changed(
                call(5, visits.resume_activation(request))
                    .await
                    .and_then(|r| r.session.ok_or(missing)),
            ),
            Self::Link(request) => Reply::Linked(
                call(5, visits.set_qso_activation(request))
                    .await
                    .and_then(|r| r.qso.map(Box::new).ok_or(missing)),
            ),
            Self::Export(id, path) => Reply::Exported(
                tokio::time::timeout(
                    Duration::from_secs(120),
                    export(visits, id, Path::new(&path)),
                )
                .await
                .unwrap_or(Err("Export timed out. No file was published.")),
            ),
        }
    }
}

async fn export(mut visits: Visits, session_id: String, path: &Path) -> Outcome<()> {
    let failure = "Export failed. Choose a new file in a writable folder.";
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if path.exists() {
        return Err("This path already exists. Enter a new file name.");
    }
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|_| failure)?;
    let mut stream = call(
        30,
        visits.export_activation_adif(ExportActivationAdifRequest {
            session_id,
            include_header: true,
        }),
    )
    .await?;
    let mut received = false;
    while let Some(part) = stream.message().await.map_err(|s| explain(&s))? {
        let chunk = part.chunk.ok_or(failure)?;
        received |= !chunk.data.is_empty();
        file.write_all(&chunk.data).map_err(|_| failure)?;
    }
    if !received {
        return Err("Empty export. No file was published.");
    }
    file.persist_noclobber(path).map_err(|_| failure)?;
    Ok(())
}
