//! ARRL Logbook of the World adapters and synchronization workflow.

mod report;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use prost_types::Timestamp;
use reqwest::{Client, Url};
use tempfile::TempDir;
use time::OffsetDateTime;
use tokio::process::Command;

use crate::adif::serialize_adi_qsos;
use crate::application::enrichment_backfill::fill_string;
use crate::proto::qsoripper::domain::{LotwSyncStatus, QslStatus, QsoRecord, StationProfile};
use crate::storage::{
    CreateSyncProvider, DeletedRecordsFilter, LogbookStore, QsoListQuery, QsoSortOrder,
    StorageError,
};

const DEFAULT_REPORT_URL: &str = "https://lotw.arrl.org/lotwuser/lotwreport.adi";
const MATCH_TOLERANCE_SECONDS: i64 = 30 * 60;
// Without this date LoTW can reuse a previous account query, even for a different log.
const INITIAL_QSL_DATE: &str = "1970-01-01";

/// Configuration for TQSL upload and `LoTW` confirmation download.
#[derive(Clone)]
pub struct LotwConfig {
    /// `LoTW` account name used by the report endpoint.
    pub username: String,
    /// `LoTW` website password used by the report endpoint.
    pub password: String,
    /// TQSL executable path or command name.
    pub tqsl_path: PathBuf,
    /// Existing TQSL station location name.
    pub station_location: String,
    /// Optional TQSL certificate passphrase.
    pub certificate_password: Option<String>,
    /// Confirmation report endpoint.
    pub report_url: Url,
    /// Network and process timeout.
    pub timeout: Duration,
    upload: bool,
    download: bool,
}

impl std::fmt::Debug for LotwConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LotwConfig")
            .field("upload", &self.upload)
            .field("download", &self.download)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl LotwConfig {
    /// Create a validated `LoTW` configuration with the production report endpoint.
    ///
    /// # Errors
    ///
    /// Returns an error when a required value is empty or the report URL is invalid.
    pub fn new(
        username: impl Into<String>,
        password: impl Into<String>,
        tqsl_path: impl Into<PathBuf>,
        station_location: impl Into<String>,
    ) -> Result<Self, LotwError> {
        Self::for_sync(username, password, tqsl_path, station_location, true, true)
    }

    /// Validate only the settings required by the enabled phases.
    ///
    /// # Errors
    ///
    /// Returns a configuration error for missing settings or an empty request.
    pub fn for_sync(
        username: impl Into<String>,
        password: impl Into<String>,
        tqsl_path: impl Into<PathBuf>,
        station_location: impl Into<String>,
        upload: bool,
        download: bool,
    ) -> Result<Self, LotwError> {
        let config = Self {
            upload,
            download,
            username: username.into(),
            password: password.into(),
            tqsl_path: tqsl_path.into(),
            station_location: station_location.into(),
            certificate_password: None,
            report_url: Url::parse(DEFAULT_REPORT_URL)
                .map_err(|error| LotwError::Configuration(error.to_string()))?,
            timeout: Duration::from_secs(60),
        };
        config.validate()?;
        Ok(config)
    }

    /// Set an alternate report URL, primarily for local integration tests.
    ///
    /// # Errors
    ///
    /// Returns an error when the supplied URL is invalid.
    pub fn with_report_url(mut self, report_url: &str) -> Result<Self, LotwError> {
        self.report_url = Url::parse(report_url)
            .map_err(|_| LotwError::Configuration("Invalid LoTW report URL.".into()))?;
        self.validate()?;
        Ok(self)
    }

    /// Set the optional TQSL certificate passphrase.
    #[must_use]
    pub fn with_certificate_password(mut self, password: Option<String>) -> Self {
        self.certificate_password = password.filter(|value| !value.is_empty());
        self
    }

    /// Set the timeout used for report requests and TQSL execution.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn validate(&self) -> Result<(), LotwError> {
        if !self.upload && !self.download {
            return Err(LotwError::Configuration(
                "Select upload or download.".into(),
            ));
        }
        if self.download && self.username.trim().is_empty() {
            return Err(LotwError::Configuration(
                "LoTW username is not configured.".to_string(),
            ));
        }
        if self.download && self.password.trim().is_empty() {
            return Err(LotwError::Configuration(
                "LoTW password is not configured.".to_string(),
            ));
        }
        let url = &self.report_url;
        let local_http = url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if self.download
            && ((!local_http && url.scheme() != "https")
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some())
        {
            return Err(LotwError::Configuration(
                "Use an HTTPS LoTW report URL without credentials or query parameters.".into(),
            ));
        }
        if self.upload && self.tqsl_path.as_os_str().is_empty() {
            return Err(LotwError::Configuration(
                "TQSL executable is not configured.".to_string(),
            ));
        }
        if self.upload && self.station_location.trim().is_empty() {
            return Err(LotwError::Configuration(
                "TQSL station location is not configured.".to_string(),
            ));
        }
        Ok(())
    }
}

/// A parsed `LoTW` confirmation report and its incremental high-water value.
#[derive(Debug, Clone, Default)]
pub struct LotwReport {
    /// Confirmation QSO records returned by `LoTW`.
    pub confirmations: Vec<QsoRecord>,
    /// `APP_LoTW_LASTQSL` header value, when present.
    pub high_water: Option<String>,
}

