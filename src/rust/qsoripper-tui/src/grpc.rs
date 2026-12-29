//! gRPC client helpers: channel creation, QSO logging, listing, lookup, and space weather.

use std::collections::HashMap;

use anyhow::{bail, Context};
use qsoripper_core::utc;
use tonic::transport::{Channel, Endpoint};

use qsoripper_core::domain::band::{band_from_adif, band_to_adif};
use qsoripper_core::domain::mode::{mode_from_adif, mode_to_adif};
use qsoripper_core::domain::qso::{qsl_status_from_adif, qsl_status_to_adif};
use qsoripper_core::domain::validation::ContactFields;
use qsoripper_core::proto::qsoripper::domain::{
    Band, LookupState, Mode, QslStatus, QsoRecord, RstReport, StationSnapshot,
};
use qsoripper_core::proto::qsoripper::services::{
    logbook_service_client::LogbookServiceClient, lookup_service_client::LookupServiceClient,
    rig_control_service_client::RigControlServiceClient,
    space_weather_service_client::SpaceWeatherServiceClient, DeleteQsoRequest,
    DeletedRecordsFilter, GetCurrentSpaceWeatherRequest, GetLogbookIdentityRequest,
    GetRigSnapshotRequest, ListQsosRequest, ListUnresolvedUploadsRequest, LogQsoOnceRequest,
    LogQsoOnceResponse, LookupRequest, MergeQsoUpdateRequest, PurgeDeletedQsosRequest,
    ResolveUnresolvedUploadRequest, RestoreQsoRequest, UnresolvedUpload,
};

use crate::app::{CallsignInfo, RecentQso, RigInfo, RigStatus, SpaceWeatherInfo};
use crate::form::{LogForm, BANDS, MODES};

/// Enrichment snapshot from a callsign lookup: `(grid, country, cq_zone, dxcc)`.
type LookupEnrichment = Option<(Option<String>, Option<String>, Option<u32>, Option<u32>)>;

/// A lookup does not establish the operating location of a slash callsign.
pub(crate) fn allow_lookup_grid(callsign: &str) -> bool {
    !callsign.contains('/')
}

/// Create a tonic transport channel connected to the given endpoint URI.
pub(crate) fn create_channel(endpoint: &str) -> anyhow::Result<Channel> {
    let endpoint = Endpoint::from_shared(endpoint.to_string()).context("invalid endpoint URI")?;
    Ok(endpoint.connect_lazy())
}

/// Log a QSO from the form and return the engine-assigned `local_id`.
///
/// `lookup` carries enrichment from the callsign lookup: `(grid, country, cq_zone, dxcc)`.
pub(crate) async fn logbook_identity(channel: Channel) -> Result<String, tonic::Status> {
    let mut client = LogbookServiceClient::new(channel);
    let mut request = tonic::Request::new(GetLogbookIdentityRequest {});
    request.set_timeout(std::time::Duration::from_secs(5));
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(6),
        client.get_logbook_identity(request),
    )
    .await
    .map_err(|_| tonic::Status::deadline_exceeded("identity request timed out"))??;
    Ok(response.into_inner().logbook_id)
}

pub(crate) async fn log_qso_once(
    channel: Channel,
    request: LogQsoOnceRequest,
) -> Result<LogQsoOnceResponse, tonic::Status> {
    let mut client = LogbookServiceClient::new(channel);
    let mut request = tonic::Request::new(request);
    request.set_timeout(std::time::Duration::from_secs(15));
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(16),
        client.log_qso_once(request),
    )
    .await
    .map_err(|_| tonic::Status::deadline_exceeded("save request timed out"))??;
    Ok(response.into_inner())
}

pub(crate) async fn list_unresolved_uploads(
    channel: Channel,
    identity: Option<String>,
) -> Result<(String, Vec<UnresolvedUpload>), String> {
    let id = match identity {
        Some(id) => id,
        None => logbook_identity(channel.clone())
            .await
            .map_err(|_| "Cannot identify the logbook. R retries.".to_string())?,
    };
    let mut client = LogbookServiceClient::new(channel);
    let mut request = tonic::Request::new(ListUnresolvedUploadsRequest {
        expected_logbook_id: id.clone(),
    });
    let timeout = std::time::Duration::from_secs(10);
    request.set_timeout(timeout);
    let response = tokio::time::timeout(timeout, client.list_unresolved_uploads(request))
        .await
        .map_err(|_| "Upload list timed out. R retries.".to_string())?
        .map_err(|error| reconciliation_error(error.code()))?;
    Ok((id, response.into_inner().uploads))
}

pub(crate) async fn resolve_unresolved_upload(
    channel: Channel,
    request: ResolveUnresolvedUploadRequest,
) -> Result<(), String> {
    let mut client = LogbookServiceClient::new(channel);
    let mut request = tonic::Request::new(request);
    let timeout = std::time::Duration::from_secs(10);
    request.set_timeout(timeout);
    tokio::time::timeout(timeout, client.resolve_unresolved_upload(request))
        .await
        .map_err(|_| "Decision outcome unknown. Press R to refresh.".to_string())?
        .map_err(|error| reconciliation_error(error.code()))?;
    Ok(())
}

fn reconciliation_error(code: tonic::Code) -> String {
    match code {
        tonic::Code::Aborted | tonic::Code::FailedPrecondition | tonic::Code::NotFound => {
            "Upload changed or is in progress. Press R to refresh.".into()
        }
        tonic::Code::Unimplemented => {
            "Engine does not support reconciliation. Update the engine.".into()
        }
        _ => "Could not confirm the result. Press R to refresh.".into(),
    }
}

