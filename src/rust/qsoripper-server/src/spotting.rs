use crate::{activity::station_origin, RuntimeConfigManager};
use qsoripper_core::{
    proto::qsoripper::{
        domain::SpotSource,
        services::{
            spotting_service_server::{SpottingService, SpottingServiceServer},
            GetDxSpotsRequest, GetDxSpotsResponse, GetPotaSpotsRequest, GetPotaSpotsResponse,
            GetSotaSpotsRequest, GetSotaSpotsResponse, GetSpotFeedStatusRequest,
            GetSpotFeedStatusResponse, GetSpotsRequest, GetSpotsResponse, SpotSnapshot,
            StreamSpotsRequest, StreamSpotsResponse,
        },
    },
    spotting::{SpotMonitor, SpotQuery},
};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

#[derive(Clone)]
pub(crate) struct Service {
    runtime: Arc<RuntimeConfigManager>,
    monitor: Arc<SpotMonitor>,
}

pub(crate) fn service(runtime: Arc<RuntimeConfigManager>) -> SpottingServiceServer<Service> {
    SpottingServiceServer::new(Service {
        runtime,
        monitor: Arc::new(SpotMonitor::start()),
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
