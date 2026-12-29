//! The session service shares the local catalogs with `ActivityCatalogService`.

use super::CatalogService;
use qsoripper_core::adif::serialize_adi_qsos;
use qsoripper_core::application::activation::{normalize_start, ActivationError};
use qsoripper_core::proto::qsoripper::domain::QsoRecord;
use qsoripper_core::proto::qsoripper::services::{
    activation_service_server::ActivationService, AdifChunk, ExportActivationAdifRequest,
    ExportActivationAdifResponse, GetActivationRequest, GetActivationResponse,
    GetActiveActivationRequest, GetActiveActivationResponse, ListActivationQsosRequest,
    ListActivationQsosResponse, ListActivationsRequest, ListActivationsResponse,
    ResumeActivationRequest, ResumeActivationResponse, SetQsoActivationRequest,
    SetQsoActivationResponse, StartActivationRequest, StartActivationResponse,
    StopActivationRequest, StopActivationResponse,
};
use qsoripper_core::storage::{DeletedRecordsFilter, QsoListQuery, QsoSortOrder};
use std::pin::Pin;
use tokio_stream::Stream;
use tonic::{Request, Response, Status};

fn status(error: ActivationError) -> Status {
    match error {
        ActivationError::Invalid(message) => Status::invalid_argument(message),
        ActivationError::NotFound => Status::not_found(error.to_string()),
        ActivationError::Conflict => Status::already_exists(error.to_string()),
        ActivationError::Changed => Status::aborted(error.to_string()),
        ActivationError::Precondition(message) => Status::failed_precondition(message),
        ActivationError::Storage(error) => crate::map_storage_error(error),
    }
}

fn page(limit: u32, offset: u32) -> Result<u32, Status> {
    if limit > 500 || offset > i32::MAX as u32 {
        return Err(Status::invalid_argument(
            "Use a limit at most 500 and a 32-bit signed offset.",
        ));
    }
    Ok(if limit == 0 { 100 } else { limit })
}

impl CatalogService {
    async fn session_qsos(
        &self,
        session_id: &str,
        limit: Option<u32>,
        offset: u32,
        include_deleted: bool,
    ) -> Result<Vec<QsoRecord>, Status> {
        let log = self.runtime.logbook_engine().await;
        let session = log.activation(session_id).await.map_err(status)?;
        let query = QsoListQuery {
            activation_session_id: Some(session.session_id),
            sort: QsoSortOrder::OldestFirst,
            deleted_filter: if include_deleted {
                DeletedRecordsFilter::All
            } else {
                DeletedRecordsFilter::ActiveOnly
            },
            limit,
            offset,
            ..Default::default()
        };
        log.list_qsos(&query)
            .await
            .map_err(crate::map_logbook_error)
    }
}

#[tonic::async_trait]
impl ActivationService for CatalogService {
    type ListActivationQsosStream =
        Pin<Box<dyn Stream<Item = Result<ListActivationQsosResponse, Status>> + Send>>;
    type ExportActivationAdifStream =
        Pin<Box<dyn Stream<Item = Result<ExportActivationAdifResponse, Status>> + Send>>;

    async fn start_activation(
        &self,
        request: Request<StartActivationRequest>,
    ) -> Result<Response<StartActivationResponse>, Status> {
        let mut request = request.into_inner();
        normalize_start(&mut request).map_err(status)?;
        let site = self
            .lookup(
                request.program(),
                request
                    .references
                    .first()
                    .ok_or_else(|| Status::invalid_argument("Specify a reference."))?,
            )
            .await?;
        let session = self
            .runtime
            .start_activation(request, site)
            .await
            .map_err(status)?;
        Ok(Response::new(StartActivationResponse {
            session: Some(session),
        }))
    }

    async fn stop_activation(
        &self,
        request: Request<StopActivationRequest>,
    ) -> Result<Response<StopActivationResponse>, Status> {
        let r = request.into_inner();
        let session = self
            .runtime
            .transition_activation(&r.session_id, r.expected_revision, false)
            .await
            .map_err(status)?;
        Ok(Response::new(StopActivationResponse {
            session: Some(session),
        }))
    }