pub(crate) fn build_new_qso(form: &LogForm, lookup: LookupEnrichment) -> anyhow::Result<QsoRecord> {
    let band: Band = BANDS
        .get(form.band_idx)
        .and_then(|s| band_from_adif(s))
        .unwrap_or(Band::Unspecified);

    let mode_str = MODES.get(form.mode_idx).copied().unwrap_or("SSB");
    let (mode, submode) = resolve_mode(mode_str);

    let utc_timestamp = Some(parse_timestamp(&form.date, &form.time)?);
    let utc_end_timestamp = if form.time_off.trim().is_empty() {
        None
    } else {
        Some(parse_end_timestamp(&form.date, &form.time, &form.time_off)?)
    };

    let frequency_hz = parse_optional_frequency(&form.frequency_mhz)?;

    let (lookup_grid, lookup_country, lookup_cq_zone, lookup_dxcc) =
        lookup.unwrap_or((None, None, None, None));

    let mut qso = QsoRecord {
        worked_callsign: form.callsign.to_uppercase(),
        station_callsign: form.station_callsign.to_uppercase(),
        band: i32::from(band),
        mode: i32::from(mode),
        utc_timestamp,
        utc_end_timestamp,
        frequency_hz,
        frequency_rx_hz: form.rig_frequency_rx_hz,
        band_rx: form
            .rig_band_rx
            .as_deref()
            .and_then(band_from_adif)
            .map(i32::from)
            .unwrap_or_default(),
        submode: if form.submode_override.is_empty() {
            submode.map(str::to_string)
        } else {
            Some(form.submode_override.clone())
        },
        rst_sent: parse_rst(&form.rst_sent),
        rst_received: parse_rst(&form.rst_rcvd),
        comment: opt_string(&form.comment),
        notes: opt_string(&form.notes),
        tx_power: opt_string(&form.tx_power),
        qsl_sent_status: i32::from(parse_qsl_status(&form.qsl_sent_status)?),
        qsl_received_status: i32::from(parse_qsl_status(&form.qsl_received_status)?),
        lotw_sent: parse_optional_bool(&form.lotw_sent)?,
        lotw_received: parse_optional_bool(&form.lotw_received)?,
        eqsl_sent: parse_optional_bool(&form.eqsl_sent)?,
        eqsl_received: parse_optional_bool(&form.eqsl_received)?,
        qsl_sent_date: parse_optional_date(&form.qsl_sent_date)?,
        qsl_received_date: parse_optional_date(&form.qsl_received_date)?,
        qrz_logid: opt_string(&form.qrz_log_id),
        qrz_bookid: opt_string(&form.qrz_book_id),
        contest_id: opt_string(&form.contest_id),
        serial_sent: opt_string(&form.serial_sent),
        serial_received: opt_string(&form.serial_rcvd),
        exchange_sent: opt_string(&form.exchange_sent),
        exchange_received: opt_string(&form.exchange_rcvd),
        worked_grid: opt_string(&form.worked_grid).or_else(|| {
            (form.worked_sites.trim().is_empty() && allow_lookup_grid(&form.callsign))
                .then_some(lookup_grid)
                .flatten()
        }),
        worked_country: opt_string(&form.worked_country).or(lookup_country),
        worked_cq_zone: parse_optional_u32(&form.worked_cq_zone, "CQ zone")?.or(lookup_cq_zone),
        worked_dxcc: parse_optional_u32(&form.worked_dxcc, "DXCC")?.or(lookup_dxcc),
        worked_itu_zone: parse_optional_u32(&form.worked_itu_zone, "ITU zone")?,
        worked_continent: opt_string(&form.worked_continent),
        worked_operator_callsign: opt_string(&form.worked_operator_callsign.to_uppercase()),
        worked_operator_name: opt_string(&form.worked_name),
        worked_iota: opt_string(&form.iota),
        worked_arrl_section: opt_string(&form.arrl_section),
        worked_state: opt_string(&form.worked_state),
        worked_county: opt_string(&form.worked_county),
        skcc: opt_string(&form.skcc),
        prop_mode: opt_string(&form.prop_mode),
        sat_name: opt_string(&form.sat_name),
        sat_mode: opt_string(&form.sat_mode),
        station_snapshot: station_snapshot_from_form(form)?,
        extra_fields: extra_fields_from_form(form, None)?,
        cw_decode_rx_wpm: parse_optional_u32(&form.cw_decode_rx_wpm, "CW speed")?,
        cw_decode_transcript: opt_string(&form.cw_decode_transcript),
        ..Default::default()
    };
    crate::portable::apply_sites(&mut qso, form)?;

    ContactFields::from(&qso)
        .validate(None)
        .map_err(anyhow::Error::msg)?;
    Ok(qso)
}

/// Fetch the most recent `limit` QSOs from the logbook service.
pub(crate) async fn list_recent_qsos(
    channel: Channel,
    limit: u32,
) -> anyhow::Result<Vec<RecentQso>> {
    list_qso_rows(
        channel,
        limit,
        DeletedRecordsFilter::ActiveOnly,
        recent_qso_from_record,
    )
    .await
}

pub(crate) async fn list_deleted_qsos(channel: Channel) -> anyhow::Result<Vec<crate::trash::Row>> {
    list_qso_rows(
        channel,
        0,
        DeletedRecordsFilter::DeletedOnly,
        crate::trash::Row::from_record,
    )
    .await
}

async fn list_qso_rows<T>(
    channel: Channel,
    limit: u32,
    filter: DeletedRecordsFilter,
    project: impl Fn(QsoRecord) -> T,
) -> anyhow::Result<Vec<T>> {
    let mut client = LogbookServiceClient::new(channel);

    let request = ListQsosRequest {
        limit,
        offset: 0,
        deleted_filter: i32::from(filter),
        ..Default::default()
    };

    let mut stream = client.list_qsos(request).await?.into_inner();
    let mut result = Vec::new();

    while let Some(response) = stream.message().await? {
        let Some(qso) = response.qso else { continue };
        if qso.deleted_at.is_some() == (filter == DeletedRecordsFilter::DeletedOnly) {
            result.push(project(qso));
        }
    }
    Ok(result)
}

pub(crate) fn recent_qso_from_record(qso: QsoRecord) -> RecentQso {
    let (date, utc) = qso
        .utc_timestamp
        .as_ref()
        .and_then(utc::from_timestamp)
        .map(|dt| (utc::format_date(dt), utc::format_minutes(dt)))
        .unwrap_or_default();

    let band = Band::try_from(qso.band)
        .ok()
        .and_then(band_to_adif)
        .unwrap_or("?")
        .to_string();

    let mode = Mode::try_from(qso.mode)
        .ok()
        .and_then(mode_to_adif)
        .unwrap_or("?")
        .to_string();
    let mode = qso
        .submode
        .as_deref()
        .and_then(|submode| {
            MODES.iter().copied().find(|candidate| {
                candidate.eq_ignore_ascii_case(submode)
                    && i32::from(resolve_mode(candidate).0) == qso.mode
            })
        })
        .map_or(mode, str::to_string);

    let rst_sent = qso
        .rst_sent
        .as_ref()
        .map(|r| r.raw.clone())
        .unwrap_or_default();
    let rst_rcvd = qso
        .rst_received
        .as_ref()
        .map(|r| r.raw.clone())
        .unwrap_or_default();

    RecentQso {
        local_id: qso.local_id.clone(),
        date,
        utc,
        callsign: qso.worked_callsign.clone(),
        band,
        mode,
        rst_sent,
        rst_rcvd,
        country: qso.worked_country.clone(),
        grid: qso.worked_grid.clone(),
        name: qso.worked_operator_name.clone(),
        source_record: qso,
    }
}

/// Look up a callsign via the lookup service and return display-ready info.
pub(crate) async fn lookup_callsign(
    channel: Channel,
    callsign: &str,
) -> anyhow::Result<Option<CallsignInfo>> {
    let mut client = LookupServiceClient::new(channel);

    let request = LookupRequest {
        callsign: callsign.to_string(),
        skip_cache: false,
    };

    let mut request = tonic::Request::new(request);
    request.set_timeout(std::time::Duration::from_secs(15));
    let response = client.lookup(request).await?.into_inner();
    parse_lookup_response(callsign, response)
}

fn parse_lookup_response(
    callsign: &str,
    response: qsoripper_core::proto::qsoripper::services::LookupResponse,
) -> anyhow::Result<Option<CallsignInfo>> {
    let result = response.result.context("lookup returned no result")?;
    if !qsoripper_core::domain::lookup::matches_lookup_query(&result, callsign) {
        bail!("lookup returned data for another callsign");
    }
    if result.state == LookupState::NotFound as i32 {
        return Ok(None);
    }
    if result.state != LookupState::Found as i32 {
        bail!("lookup did not complete successfully");
    }
    let record = result.record.context("lookup returned no record")?;

    let name = record.formatted_name.or_else(|| {
        let full = format!("{} {}", record.first_name, record.last_name);
        let trimmed = full.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    });

    Ok(Some(CallsignInfo {
        callsign: record.callsign,
        name,
        qth: match (record.addr2.as_deref(), record.state.as_deref()) {
            (Some(city), Some(st)) if !st.is_empty() => Some(format!("{city}, {st}")),
            (Some(city), _) => Some(city.to_string()),
            (None, Some(st)) if !st.is_empty() => Some(st.to_string()),
            _ => None,
        },
        grid: record.grid_square,
        country: record.country,
        cq_zone: record.cq_zone,
        dxcc: if record.dxcc_entity_id == 0 {
            None
        } else {
            Some(record.dxcc_entity_id)
        },
    }))
}

