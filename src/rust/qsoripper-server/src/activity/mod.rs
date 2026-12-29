//! Offline POTA and SOTA catalogs and temporary operating locations.

#![expect(
    clippy::result_large_err,
    reason = "tonic RPC validation returns Status directly"
)]

mod cache;
mod provider;
mod search;
pub(crate) use search::station_origin;
mod sessions;
#[cfg(test)]
mod tests;

use crate::{runtime_config::RuntimeConfigManager, setup::SetupState};
use cache::Cache;
use qsoripper_core::geodesy::validate_point;
use qsoripper_core::proto::qsoripper::{
    domain::{ActivityLocation, ActivityProgram},
    services::{
        activity_catalog_service_server::ActivityCatalogService, ClearActivityLocationRequest,
        ClearActivityLocationResponse, GetActivityCatalogStatusRequest,
        GetActivityCatalogStatusResponse, LookupActivityRequest, LookupActivityResponse,
        NearbyActivitiesRequest, NearbyActivitiesResponse, RefreshActivityCatalogRequest,
        RefreshActivityCatalogResponse, SearchActivitiesRequest, SearchActivitiesResponse,
        SelectActivityLocationRequest, SelectActivityLocationResponse,
    },
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Semaphore;
use tonic::{Request, Response, Status};

#[derive(Clone)]
pub(crate) struct CatalogService {
    runtime: Arc<RuntimeConfigManager>,
    setup: Arc<SetupState>,
    parks: Arc<Cache>,
    summits: Arc<Cache>,
    queries: Arc<Semaphore>,
}

fn configured_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn limit(value: u32) -> Result<usize, Status> {
    match value {
        0 => Ok(20),
        1..=100 => Ok(value as usize),
        _ => Err(Status::invalid_argument(
            "The result limit cannot exceed 100.",
        )),
    }
}

impl CatalogService {
    pub(crate) fn new(
        config: &Path,
        setup: Arc<SetupState>,
        runtime: Arc<RuntimeConfigManager>,
    ) -> Self {
        let dir = configured_path("QSORIPPER_ACTIVITY_CACHE_DIR")
            .unwrap_or_else(|| config.with_file_name("activity-catalog"));
        Self {
            runtime,
            setup,
            parks: Arc::new(Cache::new(
                ActivityProgram::Pota,
                &dir,
                configured_path("QSORIPPER_POTA_CATALOG_FILE"),
            )),
            summits: Arc::new(Cache::new(
                ActivityProgram::Sota,
                &dir,
                configured_path("QSORIPPER_SOTA_CATALOG_FILE"),
            )),
            queries: Arc::new(Semaphore::new(4)),
        }
    }

    fn cache(&self, program: ActivityProgram) -> Result<&Arc<Cache>, Status> {
        match program {
            ActivityProgram::Pota => Ok(&self.parks),
            ActivityProgram::Sota => Ok(&self.summits),
            ActivityProgram::Unspecified => Err(Status::invalid_argument("Select POTA or SOTA.")),
        }
    }

    async fn lookup(
        &self,
        program: ActivityProgram,
        reference: &str,
    ) -> Result<Option<ActivityLocation>, Status> {
        let cache = self.cache(program)?;
        if reference.len() > 64 || !provider::valid_reference(program, reference.trim_ascii()) {
            return Err(Status::invalid_argument("Invalid activity reference."));
        }
        Ok(cache
            .index()
            .await
            .and_then(|index| index.lookup(&reference.trim_ascii().to_ascii_uppercase())))
    }

    async fn query<T: Send + 'static>(
        &self,
        program: ActivityProgram,
        search: impl FnOnce(&search::Index) -> Vec<T> + Send + 'static,
    ) -> Result<Vec<T>, Status> {
        let Some(index) = self.cache(program)?.index().await else {
            return Ok(Vec::new());
        };
        let slot = self
            .queries
            .clone()
            .try_acquire_owned()
            .map_err(|_| Status::resource_exhausted("The activity catalog is busy."))?;
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            search(&index)
        })
        .await
        .map_err(|_| Status::internal("Activity search failed."))
    }
}