impl LotwReport {
    fn validate(self) -> Result<Self, LotwError> {
        if !self.confirmations.iter().all(positive_confirmation) {
            return Err(LotwError::Adif(
                "The report contains an unconfirmed QSO.".into(),
            ));
        }
        Ok(self)
    }
}

// ARRL reports QSL_RCVD. Older exports use LOTW_QSL_RCVD. A negative value wins.
fn positive_confirmation(qso: &QsoRecord) -> bool {
    let card = QslStatus::try_from(qso.qsl_received_status);
    let lotw = QslStatus::try_from(qso.lotw_received_status);
    matches!(card, Ok(QslStatus::Yes | QslStatus::Unspecified))
        && matches!(lotw, Ok(QslStatus::Yes | QslStatus::Unspecified))
        && qso.lotw_received != Some(false)
        && (card == Ok(QslStatus::Yes)
            || lotw == Ok(QslStatus::Yes)
            || qso.lotw_received == Some(true))
}

/// Result of one TQSL upload process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LotwUploadResult {
    /// Number of QSO records submitted to TQSL.
    pub submitted: u32,
}

/// Aggregate outcome from one `LoTW` synchronization cycle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LotwSyncResult {
    /// Number of records considered by the sync.
    pub total_records: u32,
    /// Number of records processed by upload or download.
    pub processed_records: u32,
    /// Number of local records submitted successfully through TQSL.
    pub uploaded_records: u32,
    /// Number of local records updated from `LoTW` confirmations.
    pub confirmed_records: u32,
    /// Number of downloaded confirmations without a local match.
    pub unmatched_records: u32,
    /// Number of downloaded confirmations with ambiguous local matches.
    pub conflict_records: u32,
    /// Number of records affected by an error.
    pub error_records: u32,
    /// Confirmation high-water value saved after the run.
    pub confirmation_high_water: Option<String>,
    /// Safe error summary that does not include credentials.
    pub error_summary: Option<String>,
}