/// Fetch the current space weather snapshot.
pub(crate) async fn get_space_weather(
    channel: Channel,
) -> anyhow::Result<Option<SpaceWeatherInfo>> {
    let mut client = SpaceWeatherServiceClient::new(channel);

    let response = client
        .get_current_space_weather(GetCurrentSpaceWeatherRequest {})
        .await?
        .into_inner();

    let Some(snapshot) = response.snapshot else {
        return Ok(None);
    };

    Ok(Some(SpaceWeatherInfo {
        k_index: snapshot.planetary_k_index,
        solar_flux: snapshot.solar_flux_index,
        sunspot_number: snapshot.sunspot_number,
    }))
}

/// Fetch the current rig snapshot from the rig control service.
pub(crate) async fn get_rig_snapshot(channel: Channel) -> anyhow::Result<Option<RigInfo>> {
    use qsoripper_core::proto::qsoripper::domain::RigConnectionStatus;

    let mut client = RigControlServiceClient::new(channel);

    let response = client
        .get_rig_snapshot(GetRigSnapshotRequest {})
        .await?
        .into_inner();

    let Some(snapshot) = response.snapshot else {
        return Ok(None);
    };

    let status = match RigConnectionStatus::try_from(snapshot.status) {
        Ok(RigConnectionStatus::Connected) => RigStatus::Connected,
        Ok(RigConnectionStatus::Error) => RigStatus::Error,
        Ok(RigConnectionStatus::Disabled) => RigStatus::Disabled,
        _ => RigStatus::Disconnected,
    };

    let band = Band::try_from(snapshot.band)
        .ok()
        .and_then(band_to_adif)
        .map(str::to_string);

    let mode = Mode::try_from(snapshot.mode)
        .ok()
        .and_then(mode_to_adif)
        .map(str::to_string);

    let band_rx = Band::try_from(snapshot.band_rx)
        .ok()
        .and_then(band_to_adif)
        .map(str::to_string);

    let frequency_display = if snapshot.frequency_hz > 0 {
        format!("{} MHz", format_frequency_mhz(snapshot.frequency_hz))
    } else {
        String::new()
    };

    Ok(Some(RigInfo {
        frequency_display,
        frequency_hz: snapshot.frequency_hz,
        frequency_rx_hz: snapshot.frequency_rx_hz,
        band,
        band_rx,
        mode,
        submode: snapshot.submode,
        tx_power_watts: snapshot.tx_power_watts,
        status,
        error_message: snapshot.error_message,
    }))
}

/// Update an existing QSO record identified by `local_id` with data from the form.
///
/// `base` is the original `QsoRecord` loaded during editing. The engine needs it
/// to merge independent changes without replacing newer edits.
pub(crate) async fn update_qso(
    channel: Channel,
    local_id: &str,
    form: &LogForm,
    lookup: LookupEnrichment,
    base: Option<QsoRecord>,
    initial_form: Option<&LogForm>,
) -> anyhow::Result<MergeOutcome> {
    let base = base.context("The original QSO is unavailable; reload it before saving")?;
    let qso = build_updated_qso(local_id, form, lookup, Some(base.clone()), initial_form)?;

    Box::pin(submit_merge(channel, base, qso, None, Vec::new())).await
}

pub(crate) enum MergeOutcome {
    Updated {
        submitted: Box<QsoRecord>,
        stored: Box<QsoRecord>,
    },
    Conflict {
        base: Box<QsoRecord>,
        desired: Box<QsoRecord>,
        conflict: Box<qsoripper_core::proto::qsoripper::services::QsoMergeConflict>,
    },
}

#[derive(Debug)]
pub(crate) struct UpdateOutcomeUnknown;

impl std::fmt::Display for UpdateOutcomeUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QSO update outcome is unknown")
    }
}

impl std::error::Error for UpdateOutcomeUnknown {}

fn parse_merge_response(
    response: qsoripper_core::proto::qsoripper::services::MergeQsoUpdateResponse,
    base: QsoRecord,
    desired: QsoRecord,
) -> anyhow::Result<MergeOutcome> {
    use qsoripper_core::proto::qsoripper::services::merge_qso_update_response::Result;
    match response.result {
        Some(Result::Qso(stored)) => {
            anyhow::ensure!(
                stored.local_id == base.local_id,
                "The engine returned a different QSO"
            );
            Ok(MergeOutcome::Updated {
                submitted: Box::new(desired),
                stored: Box::new(stored),
            })
        }
        Some(Result::Conflict(conflict)) => Ok(MergeOutcome::Conflict {
            base: Box::new(base),
            desired: Box::new(desired),
            conflict: Box::new(conflict),
        }),
        None => anyhow::bail!("The engine returned no update result"),
    }
}

pub(crate) async fn submit_merge(
    channel: Channel,
    base: QsoRecord,
    qso: QsoRecord,
    resolution_current: Option<QsoRecord>,
    resolutions: Vec<qsoripper_core::proto::qsoripper::services::QsoMergeResolution>,
) -> anyhow::Result<MergeOutcome> {
    Box::pin(submit_merge_with_timeout(
        channel,
        base,
        qso,
        resolution_current,
        resolutions,
        std::time::Duration::from_secs(15),
    ))
    .await
}

async fn submit_merge_with_timeout(
    channel: Channel,
    base: QsoRecord,
    qso: QsoRecord,
    resolution_current: Option<QsoRecord>,
    resolutions: Vec<qsoripper_core::proto::qsoripper::services::QsoMergeResolution>,
    timeout: std::time::Duration,
) -> anyhow::Result<MergeOutcome> {
    let mut client = LogbookServiceClient::new(channel);
    let frozen_base = base.clone();
    let frozen_desired = qso.clone();
    let mut request = tonic::Request::new(MergeQsoUpdateRequest {
        qso: Some(qso),
        sync_to_qrz: false,
        sync_to_lotw: false,
        base_qso: Some(base),
        resolution_current,
        resolutions,
    });
    request.set_timeout(timeout);
    let response = Box::pin(tokio::time::timeout(
        timeout,
        client.merge_qso_update(request),
    ))
    .await
    .map_err(|_| UpdateOutcomeUnknown)?
    .map_err(|status| match status.code() {
        tonic::Code::Aborted => anyhow::anyhow!(
            "This QSO changed in another client. Review the conflict before saving again."
        ),
        tonic::Code::Unimplemented => anyhow::anyhow!(
            "The engine does not support safe QSO edits. Update the engine before saving."
        ),
        _ => anyhow::Error::new(UpdateOutcomeUnknown),
    })?;
    parse_merge_response(response.into_inner(), frozen_base, frozen_desired)
        .map_err(|_| anyhow::Error::new(UpdateOutcomeUnknown))
}

