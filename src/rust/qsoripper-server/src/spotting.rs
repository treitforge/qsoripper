use crate::{activity::station_origin, RuntimeConfigManager};
use qsoripper_core::{
    proto::qsoripper::{
        domain::SpotSource,
        services::{
            spotting_service_server::{SpottingService, SpottingServiceServer},
            GetDxSpotsRequest, GetDxSpotsResponse, GetPotaSpotsRequest, GetPotaSpotsResponse,
            GetSotaSpotsRequest, GetSotaSpotsResponse, GetSpotContextRequest,
            GetSpotContextResponse, GetSpotFeedStatusRequest, GetSpotFeedStatusResponse,
            GetSpotsRequest, GetSpotsResponse, SpotSnapshot, StreamSpotsRequest,
            StreamSpotsResponse, TuneSpotRequest, TuneSpotResponse,
        },
    },
    spotting::{spot_context, validate_selection, SpotMonitor, SpotQuery},
    storage::QsoListQuery,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;

#[derive(Clone)]
pub(crate) struct Service {
    runtime: Arc<RuntimeConfigManager>,
    monitor: Arc<SpotMonitor>,
    allow_tuning: bool,
    tuning: Arc<tokio::sync::Mutex<()>>,
}

pub(crate) fn service(runtime: Arc<RuntimeConfigManager>) -> SpottingServiceServer<Service> {
    SpottingServiceServer::new(Service {
        runtime,
        monitor: Arc::new(SpotMonitor::start()),
        allow_tuning: std::env::var("QSORIPPER_SPOTTING_TUNE_ENABLED").as_deref() == Ok("1"),
        tuning: Arc::default(),
    })
}

impl Service {
    async fn snapshot(&self, query: &SpotQuery) -> SpotSnapshot {
        let origin = self
            .runtime
            .effective_station_profile()
            .await
            .as_ref()
            .and_then(station_origin);
        self.monitor
            .snapshot(query, origin.as_ref(), time::OffsetDateTime::now_utc())
    }
}

#[tonic::async_trait]
impl SpottingService for Service {
    async fn get_spot_context(
        &self,
        request: Request<GetSpotContextRequest>,
    ) -> Result<Response<GetSpotContextResponse>, Status> {
        let selected = validate_selection(request.get_ref().spot.as_ref())
            .map_err(Status::invalid_argument)?;
        let (log, visit, configured) = self
            .runtime
            .spot_history_source()
            .await
            .map_err(crate::map_storage_error)?;
        let history = log
            .list_qsos(&QsoListQuery {
                callsign_filter: Some(selected.callsign.clone()),
                ..Default::default()
            })
            .await
            .map_err(crate::map_logbook_error)?;
        let context = spot_context(
            &self.monitor,
            selected,
            &history,
            visit.as_deref(),
            self.allow_tuning && configured,
            time::OffsetDateTime::now_utc(),
        );
        Ok(Response::new(context))
    }

    async fn tune_spot(
        &self,
        request: Request<TuneSpotRequest>,
    ) -> Result<Response<TuneSpotResponse>, Status> {
        let selected = validate_selection(request.get_ref().spot.as_ref())
            .map_err(Status::invalid_argument)?;
        if !self.allow_tuning {
            return Err(Status::failed_precondition("Spot tuning disabled."));
        }
        let _guard = self
            .tuning
            .try_lock()
            .map_err(|_| Status::aborted("Another tune is in progress."))?;
        let rig = self
            .runtime
            .spot_radio()
            .await
            .ok_or_else(|| Status::failed_precondition("Rig control is disabled."))?;
        let context = spot_context(
            &self.monitor,
            selected,
            &[],
            None,
            true,
            time::OffsetDateTime::now_utc(),
        );
        if !context.current
            || selected.band() == qsoripper_core::proto::qsoripper::domain::Band::Unspecified
        {
            return Err(Status::failed_precondition(
                "The spot expired, changed, or is outside a supported band.",
            ));
        }
        rig.tune(selected.frequency_hz, &context.radio_mode)
            .await
            .map_err(|error| {
                if error.kind()
                    == qsoripper_core::rig_control::RigControlProviderErrorKind::Disabled
                {
                    Status::failed_precondition("Rig control is disabled.")
                } else {
                    Status::unavailable("Tune failed. Check transmit, split, frequency and mode.")
                }
            })?;
        Ok(Response::new(TuneSpotResponse {
            frequency_hz: selected.frequency_hz,
            radio_mode: context.radio_mode,
        }))
    }

    async fn get_dx_spots(
        &self,
        r: Request<GetDxSpotsRequest>,
    ) -> Result<Response<GetDxSpotsResponse>, Status> {
        let q = SpotQuery::new(
            r.into_inner().filter,
            &[SpotSource::DxCluster, SpotSource::DxWeb],
        )
        .map_err(Status::invalid_argument)?;
        Ok(Response::new(GetDxSpotsResponse {
            snapshot: Some(self.snapshot(&q).await),
        }))
    }
    async fn get_pota_spots(
        &self,
        r: Request<GetPotaSpotsRequest>,
    ) -> Result<Response<GetPotaSpotsResponse>, Status> {
        let q = SpotQuery::new(r.into_inner().filter, &[SpotSource::Pota])
            .map_err(Status::invalid_argument)?;
        Ok(Response::new(GetPotaSpotsResponse {
            snapshot: Some(self.snapshot(&q).await),
        }))
    }
    async fn get_sota_spots(
        &self,
        r: Request<GetSotaSpotsRequest>,
    ) -> Result<Response<GetSotaSpotsResponse>, Status> {
        let q = SpotQuery::new(r.into_inner().filter, &[SpotSource::Sota])
            .map_err(Status::invalid_argument)?;
        Ok(Response::new(GetSotaSpotsResponse {
            snapshot: Some(self.snapshot(&q).await),
        }))
    }
    async fn get_spots(
        &self,
        r: Request<GetSpotsRequest>,
    ) -> Result<Response<GetSpotsResponse>, Status> {
        let q = SpotQuery::new(r.into_inner().filter, &[]).map_err(Status::invalid_argument)?;
        Ok(Response::new(GetSpotsResponse {
            snapshot: Some(self.snapshot(&q).await),
        }))
    }
    async fn get_spot_feed_status(
        &self,
        _: Request<GetSpotFeedStatusRequest>,
    ) -> Result<Response<GetSpotFeedStatusResponse>, Status> {
        Ok(Response::new(GetSpotFeedStatusResponse {
            feeds: self.monitor.feeds(),
        }))
    }

    type StreamSpotsStream = ReceiverStream<Result<StreamSpotsResponse, Status>>;
    async fn stream_spots(
        &self,
        r: Request<StreamSpotsRequest>,
    ) -> Result<Response<Self::StreamSpotsStream>, Status> {
        let q = SpotQuery::new(r.into_inner().filter, &[]).map_err(Status::invalid_argument)?;
        let mut changes = self.monitor.subscribe();
        let service = self.clone();
        let (tx, rx) = mpsc::channel(1);
        tokio::spawn(async move {
            loop {
                let Ok(permit) = tx.reserve().await else {
                    break;
                };
                changes.borrow_and_update();
                permit.send(Ok(StreamSpotsResponse {
                    snapshot: Some(service.snapshot(&q).await),
                }));
                tokio::select! {
                    ()=tx.closed()=>break,
                    _=changes.changed()=>tokio::time::sleep(Duration::from_millis(250)).await,
                    ()=tokio::time::sleep(Duration::from_secs(15))=>{},
                }
            }
        });
        Ok(Response::new(ReceiverStream::new(rx)))
    }
}