/// Errors produced by `LoTW` adapters and synchronization.
#[derive(Debug, thiserror::Error)]
pub enum LotwError {
    /// A required configuration value is invalid or missing.
    #[error("{0}")]
    Configuration(String),
    /// A network operation failed.
    #[error("LoTW network request failed: {0}")]
    Network(String),
    /// The report endpoint rejected the configured credentials.
    #[error("LoTW authentication failed.")]
    Authentication,
    /// The report endpoint returned an unsuccessful status.
    #[error("LoTW report request returned HTTP {0}.")]
    HttpStatus(u16),
    /// The report ADIF could not be parsed.
    #[error("LoTW report ADIF is invalid: {0}")]
    Adif(String),
    /// A local temporary-file operation failed.
    #[error("LoTW staging failed. Check the temporary folder.")]
    Io(#[from] std::io::Error),
    /// TQSL did not complete before the configured timeout.
    #[error("TQSL timed out. Review the upload before you retry.")]
    TqslTimeout,
    /// The signer did not start or reported that no records were processed.
    #[error("{0}")]
    NotSent(&'static str),
    /// TQSL returned a failure status.
    #[error("TQSL upload failed. {0}")]
    Tqsl(String),
    /// Local QSO persistence failed.
    #[error("LoTW storage operation failed: {0}")]
    Storage(#[from] StorageError),
}

impl LotwError {
    fn upload_completion(&self) -> crate::storage::UploadCompletion {
        use crate::storage::UploadCompletion;
        match self {
            Self::NotSent(_) | Self::Io(_) => UploadCompletion::LotwNotSent,
            _ => UploadCompletion::Unknown,
        }
    }
}

fn station_matches(qso: &QsoRecord, profile: &StationProfile) -> bool {
    let call = profile.station_callsign.trim();
    if call.is_empty() || !qso.station_callsign.trim().eq_ignore_ascii_case(call) {
        return false;
    }
    let Some(saved) = &qso.station_snapshot else {
        return true;
    };
    let here = profile
        .grid
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    let there = saved
        .grid
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    (saved.station_callsign.is_empty() || saved.station_callsign.trim().eq_ignore_ascii_case(call))
        && (here.starts_with(&there) || there.starts_with(&here))
        && saved.dxcc.zip(profile.dxcc).is_none_or(|(a, b)| a == b)
        && compatible_field(saved.state.as_deref(), profile.state.as_deref())
        && compatible_field(saved.county.as_deref(), profile.county.as_deref())
}

fn compatible_field(saved: Option<&str>, active: Option<&str>) -> bool {
    saved.zip(active).is_none_or(|(a, b)| {
        a.trim().is_empty() || b.trim().is_empty() || a.trim().eq_ignore_ascii_case(b.trim())
    })
}

const WRONG_STATION: &str = "Check the station callsign and location before LoTW upload.";

/// Testable boundary for `LoTW` upload and confirmation report operations.
#[tonic::async_trait]
pub trait LotwApi: Send + Sync {
    /// Check the current station before reserving a QSO for upload.
    fn accepts_station(&self, _qso: &QsoRecord) -> bool {
        true
    }

    /// Sign and upload the supplied QSO records with TQSL.
    async fn upload_qsos(&self, qsos: &[QsoRecord]) -> Result<LotwUploadResult, LotwError>;

    /// Download confirmed QSOs after the optional `LoTW` high-water value.
    async fn fetch_confirmations(&self, since: Option<&str>) -> Result<LotwReport, LotwError>;
}

/// Production `LoTW` adapter that invokes TQSL and calls the `LoTW` report endpoint.
pub struct LotwClient {
    config: LotwConfig,
    http_client: Client,
    station: Option<StationProfile>,
}

impl LotwClient {
    /// Build a production `LoTW` adapter.
    ///
    /// # Errors
    ///
    /// Returns an error when the HTTP client cannot be configured.
    pub fn new(config: LotwConfig) -> Result<Self, LotwError> {
        config.validate()?;
        let http_client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(config.timeout)
            .build()
            .map_err(|error| LotwError::Network(error.without_url().to_string()))?;
        Ok(Self {
            config,
            http_client,
            station: None,
        })
    }

    /// Bind uploads to the effective station at the start of this sync.
    #[must_use]
    pub fn with_upload_station(mut self, station: Option<StationProfile>) -> Self {
        self.station = station;
        self
    }

    async fn run_tqsl(&self, input_path: &Path) -> Result<(), LotwError> {
        let mut command = Command::new(&self.config.tqsl_path);
        command
            .env_remove("QSORIPPER_LOTW_PASSWORD")
            .env_remove("QSORIPPER_LOTW_CERTIFICATE_PASSWORD")
            .arg("-a")
            .arg("compliant")
            .arg("-d")
            .arg("-l")
            .arg(&self.config.station_location);
        if let Some(password) = self.config.certificate_password.as_deref() {
            command.arg("-p").arg(password);
        }
        command
            .arg("-u")
            .arg(input_path)
            .arg("-x")
            .stdin(std::process::Stdio::null())
            // Signer output can include the command line or contact data.
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);

        let mut signer = command
            .spawn()
            .map_err(|_| LotwError::NotSent("TQSL did not start."))?;
        let status = tokio::time::timeout(self.config.timeout, signer.wait())
            .await
            .map_err(|_| LotwError::TqslTimeout)?;
        tqsl_result(status.ok().and_then(|status| status.code()))
    }
}

#[tonic::async_trait]
impl LotwApi for LotwClient {
    fn accepts_station(&self, qso: &QsoRecord) -> bool {
        self.config.upload
            && self
                .station
                .as_ref()
                .is_some_and(|station| station_matches(qso, station))
    }

    async fn upload_qsos(&self, qsos: &[QsoRecord]) -> Result<LotwUploadResult, LotwError> {
        if qsos.is_empty() {
            return Ok(LotwUploadResult::default());
        }

        if qsos.iter().any(|qso| {
            !self.accepts_station(qso)
                || !crate::storage::upload_is_eligible(qso, CreateSyncProvider::Lotw)
        }) {
            return Err(LotwError::NotSent(WRONG_STATION));
        }
        let staging = TempDir::new()?;
        let input_path = staging.path().join("qsoripper-lotw-upload.adi");
        std::fs::write(&input_path, serialize_adi_qsos(qsos, true))?;
        self.run_tqsl(&input_path).await?;

        Ok(LotwUploadResult {
            submitted: saturating_u32(qsos.len()),
        })
    }

    async fn fetch_confirmations(&self, since: Option<&str>) -> Result<LotwReport, LotwError> {
        if !self.config.download {
            return Err(LotwError::Configuration(
                "LoTW download is disabled.".into(),
            ));
        }
        let mut query = vec![
            ("login", self.config.username.as_str()),
            ("password", self.config.password.as_str()),
            ("qso_query", "1"),
            ("qso_qsl", "yes"),
            ("qso_qsldetail", "yes"),
            ("qso_mydetail", "yes"),
            ("qso_withown", "yes"),
        ];
        if let Some(value) = since.filter(|value| !value.trim().is_empty()) {
            query.push(("qso_qslsince", value));
        }

        let response = self
            .http_client
            .get(self.config.report_url.clone())
            .query(&query)
            .send()
            .await
            .map_err(|error| LotwError::Network(error.without_url().to_string()))?;
        if !response.status().is_success() {
            return Err(LotwError::HttpStatus(response.status().as_u16()));
        }

        let payload = response
            .bytes()
            .await
            .map_err(|error| LotwError::Network(error.without_url().to_string()))?;
        let text = String::from_utf8_lossy(&payload);
        if looks_like_authentication_failure(&text) {
            return Err(LotwError::Authentication);
        }

        LotwReport::parse(&payload).await
    }
}

/// Execute one `LoTW` upload and confirmation-download cycle.
///
/// # Errors
///
/// Returns an error only when local storage cannot be loaded. Adapter failures are
/// returned in the result so one failed phase does not prevent the other phase.
pub async fn execute_sync(
    api: &dyn LotwApi,
    store: &dyn LogbookStore,
    full_sync: bool,
    upload: bool,
    download: bool,
) -> Result<LotwSyncResult, LotwError> {
    let local_qsos = store
        .list_qsos(&QsoListQuery {
            sort: QsoSortOrder::OldestFirst,
            deleted_filter: DeletedRecordsFilter::ActiveOnly,
            ..QsoListQuery::default()
        })
        .await?;
    let mut result = LotwSyncResult {
        total_records: saturating_u32(local_qsos.len()),
        ..LotwSyncResult::default()
    };
    let mut errors = Vec::new();

    if upload {
        upload_pending_qsos(api, store, &local_qsos, &mut result, &mut errors).await?;
    }

    if download {
        let mut metadata = store.get_sync_metadata().await?;
        let since = metadata
            .lotw_last_qsl
            .as_deref()
            .filter(|value| !full_sync && report::valid_watermark(value))
            .unwrap_or(INITIAL_QSL_DATE);
        result
            .confirmation_high_water
            .clone_from(&metadata.lotw_last_qsl);
        match api
            .fetch_confirmations(Some(since))
            .await
            .and_then(LotwReport::validate)
        {
            Ok(report) => {
                result.confirmation_high_water = report
                    .high_water
                    .clone()
                    .or_else(|| metadata.lotw_last_qsl.clone());
                result.processed_records = result
                    .processed_records
                    .saturating_add(saturating_u32(report.confirmations.len()));
                // A full download must not scan the entire log for each confirmation.
                let mut by_call: HashMap<String, Vec<&QsoRecord>> = HashMap::new();
                if !report.confirmations.is_empty() {
                    for local in &local_qsos {
                        by_call
                            .entry(local.worked_callsign.to_ascii_uppercase())
                            .or_default()
                            .push(local);
                    }
                }
                for confirmation in &report.confirmations {
                    let candidates =
                        by_call.get(&confirmation.worked_callsign.to_ascii_uppercase());
                    let matches = find_confirmation_matches(
                        confirmation,
                        candidates.into_iter().flatten().copied(),
                    );
                    match matches.as_slice() {
                        [] => {
                            result.unmatched_records = result.unmatched_records.saturating_add(1);
                        }
                        [local] => {
                            let count = match apply_confirmation(store, local, confirmation, false)
                                .await?
                            {
                                ConfirmationResult::Confirmed => &mut result.confirmed_records,
                                ConfirmationResult::Unmatched => &mut result.unmatched_records,
                                ConfirmationResult::Conflict => &mut result.conflict_records,
                            };
                            *count = count.saturating_add(1);
                        }
                        many => {
                            result.conflict_records = result.conflict_records.saturating_add(1);
                            for local in many {
                                apply_confirmation(store, local, confirmation, true).await?;
                            }
                        }
                    }
                }

                metadata.lotw_last_sync = Some(timestamp_now());
                metadata
                    .lotw_last_qsl
                    .clone_from(&result.confirmation_high_water);
                store
                    .update_provider_metadata(CreateSyncProvider::Lotw, &metadata)
                    .await?;
            }
            Err(error) => {
                result.error_records = result.error_records.saturating_add(1);
                errors.push(error.to_string());
            }
        }
    }

    if !errors.is_empty() {
        result.error_summary = Some(errors.join(" "));
    }
    Ok(result)
}

async fn upload_pending_qsos(
    api: &dyn LotwApi,
    store: &dyn LogbookStore,
    local_qsos: &[QsoRecord],
    result: &mut LotwSyncResult,
    errors: &mut Vec<String>,
) -> Result<(), LotwError> {
    let (claims, _leases) = pending_uploads(api, store, local_qsos, result, errors).await?;
    if claims.is_empty() {
        return Ok(());
    }
    let pending = claims
        .iter()
        .map(|claim| claim.attempted_qso.clone())
        .collect::<Vec<_>>();
    match api.upload_qsos(&pending).await {
        Ok(upload_result) if upload_result.submitted == saturating_u32(pending.len()) => {
            result.uploaded_records = upload_result.submitted;
            result.processed_records = result
                .processed_records
                .saturating_add(upload_result.submitted);
            for claim in &claims {
                if !store
                    .complete_upload_claim(
                        claim,
                        crate::storage::UploadCompletion::Succeeded { qrz_logid: None },
                        None,
                    )
                    .await?
                {
                    errors.push("A LoTW upload result could not be recorded.".to_string());
                    result.error_records = result.error_records.saturating_add(1);
                }
            }
        }
        outcome => {
            result.error_records = result
                .error_records
                .saturating_add(saturating_u32(pending.len()));
            let completion = outcome.as_ref().err().map_or(
                crate::storage::UploadCompletion::Unknown,
                LotwError::upload_completion,
            );
            for claim in &claims {
                store
                    .complete_upload_claim(claim, completion.clone(), None)
                    .await?;
            }
            errors.push(match outcome {
                Ok(_) => "LoTW did not confirm every submitted QSO.".to_string(),
                Err(error) => error.to_string(),
            });
        }
    }
    Ok(())
}

async fn pending_uploads(
    api: &dyn LotwApi,
    store: &dyn LogbookStore,
    local_qsos: &[QsoRecord],
    result: &mut LotwSyncResult,
    errors: &mut Vec<String>,
) -> Result<(Vec<crate::storage::UploadClaim>, Vec<Box<dyn Send>>), LotwError> {
    let identity = store.logbook_identity().await?;
    let mut candidates = local_qsos
        .iter()
        .filter(|qso| crate::storage::upload_is_eligible(qso, CreateSyncProvider::Lotw))
        .collect::<Vec<_>>();
    candidates.sort_by_key(|qso| {
        crate::storage::upload_lock_stripe(&identity, CreateSyncProvider::Lotw, &qso.local_id)
    });
    let mut pending = Vec::new();
    let mut leases: Vec<Box<dyn Send>> = Vec::new();
    let mut last_stripe = None;
    let mut stripe_available = false;
    let mut station_error = false;
    for qso in candidates {
        if !api.accepts_station(qso) {
            if !station_error {
                errors.push(WRONG_STATION.to_owned());
                station_error = true;
            }
            result.error_records = result.error_records.saturating_add(1);
            continue;
        }
        let stripe =
            crate::storage::upload_lock_stripe(&identity, CreateSyncProvider::Lotw, &qso.local_id);
        if last_stripe != Some(stripe) {
            last_stripe = Some(stripe);
            if let Some(lease) = store
                .try_upload_lease(&qso.local_id, CreateSyncProvider::Lotw)
                .await?
            {
                leases.push(lease);
                stripe_available = true;
            } else {
                stripe_available = false;
            }
        }
        if !stripe_available {
            result.error_records = result.error_records.saturating_add(1);
            errors.push(format!(
                "LoTW upload for {} is in progress.",
                qso.worked_callsign
            ));
            continue;
        }
        if let Some(claim) = store
            .begin_upload_claim(&qso.local_id, CreateSyncProvider::Lotw, None)
            .await?
        {
            pending.push(claim);
        } else {
            result.error_records = result.error_records.saturating_add(1);
            errors.push(format!(
                "LoTW upload for {} has an unresolved prior attempt.",
                qso.worked_callsign
            ));
        }
    }
    Ok((pending, leases))
}

/// Upload one QSO and persist its `LoTW` state for a per-operation sync request.
///
/// # Errors
///
/// Returns an adapter or storage error. The local QSO remains available for retry.
pub async fn upload_single_qso(
    api: &dyn LotwApi,
    store: &dyn LogbookStore,
    snapshot: &QsoRecord,
) -> Result<QsoRecord, LotwError> {
    upload_claimed_qso(api, store, snapshot, None).await
}

/// Upload the original request for an idempotent create operation.
///
/// # Errors
///
/// Returns an error when coordination or the provider operation fails.
pub async fn upload_created_qso(
    api: &dyn LotwApi,
    store: &dyn LogbookStore,
    snapshot: &QsoRecord,
    operation_id: &str,
) -> Result<QsoRecord, LotwError> {
    upload_claimed_qso(api, store, snapshot, Some(operation_id)).await
}

async fn upload_claimed_qso(
    api: &dyn LotwApi,
    store: &dyn LogbookStore,
    snapshot: &QsoRecord,
    operation_id: Option<&str>,
) -> Result<QsoRecord, LotwError> {
    use crate::storage::UploadCompletion;
    let _lease = store
        .try_upload_lease(&snapshot.local_id, CreateSyncProvider::Lotw)
        .await?
        .ok_or_else(|| LotwError::Storage(StorageError::backend("LoTW upload is in progress")))?;
    let Some(claim) = store
        .begin_upload_claim(&snapshot.local_id, CreateSyncProvider::Lotw, operation_id)
        .await?
    else {
        let blocked = store.list_upload_claims().await?.iter().any(|claim| {
            claim.provider == CreateSyncProvider::Lotw
                && claim.attempted_qso.local_id == snapshot.local_id
        });
        let current = store.get_qso(&snapshot.local_id).await?.ok_or_else(|| {
            LotwError::Storage(StorageError::backend("QSO disappeared before LoTW upload"))
        })?;
        if crate::storage::lotw_upload_excluded(&current) {
            return Err(LotwError::Configuration(
                "This QSO excludes LoTW upload.".into(),
            ));
        }
        if !blocked
            && operation_id.is_none()
            && !crate::storage::upload_is_eligible(&current, CreateSyncProvider::Lotw)
        {
            return Ok(current);
        }
        return Err(LotwError::Storage(StorageError::backend(
            "LoTW upload is ineligible or needs reconciliation",
        )));
    };
    match api
        .upload_qsos(std::slice::from_ref(&claim.attempted_qso))
        .await
    {
        Ok(result) if result.submitted == 1 => {
            if !store
                .complete_upload_claim(
                    &claim,
                    UploadCompletion::Succeeded { qrz_logid: None },
                    None,
                )
                .await?
            {
                return Err(LotwError::Storage(StorageError::backend(
                    "LoTW result could not be recorded",
                )));
            }
        }
        outcome => {
            let completion = outcome
                .as_ref()
                .err()
                .map_or(UploadCompletion::Unknown, LotwError::upload_completion);
            store
                .complete_upload_claim(&claim, completion, None)
                .await?;
            return Err(outcome.err().unwrap_or_else(|| {
                LotwError::Storage(StorageError::backend("LoTW did not confirm the upload"))
            }));
        }
    }
    store.get_qso(&snapshot.local_id).await?.ok_or_else(|| {
        LotwError::Storage(StorageError::backend(format!(
            "QSO '{}' disappeared after LoTW upload.",
            snapshot.local_id
        )))
    })
}

enum ConfirmationResult {
    Confirmed,
    Unmatched,
    Conflict,
}

async fn apply_confirmation(
    store: &dyn LogbookStore,
    snapshot: &QsoRecord,
    confirmation: &QsoRecord,
    ambiguous: bool,
) -> Result<ConfirmationResult, LotwError> {
    for _ in 0..3 {
        let Some(current) = store.get_qso(&snapshot.local_id).await? else {
            return Ok(ConfirmationResult::Unmatched);
        };
        // The operator can correct the callsign during the download or a retry.
        if !matches_confirmation(&current, confirmation) {
            return Ok(ConfirmationResult::Unmatched);
        }

        let mut replacement = current.clone();
        let result = if ambiguous {
            replacement.lotw_sync_status = LotwSyncStatus::Conflict.into();
            ConfirmationResult::Conflict
        } else {
            replacement.lotw_received = Some(true);
            replacement.lotw_received_status = QslStatus::Yes.into();
            replacement.lotw_received_date = confirmation
                .lotw_received_date
                .or(confirmation.qsl_received_date)
                .or(current.lotw_received_date);
            replacement.lotw_sync_status = LotwSyncStatus::Confirmed.into();
            merge_confirmation_enrichment(&mut replacement, confirmation);
            ConfirmationResult::Confirmed
        };

        if store
            .update_qso_if_unchanged(&current, &replacement)
            .await?
        {
            return Ok(result);
        }
    }
    Ok(ConfirmationResult::Conflict)
}

fn find_confirmation_matches<'a>(
    confirmation: &QsoRecord,
    local_qsos: impl IntoIterator<Item = &'a QsoRecord>,
) -> Vec<&'a QsoRecord> {
    local_qsos
        .into_iter()
        .filter(|local| matches_confirmation(local, confirmation))
        .collect()
}