#[expect(clippy::too_many_lines, reason = "the field mapping belongs together")]
fn build_updated_qso(
    local_id: &str,
    form: &LogForm,
    lookup: LookupEnrichment,
    base: Option<QsoRecord>,
    initial_form: Option<&LogForm>,
) -> anyhow::Result<QsoRecord> {
    macro_rules! changed {
        ($field:ident) => {
            initial_form.is_none_or(|initial| initial.$field != form.$field)
        };
    }
    let band: Band = BANDS
        .get(form.band_idx)
        .and_then(|s| band_from_adif(s))
        .unwrap_or(Band::Unspecified);

    let mode_str = MODES.get(form.mode_idx).copied().unwrap_or("SSB");
    let (mode, submode) = resolve_mode(mode_str);

    let (lookup_grid, lookup_country, lookup_cq_zone, lookup_dxcc) =
        lookup.unwrap_or((None, None, None, None));

    // Preserve fields that the operator did not change.
    let previous = base.as_ref().map(ContactFields::from);
    let mut qso = base.unwrap_or_default();
    qso.local_id = local_id.to_string();
    if changed!(worked_sites) || changed!(local_sites) {
        crate::portable::apply_sites(&mut qso, form)?;
    }
    if changed!(callsign) {
        qso.worked_callsign = form.callsign.to_uppercase();
    }
    if changed!(station_callsign) {
        qso.station_callsign = form.station_callsign.to_uppercase();
    }
    if changed!(band_idx) {
        qso.band = i32::from(band);
    }
    if changed!(mode_idx) {
        qso.mode = i32::from(mode);
    }
    if changed!(date) || changed!(time) {
        qso.utc_timestamp = Some(parse_timestamp(&form.date, &form.time)?);
    }
    if changed!(time_off) || changed!(date) || changed!(time) {
        qso.utc_end_timestamp = if form.time_off.trim().is_empty() {
            None
        } else {
            Some(parse_end_timestamp(&form.date, &form.time, &form.time_off)?)
        };
    }
    if changed!(frequency_mhz) {
        qso.frequency_hz = parse_optional_frequency(&form.frequency_mhz)?;
        #[allow(deprecated)]
        {
            qso.frequency_khz = None;
        }
    }
    if changed!(rig_frequency_rx_hz) {
        qso.frequency_rx_hz = form.rig_frequency_rx_hz;
        #[allow(deprecated)]
        {
            qso.frequency_rx_khz = None;
        }
    }
    if changed!(rig_band_rx) {
        qso.band_rx = form
            .rig_band_rx
            .as_deref()
            .and_then(band_from_adif)
            .map(i32::from)
            .unwrap_or_default();
    }
    if changed!(mode_idx) || changed!(submode_override) {
        qso.submode = if form.submode_override.is_empty()
            || (changed!(mode_idx) && !changed!(submode_override))
        {
            submode.map(str::to_string)
        } else {
            Some(form.submode_override.clone())
        };
    }
    if changed!(rst_sent) {
        qso.rst_sent = parse_rst(&form.rst_sent);
    }
    if changed!(rst_rcvd) {
        qso.rst_received = parse_rst(&form.rst_rcvd);
    }
    if changed!(comment) {
        qso.comment = opt_string(&form.comment);
    }
    if changed!(notes) {
        qso.notes = opt_string(&form.notes);
    }
    if changed!(tx_power) {
        qso.tx_power = opt_string(&form.tx_power);
    }
    if changed!(qsl_sent_status) {
        qso.qsl_sent_status = i32::from(parse_qsl_status(&form.qsl_sent_status)?);
    }
    if changed!(qsl_received_status) {
        qso.qsl_received_status = i32::from(parse_qsl_status(&form.qsl_received_status)?);
    }
    if changed!(lotw_sent) {
        qso.lotw_sent = parse_optional_bool(&form.lotw_sent)?;
    }
    if changed!(lotw_received) {
        qso.lotw_received = parse_optional_bool(&form.lotw_received)?;
    }
    if changed!(eqsl_sent) {
        qso.eqsl_sent = parse_optional_bool(&form.eqsl_sent)?;
    }
    if changed!(eqsl_received) {
        qso.eqsl_received = parse_optional_bool(&form.eqsl_received)?;
    }
    if changed!(qsl_sent_date) {
        qso.qsl_sent_date = parse_optional_date(&form.qsl_sent_date)?;
    }
    if changed!(qsl_received_date) {
        qso.qsl_received_date = parse_optional_date(&form.qsl_received_date)?;
    }
    if changed!(qrz_log_id) {
        qso.qrz_logid = opt_string(&form.qrz_log_id);
    }
    if changed!(qrz_book_id) {
        qso.qrz_bookid = opt_string(&form.qrz_book_id);
    }
    if changed!(contest_id) {
        qso.contest_id = opt_string(&form.contest_id);
    }
    if changed!(serial_sent) {
        qso.serial_sent = opt_string(&form.serial_sent);
    }
    if changed!(serial_rcvd) {
        qso.serial_received = opt_string(&form.serial_rcvd);
    }
    if changed!(exchange_sent) {
        qso.exchange_sent = opt_string(&form.exchange_sent);
    }
    if changed!(exchange_rcvd) {
        qso.exchange_received = opt_string(&form.exchange_rcvd);
    }
    if changed!(worked_grid) {
        qso.worked_grid = opt_string(&form.worked_grid).or_else(|| {
            (initial_form.is_none()
                && allow_lookup_grid(&form.callsign)
                && !qsoripper_core::domain::activity::needs_worked_location(&qso))
            .then_some(lookup_grid)
            .flatten()
        });
    }
    if changed!(worked_country) {
        qso.worked_country = opt_string(&form.worked_country)
            .or_else(|| initial_form.is_none().then_some(lookup_country).flatten());
    }
    if changed!(worked_cq_zone) {
        qso.worked_cq_zone = parse_optional_u32(&form.worked_cq_zone, "CQ zone")?
            .or_else(|| initial_form.is_none().then_some(lookup_cq_zone).flatten());
    }
    if changed!(worked_dxcc) {
        qso.worked_dxcc = parse_optional_u32(&form.worked_dxcc, "DXCC")?
            .or_else(|| initial_form.is_none().then_some(lookup_dxcc).flatten());
    }
    if changed!(worked_itu_zone) {
        qso.worked_itu_zone = parse_optional_u32(&form.worked_itu_zone, "ITU zone")?;
    }
    if changed!(worked_continent) {
        qso.worked_continent = opt_string(&form.worked_continent);
    }
    if changed!(worked_operator_callsign) {
        qso.worked_operator_callsign = opt_string(&form.worked_operator_callsign.to_uppercase());
    }
    if changed!(worked_name) {
        qso.worked_operator_name = opt_string(&form.worked_name);
    }
    if changed!(iota) {
        qso.worked_iota = opt_string(&form.iota);
    }
    if changed!(arrl_section) {
        qso.worked_arrl_section = opt_string(&form.arrl_section);
    }
    if changed!(worked_state) {
        qso.worked_state = opt_string(&form.worked_state);
    }
    if changed!(worked_county) {
        qso.worked_county = opt_string(&form.worked_county);
    }
    if changed!(skcc) {
        qso.skcc = opt_string(&form.skcc);
    }
    if changed!(prop_mode) {
        qso.prop_mode = opt_string(&form.prop_mode);
    }
    if changed!(sat_name) {
        qso.sat_name = opt_string(&form.sat_name);
    }
    if changed!(sat_mode) {
        qso.sat_mode = opt_string(&form.sat_mode);
    }
    if changed!(snapshot_profile_name)
        || changed!(snapshot_station_callsign)
        || changed!(snapshot_operator_callsign)
        || changed!(snapshot_operator_name)
        || changed!(snapshot_grid)
        || changed!(snapshot_country)
        || changed!(snapshot_state)
        || changed!(snapshot_county)
        || changed!(snapshot_arrl_section)
        || changed!(snapshot_dxcc)
        || changed!(snapshot_cq_zone)
        || changed!(snapshot_itu_zone)
        || changed!(snapshot_latitude)
        || changed!(snapshot_longitude)
    {
        let mut snapshot = station_snapshot_from_form(form)?;
        if let (Some(edited), Some(stored)) = (snapshot.as_mut(), qso.station_snapshot.as_ref()) {
            edited
                .activity_location
                .clone_from(&stored.activity_location);
            edited.altitude_meters = stored.altitude_meters;
            edited.gridsquare_ext.clone_from(&stored.gridsquare_ext);
        }
        qso.station_snapshot = snapshot;
    }
    qso.extra_fields = extra_fields_from_form(form, Some(&qso.extra_fields))?;
    if changed!(cw_decode_rx_wpm) {
        qso.cw_decode_rx_wpm = parse_optional_u32(&form.cw_decode_rx_wpm, "CW speed")?;
    }
    if changed!(cw_decode_transcript) {
        qso.cw_decode_transcript = opt_string(&form.cw_decode_transcript);
    }

    ContactFields::from(&qso)
        .validate(if local_id.is_empty() {
            None
        } else {
            previous.as_ref()
        })
        .map_err(anyhow::Error::msg)?;
    Ok(qso)
}