#[tonic::async_trait]
impl ActivityCatalogService for CatalogService {
    async fn get_activity_catalog_status(
        &self,
        request: Request<GetActivityCatalogStatusRequest>,
    ) -> Result<Response<GetActivityCatalogStatusResponse>, Status> {
        let status = self.cache(request.get_ref().program())?.status().await;
        Ok(Response::new(GetActivityCatalogStatusResponse {
            status: Some(status),
        }))
    }

    async fn refresh_activity_catalog(
        &self,
        request: Request<RefreshActivityCatalogRequest>,
    ) -> Result<Response<RefreshActivityCatalogResponse>, Status> {
        let cache = self.cache(request.get_ref().program())?.clone();
        // A disconnected caller must not leave memory behind the new disk snapshot.
        let status = tokio::spawn(async move { cache.refresh().await })
            .await
            .map_err(|_| Status::internal("Activity refresh failed."))?;
        Ok(Response::new(RefreshActivityCatalogResponse {
            status: Some(status),
        }))
    }

    async fn lookup_activity(
        &self,
        request: Request<LookupActivityRequest>,
    ) -> Result<Response<LookupActivityResponse>, Status> {
        let r = request.into_inner();
        let location = self.lookup(r.program(), &r.reference).await?;
        Ok(Response::new(LookupActivityResponse { location }))
    }

    async fn search_activities(
        &self,
        request: Request<SearchActivitiesRequest>,
    ) -> Result<Response<SearchActivitiesResponse>, Status> {
        let r = request.into_inner();
        let count = limit(r.limit)?;
        if r.query.len() > 128 || r.query.trim().is_empty() || r.query.chars().any(char::is_control)
        {
            return Err(Status::invalid_argument(
                "Use 1 to 128 bytes of search text.",
            ));
        }
        let locations = self
            .query(r.program(), move |index| {
                index.search(r.query.trim(), count)
            })
            .await?;
        Ok(Response::new(SearchActivitiesResponse { locations }))
    }

    async fn nearby_activities(
        &self,
        request: Request<NearbyActivitiesRequest>,
    ) -> Result<Response<NearbyActivitiesResponse>, Status> {
        let r = request.into_inner();
        let count = limit(r.limit)?;
        let radius = r.radius_km.unwrap_or(100.0);
        if !(radius > 0.0 && radius <= 1000.0) {
            return Err(Status::invalid_argument(
                "The radius must be positive and at most 1000 km.",
            ));
        }
        let origin = if let Some(point) = r.origin {
            point
        } else {
            self.runtime
                .effective_station_profile()
                .await
                .as_ref()
                .and_then(search::station_origin)
                .ok_or_else(|| {
                    Status::failed_precondition("Specify an origin or a station location.")
                })?
        };
        validate_point(&origin)
            .map_err(|_| Status::invalid_argument("Invalid origin coordinates."))?;
        let results = self
            .query(r.program(), move |index| {
                index.nearby(&origin, radius, count)
            })
            .await?;
        Ok(Response::new(NearbyActivitiesResponse { results }))
    }

    async fn select_activity_location(
        &self,
        request: Request<SelectActivityLocationRequest>,
    ) -> Result<Response<SelectActivityLocationResponse>, Status> {
        let r = request.into_inner();
        let location = self
            .lookup(r.program(), &r.reference)
            .await?
            .ok_or_else(|| Status::not_found("No matching activity in the local catalog."))?;
        if location.coordinates.is_none() {
            return Err(Status::failed_precondition(
                "The activity has no valid coordinates.",
            ));
        }
        self.runtime
            .select_activity(Some(location))
            .await
            .map_err(Status::failed_precondition)?;
        let context = self.setup.active_station_context(&self.runtime).await;
        Ok(Response::new(SelectActivityLocationResponse {
            context: Some(context),
        }))
    }

    async fn clear_activity_location(
        &self,
        _: Request<ClearActivityLocationRequest>,
    ) -> Result<Response<ClearActivityLocationResponse>, Status> {
        self.runtime
            .select_activity(None)
            .await
            .map_err(Status::failed_precondition)?;
        let context = self.setup.active_station_context(&self.runtime).await;
        Ok(Response::new(ClearActivityLocationResponse {
            context: Some(context),
        }))
    }
}
