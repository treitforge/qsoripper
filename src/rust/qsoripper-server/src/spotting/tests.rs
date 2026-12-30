use super::*;
use qsoripper_core::{
    proto::qsoripper::{
        domain::{Spot, SpotFeedStatus},
        services::SpotFilter,
    },
    rig_control::{RIGCTLD_ENABLED_ENV_VAR, RIGCTLD_HOST_ENV_VAR, RIGCTLD_PORT_ENV_VAR},
    utc,
};
use std::collections::BTreeMap;
use time::OffsetDateTime;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};
use tokio_stream::StreamExt;
use tonic::Code;

fn configured(path: &std::path::Path, port: u16) -> Service {
    let runtime = RuntimeConfigManager::new(BTreeMap::from([
        (RIGCTLD_ENABLED_ENV_VAR.into(), "1".into()),
        (RIGCTLD_HOST_ENV_VAR.into(), "127.0.0.1".into()),
        (RIGCTLD_PORT_ENV_VAR.into(), port.to_string()),
    ]))
    .unwrap();
    let monitor = SpotMonitor::from_value_provider(|name| match name {
        "SPOTTING_POTA_ENABLED" => Some("true".into()),
        "QSORIPPER_SPOTTING_POTA_FILE" => Some(path.to_string_lossy().into()),
        "SPOTTING_POTA_POLL_INTERVAL_SECONDS" => Some("1".into()),
        _ => None,
    });
    Service {
        runtime: Arc::new(runtime),
        monitor: Arc::new(monitor),
        allow_tuning: false,
        tuning: Arc::default(),
    }
}

fn write_park(path: &std::path::Path) {
    let at = utc::format_rfc3339_millis(OffsetDateTime::now_utc() - time::Duration::seconds(10));
    let body = serde_json::json!([{
        "activator": "K7HNT/P", "frequency": "14062.5", "mode": "CW",
        "reference": "US-0015", "spotTime": at
    }]);
    std::fs::write(path, body.to_string()).unwrap();
}

async fn current(service: &Service) -> Spot {
    let mut changes = service.monitor.subscribe();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let snapshot = service
                .get_spots(Request::new(GetSpotsRequest::default()))
                .await
                .unwrap()
                .into_inner()
                .snapshot
                .unwrap();
            if let Some(spot) = snapshot.spots.into_iter().next() {
                return spot;
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn snapshot_and_stream_replace_the_last_connected_batch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("park.json");
    write_park(&path);
    let service = configured(&path, 1);
    let report = current(&service).await;
    assert_eq!(report.callsign, "K7HNT/P");
    let status = service
        .get_spot_feed_status(Request::new(GetSpotFeedStatusRequest {}))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(status.feeds.len(), 4);
    assert!(status
        .feeds
        .iter()
        .any(|f| f.source() == SpotSource::Pota && f.status() == SpotFeedStatus::Connected));
    let parks = service
        .get_pota_spots(Request::new(GetPotaSpotsRequest::default()))
        .await
        .unwrap()
        .into_inner()
        .snapshot
        .unwrap();
    assert_eq!(parks.spots, [report]);
    let dx = service
        .get_dx_spots(Request::new(GetDxSpotsRequest::default()))
        .await
        .unwrap()
        .into_inner()
        .snapshot
        .unwrap();
    assert!(dx.spots.is_empty());
    let summits = service
        .get_sota_spots(Request::new(GetSotaSpotsRequest::default()))
        .await
        .unwrap()
        .into_inner()
        .snapshot
        .unwrap();
    assert!(summits.spots.is_empty());
    let bad = GetSotaSpotsRequest {
        filter: Some(SpotFilter {
            sources: vec![SpotSource::Pota.into()],
            ..Default::default()
        }),
    };
    assert_eq!(
        service
            .get_sota_spots(Request::new(bad))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );

    let mut stream = service
        .stream_spots(Request::new(StreamSpotsRequest::default()))
        .await
        .unwrap()
        .into_inner();
    tokio::time::timeout(Duration::from_secs(6), async {
        let first = stream.next().await.unwrap().unwrap().snapshot.unwrap();
        assert_eq!(first.spots.len(), 1);
        std::fs::write(&path, b"[]").unwrap();
        loop {
            let update = stream.next().await.unwrap().unwrap().snapshot.unwrap();
            if update.spots.is_empty() {
                break;
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn only_an_explicit_current_tune_writes_to_the_configured_radio() {
    let radio = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("park.json");
    write_park(&path);
    let mut service = configured(&path, radio.local_addr().unwrap().port());
    let report = current(&service).await;
    let query = || {
        Request::new(GetSpotContextRequest {
            spot: Some(report.clone()),
        })
    };
    let check = service
        .get_spot_context(query())
        .await
        .unwrap()
        .into_inner();
    assert!(check.current && !check.tuning_enabled && !check.worked_before);
    let tune = || {
        Request::new(TuneSpotRequest {
            spot: Some(report.clone()),
        })
    };
    assert_eq!(
        service.tune_spot(tune()).await.unwrap_err().code(),
        Code::FailedPrecondition
    );
    service.allow_tuning = true;
    assert!(
        service
            .get_spot_context(query())
            .await
            .unwrap()
            .into_inner()
            .tuning_enabled
    );
    let mut changed = report.clone();
    changed.frequency_hz += 1;
    let mismatch = Request::new(TuneSpotRequest {
        spot: Some(changed),
    });
    assert_eq!(
        service.tune_spot(mismatch).await.unwrap_err().code(),
        Code::FailedPrecondition
    );
    let mock = async {
        let (socket, _) = radio.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        for (command, response) in [
            ("t\n", "0\n"),
            ("s\n", "0\nVFOA\n"),
            ("F 14062500\n", "RPRT 0\n"),
            ("M CW 0\n", "RPRT 0\n"),
        ] {
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(line, command);
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        }
    };
    let (response, ()) = tokio::time::timeout(Duration::from_secs(6), async {
        tokio::join!(service.tune_spot(tune()), mock)
    })
    .await
    .unwrap();
    let result = response.unwrap().into_inner();
    assert_eq!(result.radio_mode, "CW");
    assert_eq!(result.frequency_hz, 14_062_500);
}