pub(crate) fn build_recovered_qso(
    form: &LogForm,
    original: &QsoRecord,
    initial: &LogForm,
) -> anyhow::Result<QsoRecord> {
    build_updated_qso("", form, None, Some(original.clone()), Some(initial))
}
/// Delete a QSO by its local ID.
pub(crate) async fn delete_qso(channel: Channel, local_id: &str) -> anyhow::Result<()> {
    let mut client = LogbookServiceClient::new(channel);
    let request = DeleteQsoRequest {
        local_id: local_id.to_string(),
        delete_from_qrz: false,
    };
    let mut request = tonic::Request::new(request);
    request.set_timeout(std::time::Duration::from_secs(15));
    if !client.delete_qso(request).await?.into_inner().success {
        bail!("The engine did not delete the QSO");
    }
    Ok(())
}

pub(crate) async fn restore_qso(channel: Channel, local_id: String) -> anyhow::Result<()> {
    let mut client = LogbookServiceClient::new(channel);
    let mut request = tonic::Request::new(RestoreQsoRequest {
        local_id: local_id.clone(),
    });
    request.set_timeout(std::time::Duration::from_secs(15));
    let response = client.restore_qso(request).await?.into_inner();
    if !response.success
        || !response.restored.is_some_and(|row| {
            row.local_id == local_id && row.deleted_at.is_none() && !row.pending_remote_delete
        })
    {
        bail!("The engine did not restore the QSO");
    }
    Ok(())
}

/// Limit the purge to the reviewed rows. An empty list would select the entire logbook.
pub(crate) async fn purge_deleted_qsos(
    channel: Channel,
    local_ids: Vec<String>,
) -> anyhow::Result<u32> {
    if local_ids.is_empty() || local_ids.iter().any(|id| id.trim().is_empty()) {
        bail!("No eligible QSOs to purge");
    }
    let mut client = LogbookServiceClient::new(channel);
    let request = PurgeDeletedQsosRequest {
        local_ids,
        older_than: None,
        include_pending_remote_deletes: false,
        confirm: true,
    };
    let mut request = tonic::Request::new(request);
    request.set_timeout(std::time::Duration::from_secs(15));
    let response = client.purge_deleted_qsos(request).await?.into_inner();
    if !response.error_summary.is_empty() {
        bail!("The engine reported a purge error");
    }
    Ok(response.purged_count)
}

/// Convert a frequency in MHz to Hz as a `u64`.
pub(crate) fn mhz_to_hz(mhz: f64) -> u64 {
    let hz = mhz * 1_000_000.0_f64;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "frequency is always a small positive value well within u64 range"
    )]
    {
        hz.round() as u64
    }
}

pub(crate) fn format_frequency_mhz(hz: u64) -> String {
    let whole = hz / 1_000_000;
    let khz = (hz % 1_000_000) / 1_000;
    let fractional_hz = hz % 1_000;
    format!("{whole}.{khz:03}.{fractional_hz:03}")
}

fn parse_frequency_mhz(value: &str) -> Option<u64> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(hz) = parse_radio_style_frequency(trimmed) {
        return Some(hz);
    }

    let mhz = trimmed.parse::<f64>().ok()?;
    let hz = mhz * 1_000_000.0;
    if !(0.5..18_446_744_073_709_551_616.0).contains(&hz) {
        return None;
    }
    Some(mhz_to_hz(mhz))
}

fn parse_optional_frequency(value: &str) -> anyhow::Result<Option<u64>> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    parse_frequency_mhz(value)
        .filter(|hz| *hz > 0)
        .map(Some)
        .context("invalid frequency")
}

fn parse_radio_style_frequency(value: &str) -> Option<u64> {
    let mut parts = value.split('.');
    let mhz = parts.next()?.parse::<u64>().ok()?;
    let khz = parts.next()?.parse::<u64>().ok()?;
    let tail = parts.next()?;
    if parts.next().is_some() || khz > 999 || tail.is_empty() || tail.len() > 3 {
        return None;
    }

    let mut fractional_hz = tail.parse::<u64>().ok()?;
    if fractional_hz > 999 {
        return None;
    }

    fractional_hz *= match tail.len() {
        1 => 100,
        2 => 10,
        _ => 1,
    };

    mhz.checked_mul(1_000_000)?
        .checked_add(khz.checked_mul(1_000)?)?
        .checked_add(fractional_hz)
}

/// Return `Some(s.to_string())` if non-empty, `None` otherwise.
fn opt_string(s: &str) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

fn opt_u32(s: &str) -> Option<u32> {
    s.trim().parse().ok()
}

fn parse_optional_u32(value: &str, field: &str) -> anyhow::Result<Option<u32>> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    value
        .parse()
        .map(Some)
        .with_context(|| format!("invalid {field}"))
}

fn opt_f64(s: &str) -> anyhow::Result<Option<f64>> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse()
        .map(Some)
        .with_context(|| format!("invalid number: {trimmed}"))
}

fn parse_qsl_status(s: &str) -> anyhow::Result<QslStatus> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(QslStatus::Unspecified);
    }
    let status = qsl_status_from_adif(trimmed);
    if matches!(status, QslStatus::Unspecified) {
        bail!("invalid QSL status: {trimmed}; use N, Y, R, Q, I, or blank");
    }
    Ok(status)
}

fn parse_optional_bool(s: &str) -> anyhow::Result<Option<bool>> {
    match s.trim().to_ascii_uppercase().as_str() {
        "" => Ok(None),
        "Y" | "YES" | "TRUE" | "1" => Ok(Some(true)),
        "N" | "NO" | "FALSE" | "0" => Ok(Some(false)),
        other => bail!("invalid boolean value: {other}; use Y, N, or blank"),
    }
}

pub(crate) fn format_optional_bool(value: Option<bool>) -> String {
    match value {
        Some(true) => "Y".to_string(),
        Some(false) => "N".to_string(),
        None => String::new(),
    }
}

fn parse_optional_date(s: &str) -> anyhow::Result<Option<prost_types::Timestamp>> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let date = utc::parse_date(trimmed).context("invalid QSL date")?;
    Ok(Some(utc::to_timestamp(date.midnight().assume_utc())))
}

pub(crate) fn format_qsl_status(status: i32) -> String {
    QslStatus::try_from(status)
        .ok()
        .and_then(qsl_status_to_adif)
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn format_optional_date(ts: Option<&prost_types::Timestamp>) -> String {
    ts.and_then(utc::from_timestamp)
        .map(utc::format_date)
        .unwrap_or_default()
}

pub(crate) fn format_optional_timestamp(ts: Option<&prost_types::Timestamp>) -> String {
    ts.and_then(utc::from_timestamp)
        .map(|dt| format!("{}Z", utc::format_datetime(dt)))
        .unwrap_or_default()
}

pub(crate) fn format_extra_fields(extra_fields: &HashMap<String, String>) -> String {
    let mut entries = extra_fields.iter().collect::<Vec<_>>();
    entries.sort_by(|(left, _), (right, _)| left.cmp(right));
    entries
        .into_iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_extra_fields(text: &str) -> anyhow::Result<HashMap<String, String>> {
    let mut fields = HashMap::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            bail!(
                "invalid extra ADIF field on line {}: use KEY=value",
                idx + 1
            );
        };
        let key = key.trim().to_ascii_uppercase();
        if key.is_empty() {
            bail!("invalid extra ADIF field on line {}: key is empty", idx + 1);
        }
        if fields
            .insert(key.clone(), value.trim().to_string())
            .is_some()
        {
            bail!("duplicate extra ADIF field: {key}");
        }
    }
    Ok(fields)
}