    async fn resume_activation(
        &self,
        request: Request<ResumeActivationRequest>,
    ) -> Result<Response<ResumeActivationResponse>, Status> {
        let r = request.into_inner();
        let session = self
            .runtime
            .transition_activation(&r.session_id, r.expected_revision, true)
            .await
            .map_err(status)?;
        Ok(Response::new(ResumeActivationResponse {
            session: Some(session),
        }))
    }

    async fn get_active_activation(
        &self,
        _: Request<GetActiveActivationRequest>,
    ) -> Result<Response<GetActiveActivationResponse>, Status> {
        let (session, qso_count) = self
            .runtime
            .active_activation()
            .await
            .map_err(crate::map_storage_error)?
            .unzip();
        Ok(Response::new(GetActiveActivationResponse {
            session,
            qso_count,
        }))
    }

    async fn get_activation(
        &self,
        request: Request<GetActivationRequest>,
    ) -> Result<Response<GetActivationResponse>, Status> {
        let log = self.runtime.logbook_engine().await;
        let session = log
            .activation(&request.into_inner().session_id)
            .await
            .map_err(status)?;
        let count = log
            .activations()
            .map_err(crate::map_storage_error)?
            .qso_count(&session.session_id)
            .await
            .map_err(crate::map_storage_error)?;
        Ok(Response::new(GetActivationResponse {
            session: Some(session),
            qso_count: Some(count),
        }))
    }

    async fn list_activations(
        &self,
        request: Request<ListActivationsRequest>,
    ) -> Result<Response<ListActivationsResponse>, Status> {
        let r = request.into_inner();
        let limit = page(r.limit, r.offset)?;
        let log = self.runtime.logbook_engine().await;
        let sessions = log
            .activations()
            .map_err(crate::map_storage_error)?
            .list(limit, r.offset)
            .await
            .map_err(crate::map_storage_error)?;
        Ok(Response::new(ListActivationsResponse { sessions }))
    }

    async fn set_qso_activation(
        &self,
        request: Request<SetQsoActivationRequest>,
    ) -> Result<Response<SetQsoActivationResponse>, Status> {
        let log = self.runtime.logbook_engine().await;
        let qso = log
            .set_qso_activation(request.into_inner())
            .await
            .map_err(status)?;
        Ok(Response::new(SetQsoActivationResponse { qso: Some(qso) }))
    }

    async fn list_activation_qsos(
        &self,
        request: Request<ListActivationQsosRequest>,
    ) -> Result<Response<Self::ListActivationQsosStream>, Status> {
        let r = request.into_inner();
        let limit = page(r.limit, r.offset)?;
        let rows = self
            .session_qsos(&r.session_id, Some(limit), r.offset, r.include_deleted)
            .await?;
        Ok(Response::new(Box::pin(tokio_stream::iter(
            rows.into_iter()
                .map(|qso| Ok(ListActivationQsosResponse { qso: Some(qso) })),
        ))))
    }

    async fn export_activation_adif(
        &self,
        request: Request<ExportActivationAdifRequest>,
    ) -> Result<Response<Self::ExportActivationAdifStream>, Status> {
        let r = request.into_inner();
        let rows = self.session_qsos(&r.session_id, None, 0, false).await?;
        let bytes = serialize_adi_qsos(&rows, r.include_header);
        let chunks = (0..bytes.len())
            .step_by(crate::ADIF_CHUNK_SIZE)
            .map(move |start| {
                let end = (start + crate::ADIF_CHUNK_SIZE).min(bytes.len());
                Ok(ExportActivationAdifResponse {
                    chunk: Some(AdifChunk {
                        data: bytes
                            .get(start..end)
                            .ok_or_else(|| Status::internal("Invalid export chunk."))?
                            .to_vec(),
                    }),
                })
            });
        Ok(Response::new(Box::pin(tokio_stream::iter(chunks))))
    }
}