fn matches_confirmation(local: &QsoRecord, confirmation: &QsoRecord) -> bool {
    if local.deleted_at.is_some()
        || confirmation.band == 0
        || confirmation.mode == 0
        || local.band != confirmation.band
        || local.mode != confirmation.mode
        || local
            .submode
            .as_deref()
            .zip(confirmation.submode.as_deref())
            .is_some_and(|(a, b)| {
                !a.trim().is_empty()
                    && !b.trim().is_empty()
                    && !a.trim().eq_ignore_ascii_case(b.trim())
            })
        || !local
            .worked_callsign
            .eq_ignore_ascii_case(&confirmation.worked_callsign)
        || confirmation.worked_callsign.trim().is_empty()
    {
        return false;
    }
    let (Some(start), Some(remote)) = (local.utc_timestamp, confirmation.utc_timestamp) else {
        return false;
    };
    let station = report_station_callsign(confirmation);
    !station.is_empty()
        && local.station_callsign.eq_ignore_ascii_case(station)
        && (i128::from(start.seconds) * 1_000_000_000 + i128::from(start.nanos)
            - i128::from(remote.seconds) * 1_000_000_000
            - i128::from(remote.nanos))
        .abs()
            <= i128::from(MATCH_TOLERANCE_SECONDS) * 1_000_000_000
}