#[cfg(test)]
fn apply_extra_fields(qso: &mut QsoRecord, text: &str) -> anyhow::Result<()> {
    if text != format_extra_fields(&qso.extra_fields) {
        qso.extra_fields = parse_extra_fields(text)?;
    }
    Ok(())
}

pub(crate) fn extra_fields_from_form(
    form: &LogForm,
    original: Option<&HashMap<String, String>>,
) -> anyhow::Result<HashMap<String, String>> {
    if let Some(rows) = &form.extra_field_rows {
        return crate::extra_fields::rows_to_map(rows, original).map_err(anyhow::Error::msg);
    }
    if let Some(original) = original {
        if form.extra_fields == format_extra_fields(original) {
            return Ok(original.clone());
        }
    }
    parse_extra_fields(&form.extra_fields)
}

fn station_snapshot_from_form(form: &LogForm) -> anyhow::Result<Option<StationSnapshot>> {
    let has_snapshot = [
        form.snapshot_profile_name.as_str(),
        form.snapshot_station_callsign.as_str(),
        form.snapshot_operator_callsign.as_str(),
        form.snapshot_operator_name.as_str(),
        form.snapshot_grid.as_str(),
        form.snapshot_country.as_str(),
        form.snapshot_state.as_str(),
        form.snapshot_county.as_str(),
        form.snapshot_arrl_section.as_str(),
        form.snapshot_dxcc.as_str(),
        form.snapshot_cq_zone.as_str(),
        form.snapshot_itu_zone.as_str(),
        form.snapshot_latitude.as_str(),
        form.snapshot_longitude.as_str(),
    ]
    .iter()
    .any(|value| !value.trim().is_empty());

    if !has_snapshot {
        return Ok(None);
    }

    Ok(Some(StationSnapshot {
        profile_name: opt_string(&form.snapshot_profile_name),
        station_callsign: form.snapshot_station_callsign.to_uppercase(),
        operator_callsign: opt_string(&form.snapshot_operator_callsign.to_uppercase()),
        operator_name: opt_string(&form.snapshot_operator_name),
        grid: opt_string(&form.snapshot_grid),
        county: opt_string(&form.snapshot_county),
        state: opt_string(&form.snapshot_state),
        country: opt_string(&form.snapshot_country),
        dxcc: opt_u32(&form.snapshot_dxcc),
        cq_zone: opt_u32(&form.snapshot_cq_zone),
        itu_zone: opt_u32(&form.snapshot_itu_zone),
        latitude: opt_f64(&form.snapshot_latitude)?,
        longitude: opt_f64(&form.snapshot_longitude)?,
        arrl_section: opt_string(&form.snapshot_arrl_section),
        altitude_meters: None,
        gridsquare_ext: None,
        activity_location: None,
    }))
}

/// Parse a date string (`YYYY-MM-DD`) and time string (`HH:MM`) into a protobuf timestamp.
fn parse_timestamp(date: &str, time: &str) -> anyhow::Result<prost_types::Timestamp> {
    let date = utc::parse_date(date).context("invalid date")?;
    let time = utc::parse_minutes(time).context("invalid time")?;
    Ok(utc::to_timestamp(date.with_time(time).assume_utc()))
}

fn parse_end_timestamp(
    date: &str,
    start: &str,
    end: &str,
) -> anyhow::Result<prost_types::Timestamp> {
    let start = parse_timestamp(date, start).context("invalid start time")?;
    let mut end = parse_timestamp(date, end).context("invalid end time")?;
    if end.seconds < start.seconds {
        end.seconds = end
            .seconds
            .checked_add(24 * 60 * 60)
            .context("invalid end date")?;
    }
    Ok(end)
}

/// Parse an RST string (e.g., `"59"` or `"599"`) into an [`RstReport`].
fn parse_rst(s: &str) -> Option<RstReport> {
    if s.is_empty() {
        return None;
    }
    let digits: Vec<u32> = if s.chars().all(|c| c.is_ascii_digit()) {
        s.chars().filter_map(|c| c.to_digit(10)).collect()
    } else {
        Vec::new()
    };
    let raw = s.to_string();
    let report = match digits.as_slice() {
        [r, st] => RstReport {
            readability: Some(*r),
            strength: Some(*st),
            tone: None,
            raw,
        },
        [r, st, t] => RstReport {
            readability: Some(*r),
            strength: Some(*st),
            tone: Some(*t),
            raw,
        },
        _ => RstReport {
            readability: None,
            strength: None,
            tone: None,
            raw,
        },
    };
    Some(report)
}