fn report_station_callsign(qso: &QsoRecord) -> &str {
    if !qso.station_callsign.trim().is_empty() {
        return qso.station_callsign.trim();
    }
    qso.extra_fields
        .get("APP_LOTW_OWNCALL")
        .map_or("", |value| value.trim())
}

fn merge_confirmation_enrichment(target: &mut QsoRecord, source: &QsoRecord) {
    if fill_string(&mut target.worked_grid, source.worked_grid.as_deref()) {
        target.worked_grid_unverified = crate::domain::activity::needs_worked_location(target);
    }
    fill_string(&mut target.worked_state, source.worked_state.as_deref());
    fill_string(&mut target.worked_county, source.worked_county.as_deref());
    fill_string(&mut target.worked_country, source.worked_country.as_deref());
    for (local, remote) in [
        (&mut target.worked_dxcc, source.worked_dxcc),
        (&mut target.worked_cq_zone, source.worked_cq_zone),
        (&mut target.worked_itu_zone, source.worked_itu_zone),
    ] {
        if local.unwrap_or_default() == 0 && remote.unwrap_or_default() != 0 {
            *local = remote;
        }
    }
}

fn looks_like_authentication_failure(text: &str) -> bool {
    let normalized = text.trim_start().to_ascii_lowercase();
    normalized.starts_with("<!doctype html")
        || normalized.starts_with("<html")
        || (normalized.contains("password") && normalized.contains("invalid"))
        || (normalized.contains("login") && normalized.contains("failed"))
}