/// Map a MODES display string to a proto [`Mode`] enum value plus an optional submode string.
fn resolve_mode(mode_str: &str) -> (Mode, Option<&'static str>) {
    match mode_str {
        "FT4" => (Mode::Mfsk, Some("FT4")),
        "PSK31" => (Mode::Psk, Some("PSK31")),
        s => (mode_from_adif(s).unwrap_or(Mode::Unspecified), None),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn recent_mode_displays_a_matching_supported_submode() {
        for (mode, submode) in [(Mode::Mfsk, "FT4"), (Mode::Psk, "PSK31")] {
            let qso = QsoRecord {
                mode: i32::from(mode),
                submode: Some(submode.into()),
                ..Default::default()
            };
            assert_eq!(recent_qso_from_record(qso).mode, submode);
        }
    }

    #[test]
    fn radio_frequency_tail_uses_decimal_place_values() {
        for (input, expected) in [
            ("14.225.1", 14_225_100),
            ("14.225.12", 14_225_120),
            ("14.225.123", 14_225_123),
            ("14.225.01", 14_225_010),
            ("14.225.001", 14_225_001),
        ] {
            assert_eq!(parse_radio_style_frequency(input), Some(expected));
        }
    }

    #[test]
    fn merge_response_conflict_is_not_a_success() {
        use qsoripper_core::proto::qsoripper::services::{
            merge_qso_update_response::Result as MergeResult, MergeQsoUpdateResponse,
            QsoMergeConflict,
        };
        let response = MergeQsoUpdateResponse {
            result: Some(MergeResult::Conflict(QsoMergeConflict::default())),
            ..Default::default()
        };
        assert!(matches!(
            parse_merge_response(response, QsoRecord::default(), QsoRecord::default()),
            Ok(MergeOutcome::Conflict { .. })
        ));
    }

    #[test]
    fn merge_response_without_a_result_or_with_the_wrong_id_fails_closed() {
        use qsoripper_core::proto::qsoripper::services::{
            merge_qso_update_response::Result as MergeResult, MergeQsoUpdateResponse,
        };
        let base = QsoRecord {
            local_id: "q1".into(),
            ..Default::default()
        };
        assert!(parse_merge_response(
            MergeQsoUpdateResponse::default(),
            base.clone(),
            base.clone()
        )
        .is_err());
        let wrong = MergeQsoUpdateResponse {
            result: Some(MergeResult::Qso(QsoRecord {
                local_id: "q2".into(),
                ..Default::default()
            })),
            ..Default::default()
        };
        assert!(parse_merge_response(wrong, base.clone(), base).is_err());
    }

    #[test]
    fn provider_error_is_distinct_from_not_found() {
        use qsoripper_core::proto::qsoripper::{domain::LookupResult, services::LookupResponse};

        let response = |state: LookupState| LookupResponse {
            result: Some(LookupResult {
                state: state as i32,
                ..Default::default()
            }),
        };
        assert!(parse_lookup_response("W1AW", response(LookupState::Error)).is_err());
        assert!(
            parse_lookup_response("W1AW", response(LookupState::NotFound))
                .unwrap()
                .is_none()
        );
        assert!(parse_lookup_response("W1AW", LookupResponse::default()).is_err());
        assert!(parse_lookup_response("W1AW", response(LookupState::Found)).is_err());
    }

    #[test]
    fn lookup_matches_the_query_even_when_an_alias_returns_a_different_record() {
        use qsoripper_core::proto::qsoripper::{
            domain::{CallsignRecord, LookupResult},
            services::LookupResponse,
        };
        let response = LookupResponse {
            result: Some(LookupResult {
                state: LookupState::Found as i32,
                queried_callsign: "OLD1CALL".into(),
                record: Some(CallsignRecord {
                    callsign: "NEW1CALL".into(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        };
        assert!(parse_lookup_response("W1AW", response.clone()).is_err());
        let info = parse_lookup_response(" old1call ", response)
            .unwrap()
            .unwrap();
        assert_eq!(info.callsign, "NEW1CALL");
    }

    #[test]
    fn portable_call_does_not_inherit_lookup_grid_but_keeps_manual_grid() {
        let mut form = LogForm::new();
        form.callsign = "W1AW/8".into();
        let lookup = Some((Some("FN31".into()), None, None, None));
        assert_eq!(
            build_new_qso(&form, lookup.clone()).unwrap().worked_grid,
            None
        );
        form.worked_grid = "EN80".into();
        assert_eq!(
            build_new_qso(&form, lookup).unwrap().worked_grid.as_deref(),
            Some("EN80")
        );
    }

    #[test]
    fn wrong_band_keeps_draft_out_of_the_save_queue() {
        let mut form = LogForm::new();
        form.band_idx = BANDS.iter().position(|&name| name == "20M").unwrap();
        form.frequency_mhz = "7.100.123".into();
        let error = build_new_qso(&form, None).unwrap_err();
        assert!(error.to_string().contains("band"));
        form.frequency_mhz = "14.100.123".into();
        assert_eq!(
            build_new_qso(&form, None).unwrap().frequency_hz,
            Some(14_100_123)
        );
    }

    #[test]
    fn new_qso_rejects_invalid_optional_fields() {
        type InvalidField = (&'static str, fn(&mut LogForm));
        let invalid: [InvalidField; 11] = [
            ("rst_sent.readability", |f| f.rst_sent = "99".into()),
            ("rst_received.tone", |f| f.rst_rcvd = "590".into()),
            ("frequency", |f| f.frequency_mhz = "not a frequency".into()),
            ("frequency", |f| f.frequency_mhz = "NaN".into()),
            ("frequency", |f| f.frequency_mhz = "inf".into()),
            ("frequency", |f| f.frequency_mhz = "-1".into()),
            ("end time", |f| f.time_off = "25:90".into()),
            ("CQ zone", |f| f.worked_cq_zone = "abc".into()),
            ("ITU zone", |f| f.worked_itu_zone = "-1".into()),
            ("DXCC", |f| f.worked_dxcc = "abc".into()),
            ("CW speed", |f| f.cw_decode_rx_wpm = "abc".into()),
        ];
        for (field, set) in invalid {
            let mut form = LogForm::new();
            set(&mut form);
            let error = build_new_qso(&form, None).unwrap_err();
            assert!(error.to_string().contains(field), "{field}: {error}");
        }
    }

    #[test]
    #[allow(deprecated)]
    fn clearing_frequencies_removes_legacy_values_on_both_sides() {
        let base = QsoRecord {
            frequency_hz: Some(14_074_001),
            frequency_khz: Some(14_074),
            frequency_rx_hz: Some(7_074_123),
            frequency_rx_khz: Some(7_074),
            ..Default::default()
        };
        let mut initial = LogForm::new();
        initial.frequency_mhz = "14.074.001".into();
        initial.rig_frequency_rx_hz = base.frequency_rx_hz;
        let mut edited = initial.clone();
        edited.frequency_mhz.clear();
        edited.rig_frequency_rx_hz = None;
        let result = build_updated_qso("id", &edited, None, Some(base), Some(&initial)).unwrap();
        assert_eq!(result.frequency_hz, None);
        assert_eq!(result.frequency_khz, None);
        assert_eq!(result.frequency_rx_hz, None);
        assert_eq!(result.frequency_rx_khz, None);
    }

    #[test]
    fn edit_rejects_invalid_changed_numeric_fields() {
        let initial = LogForm::new();
        let mut edited = initial.clone();
        edited.worked_cq_zone = "abc".into();
        let error = build_updated_qso(
            "id",
            &edited,
            None,
            Some(QsoRecord::default()),
            Some(&initial),
        )
        .unwrap_err();
        assert!(error.to_string().contains("CQ zone"));
    }

    #[test]
    fn new_qso_accepts_blank_optional_fields_and_valid_numbers() {
        let mut form = LogForm::new();
        form.frequency_mhz.clear();
        let qso = build_new_qso(&form, None).unwrap();
        assert_eq!(qso.frequency_hz, None);
        assert_eq!(qso.utc_end_timestamp, None);
        assert_eq!(qso.worked_cq_zone, None);
        form.band_idx = BANDS.iter().position(|&name| name == "40M").unwrap();
        form.frequency_mhz = "7.031.250".into();
        form.worked_cq_zone = "5".into();
        form.cw_decode_rx_wpm = "25".into();
        let qso = build_new_qso(&form, None).unwrap();
        assert_eq!(qso.frequency_hz, Some(7_031_250));
        assert_eq!(qso.worked_cq_zone, Some(5));
        assert_eq!(qso.cw_decode_rx_wpm, Some(25));
    }

    #[test]
    fn signed_digital_report_is_not_interpreted_as_rst_digits() {
        let report = parse_rst("-10").unwrap();
        assert_eq!(report.raw, "-10");
        assert_eq!(report.readability, None);
        assert_eq!(report.strength, None);
    }

    #[test]
    fn unrelated_edit_preserves_timestamp_precision_and_structured_reports() {
        let mut start = parse_timestamp("2026-11-28", "23:59").unwrap();
        start.seconds += 37;
        let mut end = parse_timestamp("2026-11-29", "00:02").unwrap();
        end.seconds += 49;
        let base = QsoRecord {
            utc_timestamp: Some(start),
            utc_end_timestamp: Some(end),
            rst_sent: Some(RstReport {
                readability: Some(5),
                strength: Some(9),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut form = LogForm::new();
        form.date = "2026-11-28".into();
        form.time = "23:59".into();
        form.time_off = "00:02".into();
        form.rst_sent.clear();
        form.comment = "updated".into();

        let result = build_updated_qso("id", &form, None, Some(base.clone()), Some(&form)).unwrap();

        assert_eq!(result.utc_timestamp, Some(start));
        assert_eq!(result.utc_end_timestamp, Some(end));
        assert_eq!(result.rst_sent, base.rst_sent);
    }

    #[test]
    fn unchanged_unsupported_band_and_mode_are_not_replaced() {
        let base = QsoRecord {
            band: Band::Band23cm.into(),
            mode: Mode::Mfsk.into(),
            submode: Some("FT4".into()),
            ..Default::default()
        };
        let mut initial = LogForm::new();
        initial.submode_override = "FT4".into();
        let mut edited = initial.clone();
        edited.comment = "updated".into();

        let result = build_updated_qso("id", &edited, None, Some(base), Some(&initial)).unwrap();

        assert_eq!(result.band, i32::from(Band::Band23cm));
        assert_eq!(result.mode, i32::from(Mode::Mfsk));
        assert_eq!(result.submode.as_deref(), Some("FT4"));
        assert_eq!(result.comment.as_deref(), Some("updated"));
    }

    #[test]
    fn changed_mode_replaces_the_old_submode() {
        let base = QsoRecord {
            mode: Mode::Mfsk.into(),
            submode: Some("FT4".into()),
            ..Default::default()
        };
        let mut initial = LogForm::new();
        initial.submode_override = "FT4".into();
        let mut edited = initial.clone();
        edited.mode_idx = MODES.iter().position(|mode| *mode == "CW").unwrap();

        let result = build_updated_qso("id", &edited, None, Some(base), Some(&initial)).unwrap();

        assert_eq!(result.mode, i32::from(Mode::Cw));
        assert_eq!(result.submode, None);
    }

    #[test]
    fn invalid_changed_end_time_does_not_clear_the_original() {
        let mut initial = LogForm::new();
        initial.time_off = "12:30".into();
        let mut edited = initial.clone();
        edited.time_off = "invalid".into();

        assert!(build_updated_qso(
            "id",
            &edited,
            None,
            Some(QsoRecord::default()),
            Some(&initial)
        )
        .is_err());
    }

    #[test]
    fn invalid_changed_frequency_does_not_clear_the_original() {
        let initial = LogForm::new();
        let mut edited = initial.clone();
        edited.frequency_mhz = "invalid".into();

        assert!(build_updated_qso(
            "id",
            &edited,
            None,
            Some(QsoRecord::default()),
            Some(&initial)
        )
        .is_err());
    }

    #[test]
    fn unchanged_extra_fields_preserve_original_values() {
        for value in ["  hello  ", "hello\nworld", "hello\nOTHER=value"] {
            let mut qso = QsoRecord::default();
            qso.extra_fields.insert("APP_TEST".into(), value.into());
            let text = format_extra_fields(&qso.extra_fields);

            apply_extra_fields(&mut qso, &text).unwrap();

            assert_eq!(qso.extra_fields.len(), 1);
            assert_eq!(qso.extra_fields.get("APP_TEST").unwrap(), value);
        }
    }

    #[tokio::test]
    async fn create_channel_does_not_require_server_to_be_online() {
        let channel_result = create_channel("http://127.0.0.1:9");
        assert!(channel_result.is_ok());
    }

    #[test]
    fn qsl_status_parser_accepts_adif_codes() {
        assert_eq!(parse_qsl_status("").unwrap(), QslStatus::Unspecified);
        assert_eq!(parse_qsl_status("n").unwrap(), QslStatus::No);
        assert_eq!(parse_qsl_status("Y").unwrap(), QslStatus::Yes);
        assert_eq!(parse_qsl_status("R").unwrap(), QslStatus::Requested);
        assert_eq!(parse_qsl_status("Q").unwrap(), QslStatus::Queued);
        assert_eq!(parse_qsl_status("I").unwrap(), QslStatus::Ignore);
        assert!(parse_qsl_status("maybe").is_err());
    }

    #[test]
    fn optional_bool_parser_accepts_common_values() {
        assert_eq!(parse_optional_bool("").unwrap(), None);
        assert_eq!(parse_optional_bool("Y").unwrap(), Some(true));
        assert_eq!(parse_optional_bool("no").unwrap(), Some(false));
        assert!(parse_optional_bool("sometimes").is_err());
    }

    #[test]
    fn frequency_formatter_preserves_hz_fractional_digits() {
        assert_eq!(format_frequency_mhz(14_000_000), "14.000.000");
        assert_eq!(format_frequency_mhz(14_074_000), "14.074.000");
        assert_eq!(format_frequency_mhz(14_074_123), "14.074.123");
        assert_eq!(format_frequency_mhz(14_074_120), "14.074.120");
    }

    #[test]
    fn frequency_parser_accepts_decimal_and_radio_style_mhz() {
        assert_eq!(parse_frequency_mhz("14.074123"), Some(14_074_123));
        assert_eq!(parse_frequency_mhz("14.074.123"), Some(14_074_123));
        assert_eq!(parse_frequency_mhz("14.074.12"), Some(14_074_120));
        assert_eq!(parse_frequency_mhz("nope"), None);
    }

    #[test]
    fn extra_fields_are_sorted_and_parsed_as_uppercase_keys() {
        let parsed = parse_extra_fields("app_test=value\ncall=K7ABC").unwrap();
        assert_eq!(parsed.get("APP_TEST"), Some(&"value".to_string()));
        assert_eq!(parsed.get("CALL"), Some(&"K7ABC".to_string()));
        assert_eq!(format_extra_fields(&parsed), "APP_TEST=value\nCALL=K7ABC");
        assert!(parse_extra_fields("BROKEN").is_err());
    }

    #[test]
    fn duplicate_extra_field_keys_are_rejected() {
        assert!(parse_extra_fields("APP_TEST=one\nAPP_TEST=two").is_err());
    }

    #[test]
    fn structured_extra_field_edits_preserve_other_values() {
        let original: HashMap<String, String> = HashMap::from([
            ("APP_KEEP".into(), "  hello\nOTHER=value\r\n雪  ".into()),
            ("APP_EDIT".into(), "before".into()),
        ]);
        let mut form = LogForm::new();
        form.extra_field_rows = Some(vec![
            crate::extra_fields::ExtraFieldRow {
                key: "APP_KEEP".into(),
                value: original.get("APP_KEEP").unwrap().clone(),
            },
            crate::extra_fields::ExtraFieldRow {
                key: "APP_EDIT".into(),
                value: "after".into(),
            },
        ]);
        let result = extra_fields_from_form(&form, Some(&original)).unwrap();
        assert_eq!(
            result.get("APP_KEEP").map(String::as_str),
            Some("  hello\nOTHER=value\r\n雪  ")
        );
        assert_eq!(result.get("APP_EDIT").map(String::as_str), Some("after"));
    }

    #[test]
    fn station_snapshot_from_form_uses_snapshot_fields() {
        let mut form = LogForm::new();
        form.snapshot_station_callsign = "k7abc".to_string();
        form.snapshot_operator_callsign = "n0op".to_string();
        form.snapshot_latitude = "47.6".to_string();
        form.snapshot_longitude = "-122.3".to_string();

        let snapshot = station_snapshot_from_form(&form).unwrap().unwrap();
        assert_eq!(snapshot.station_callsign, "K7ABC");
        assert_eq!(snapshot.operator_callsign, Some("N0OP".to_string()));
        assert_eq!(snapshot.latitude, Some(47.6));
        assert_eq!(snapshot.longitude, Some(-122.3));
    }
    #[test]
    fn manual_end_time_crosses_utc_midnight() {
        let mut form = LogForm::new();
        form.date = "2026-12-03".into();
        form.time = "23:59".into();
        form.time_off = "00:01".into();
        let qso = build_new_qso(&form, None).unwrap();
        let end =
            qsoripper_core::utc::from_timestamp(qso.utc_end_timestamp.as_ref().unwrap()).unwrap();
        assert_eq!(
            qsoripper_core::utc::format_datetime(end),
            "2026-12-04 00:01:00"
        );
    }

    #[tokio::test]
    async fn stalled_update_reports_unknown_within_the_deadline() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (done_tx, mut done_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            tokio::select! {
                accepted = listener.accept() => {
                    let (_socket, _) = accepted.unwrap();
                    let _ = done_rx.await;
                }
                _ = &mut done_rx => {}
            }
        });
        let channel = create_channel(&format!("http://{address}")).unwrap();
        let start = std::time::Instant::now();
        let error = Box::pin(submit_merge_with_timeout(
            channel,
            QsoRecord::default(),
            QsoRecord::default(),
            None,
            Vec::new(),
            std::time::Duration::from_millis(150),
        ))
        .await
        .err()
        .unwrap();
        assert!(error.is::<UpdateOutcomeUnknown>());
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        let _ = done_tx.send(());
        server.await.unwrap();
    }
}