fn tqsl_result(code: Option<i32>) -> Result<(), LotwError> {
    match code {
        Some(0) => Ok(()),
        Some(8) => Err(LotwError::NotSent(
            "TQSL processed no contacts. Check duplicates and certificate dates.",
        )),
        Some(code) => Err(LotwError::Tqsl(format!(
            "TQSL returned code {code}. Review the upload before you retry."
        ))),
        None => Err(LotwError::Tqsl(
            "The result is unknown. Review the upload before you retry.".into(),
        )),
    }
}

fn timestamp_now() -> Timestamp {
    crate::utc::to_timestamp(OffsetDateTime::now_utc())
}

fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::{
        find_confirmation_matches, looks_like_authentication_failure,
        merge_confirmation_enrichment, report_station_callsign, tqsl_result, LotwApi, LotwClient,
        LotwConfig, LotwError,
    };
    use crate::proto::qsoripper::domain::{Band, Mode, QsoRecord};
    use prost_types::Timestamp;

    fn qso(station: &str, worked: &str, seconds: i64) -> QsoRecord {
        QsoRecord {
            station_callsign: station.to_string(),
            worked_callsign: worked.to_string(),
            utc_timestamp: Some(Timestamp { seconds, nanos: 0 }),
            band: Band::Band20m.into(),
            mode: Mode::Ft8.into(),
            ..QsoRecord::default()
        }
    }

    #[test]
    fn confirmation_match_uses_station_call_and_thirty_minute_tolerance() {
        let local = vec![
            qso("KC7AVA", "W1AW", 1_000),
            qso("KC7AVA", "W1AW", 5_000),
            qso("N0CALL", "W1AW", 1_000),
        ];
        let remote = qso("kc7ava", "w1aw", 2_799);

        let matches = find_confirmation_matches(&remote, &local);

        assert_eq!(matches.len(), 1);
        assert_eq!(
            matches
                .first()
                .and_then(|qso| qso.utc_timestamp.as_ref())
                .map(|timestamp| timestamp.seconds),
            Some(1_000)
        );
    }

    #[test]
    fn html_login_page_is_not_treated_as_adif() {
        assert!(looks_like_authentication_failure(
            "<!DOCTYPE html><html>Login failed</html>"
        ));
    }

    #[test]
    fn tqsl_exit_code_alone_determines_whether_retry_is_safe() {
        assert!(tqsl_result(Some(0)).is_ok());
        assert!(matches!(tqsl_result(Some(8)), Err(LotwError::NotSent(_))));
        for code in [Some(9), Some(11), None] {
            assert!(matches!(tqsl_result(code), Err(LotwError::Tqsl(_))));
        }
    }

    #[test]
    fn configuration_rejects_each_missing_required_value() {
        let cases = [
            (" ", "password", "tqsl", "Home", "username"),
            ("KC7AVA", "", "tqsl", "Home", "password"),
            ("KC7AVA", "password", "", "Home", "executable"),
            ("KC7AVA", "password", "tqsl", " ", "station location"),
        ];

        for (username, password, tqsl, station, expected) in cases {
            let error = LotwConfig::new(username, password, tqsl, station)
                .expect_err("configuration must fail");
            assert!(error.to_string().to_ascii_lowercase().contains(expected));
        }
    }

    #[test]
    fn phase_specific_configuration_protects_credentials() {
        let upload = LotwConfig::for_sync("", "", "tqsl", "Home", true, false).expect("upload");
        assert!(LotwClient::new(upload).is_ok());
        let download =
            LotwConfig::for_sync("W1AW", "fixture", "", "", false, true).expect("download");
        assert!(!format!("{download:?}").contains("fixture"));
        for url in [
            "http://example.org/report",
            "file:///report",
            "https://user@example.org/report",
        ] {
            assert!(download.clone().with_report_url(url).is_err());
        }
        assert!(download.with_report_url("http://[::1]/report").is_ok());
    }

    #[test]
    fn configuration_builders_apply_safe_defaults_and_overrides() {
        let config = LotwConfig::new("KC7AVA", "password", "tqsl", "Home")
            .expect("valid configuration")
            .with_report_url("http://127.0.0.1:45321/report")
            .expect("valid report URL")
            .with_certificate_password(Some(String::new()))
            .with_timeout(Duration::from_secs(7));

        assert_eq!(config.report_url.as_str(), "http://127.0.0.1:45321/report");
        assert!(config.certificate_password.is_none());
        assert_eq!(config.timeout, Duration::from_secs(7));
        assert!(LotwClient::new(config).is_ok());

        let config = LotwConfig::new("KC7AVA", "password", "tqsl", "Home")
            .expect("valid configuration")
            .with_certificate_password(Some("certificate-password".to_string()));
        assert_eq!(
            config.certificate_password.as_deref(),
            Some("certificate-password")
        );
        assert!(matches!(
            config.with_report_url("not a URL"),
            Err(LotwError::Configuration(_))
        ));
    }

    #[tokio::test]
    async fn report_client_sends_incremental_query_and_parses_adif() {
        let body = concat!(
            "Generated by ARRL Logbook of the World\n",
            "<ADIF_VER:5>3.1.4\n",
            "<APP_LoTW_LASTQSL:19>2026-08-09 12:34:56<APP_LoTW_NUMREC:1>1<EOH>\n",
            "<CALL:5>N7XAK<STATION_CALLSIGN:6>KC7AVA",
            "<QSO_DATE:8>20260808<TIME_ON:6>031000",
            "<BAND:3>20M<MODE:3>FT8<QSL_RCVD:1>Y<EOR>"
        );
        let (url, request_rx, server) = start_http_server(200, body);
        let client = report_client(&url);

        let report = client
            .fetch_confirmations(Some("2026-08-01 01:02:03"))
            .await
            .expect("confirmation report");

        assert_eq!(report.confirmations.len(), 1);
        assert_eq!(report.high_water.as_deref(), Some("2026-08-09 12:34:56"));
        let request = request_rx.recv().expect("HTTP request");
        assert!(request.contains("qso_qslsince=2026-08-01+01%3A02%3A03"));
        assert!(request.contains("qso_qsl=yes"));
        server.join().expect("HTTP server");
    }

    #[tokio::test]
    async fn report_client_maps_http_and_authentication_failures() {
        let (url, _request_rx, server) = start_http_server(503, "unavailable");
        let error = report_client(&url)
            .fetch_confirmations(None)
            .await
            .expect_err("HTTP status failure");
        assert!(matches!(error, LotwError::HttpStatus(503)));
        server.join().expect("HTTP server");

        let (url, _request_rx, server) =
            start_http_server(200, "<!DOCTYPE html><html>Login failed</html>");
        let error = report_client(&url)
            .fetch_confirmations(Some(" "))
            .await
            .expect_err("authentication failure");
        assert!(matches!(error, LotwError::Authentication));
        server.join().expect("HTTP server");
    }

    #[tokio::test]
    async fn empty_upload_does_not_start_tqsl() {
        let client = report_client("http://127.0.0.1:1/report");
        let result = client.upload_qsos(&[]).await.expect("empty upload");
        assert_eq!(result.submitted, 0);
    }

    #[test]
    fn matching_and_enrichment_handle_report_fallbacks() {
        let local = vec![qso("KC7AVA", "W1AW", 1_000)];
        let mut remote = qso("", "W1AW", 1_000);
        assert!(find_confirmation_matches(&remote, &local).is_empty());

        remote.owner_callsign = Some(" kc7ava ".to_string());
        assert!(find_confirmation_matches(&remote, &local).is_empty());

        remote.owner_callsign = None;
        remote
            .extra_fields
            .insert("APP_LOTW_OWNCALL".to_string(), " KC7AVA ".to_string());
        assert_eq!(report_station_callsign(&remote), "KC7AVA");

        remote.extra_fields.clear();
        remote
            .extra_fields
            .insert("OWNER_CALLSIGN".to_string(), "KC7AVA".to_string());
        assert_eq!(report_station_callsign(&remote), "");

        remote.station_callsign = "KC7AVA".into();
        remote.utc_timestamp = None;
        assert!(find_confirmation_matches(&remote, &local).is_empty());

        let mut target = QsoRecord::default();
        remote.worked_grid = Some(" DM34 ".to_string());
        remote.worked_state = Some("AZ".to_string());
        remote.worked_county = Some("MARICOPA".to_string());
        remote.worked_country = Some("United States".to_string());
        remote.worked_dxcc = Some(291);
        remote.worked_cq_zone = Some(3);
        remote.worked_itu_zone = Some(6);
        merge_confirmation_enrichment(&mut target, &remote);
        assert_eq!(target.worked_grid.as_deref(), Some("DM34"));
        assert_eq!(target.worked_dxcc, Some(291));
        assert_eq!(target.worked_cq_zone, Some(3));
        assert_eq!(target.worked_itu_zone, Some(6));
    }

    #[test]
    fn report_authentication_errors_are_recognized() {
        assert!(looks_like_authentication_failure("The password is invalid"));
        assert!(looks_like_authentication_failure("Login failed"));
        assert!(!looks_like_authentication_failure("<EOH><EOR>"));
    }

    fn report_client(url: &str) -> LotwClient {
        let config = LotwConfig::new("KC7AVA", "password", "tqsl", "Home")
            .expect("valid configuration")
            .with_report_url(url)
            .expect("valid report URL")
            .with_timeout(Duration::from_secs(5));
        LotwClient::new(config).expect("report client")
    }

    fn start_http_server(
        status: u16,
        body: &'static str,
    ) -> (String, mpsc::Receiver<String>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind HTTP server");
        let address = listener.local_addr().expect("HTTP server address");
        let (request_tx, request_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept HTTP request");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("HTTP read timeout");
            let mut request = vec![0_u8; 8_192];
            let read = stream.read(&mut request).expect("read HTTP request");
            request.truncate(read);
            request_tx
                .send(String::from_utf8_lossy(&request).into_owned())
                .expect("send HTTP request");
            let reason = if status == 200 {
                "OK"
            } else {
                "Service Unavailable"
            };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .expect("write HTTP response");
        });
        (format!("http://{address}/report"), request_rx, server)
    }
}
