use super::{
    monitor::{SpotMonitor, SpotQuery},
    parse::{cluster, parse},
    provider::read_feed,
};
use crate::proto::qsoripper::{
    domain::{Band, GeoPoint, SpotFeedStatus, SpotSource},
    services::SpotFilter,
};
use time::{macros::datetime, OffsetDateTime};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const NOW: OffsetDateTime = datetime!(2026-12-29 00:01 UTC);

#[test]
fn portable_fields_ambiguity_and_qrt() -> Result<(), &'static str> {
    let data=br#"[{"activator":"k7tst/p","frequency":"14062.5","reference":"us-0001","otherReferences":"US-0002,US-0001,abc","spotTime":"2026-12-29T00:00:00","comments":"\u001bCW now","spotter":"K7ABC","parkName":"West","grid6":"CN87AA"},
      {"activator":"K7TST","frequency":7060,"reference":"US-0001","spotTime":"2026-12-29T00:00:10Z","comments":"SSB then CW"},
      {"activator":"K7TST","frequency":7060,"reference":"US-0001","spotTime":"2026-12-29T00:00:10Z","expire":0}]"#;
    let spots = parse(SpotSource::Pota, data, NOW).ok_or("bad json")?;
    assert_eq!(spots.len(), 2);
    let first = spots.first().ok_or("park")?;
    assert_eq!(first.callsign, "K7TST/P");
    assert_eq!(first.references, ["US-0001", "US-0002"]);
    assert_eq!(first.frequency_hz, 14_062_500);
    assert_eq!(first.mode, "CW");
    assert!(first.mode_inferred && first.position.is_some());
    assert_eq!(first.comment, "CW now");
    assert_eq!(first.site_name, "West");
    assert!(spots.last().is_some_and(|s| s.mode.is_empty()));
    let summits=br#"[{"type":"QRT","activatorCallsign":"K7TST/P","summitCode":"W7O/CC-001","timeStamp":"2026-12-29T00:00:20Z"},
     {"activatorCallsign":"K7TST/P","summitCode":"W7O/CC-001","timeStamp":"2026-12-29T00:00:10Z","frequency":"14.0625"},
     {"activatorCallsign":"K7TST/P","summitCode":"W7O/CC-002","timeStamp":"2026-12-29T00:00:05Z","frequency":"14.0625","mode":"cw","latitude":47.6,"longitude":-122}]"#;
    let rows = parse(SpotSource::Sota, summits, NOW).ok_or("bad summit")?;
    assert_eq!(rows.len(), 1);
    let s = rows.first().ok_or("missing summit")?;
    assert_eq!(s.references, ["W7O/CC-002"]);
    assert!(!s.mode_inferred && s.position.is_some());
    assert_eq!(s.frequency_hz, 14_062_500);
    Ok(())
}

#[test]
fn dx_filters_age_recovery_and_bounds() -> Result<(), &'static str> {
    let web=br#"{"ok":true,"spots":[{"callsign":"JA1TST","source":"cluster","frequency_mhz":14.0625,"spotted_utc":"2026-12-29T00:00:15Z","comment":"cw"}]}"#;
    let (monitor, p) = SpotMonitor::example();
    let mut subscription = monitor.subscribe();
    p.publish(
        SpotSource::DxWeb,
        parse(SpotSource::DxWeb, web, NOW).ok_or("bad data")?,
    );
    p.publish(
        SpotSource::DxCluster,
        vec![
            cluster("DX de W1ABC: 14062.5 JA1TST CQ CW 2359Z", NOW).ok_or("cluster")?,
            cluster("DX de W1ABC: 7060 JA1TST 2359Z CW", NOW).ok_or("second band")?,
        ],
    );
    assert!(subscription.has_changed().is_ok_and(|changed| changed));
    subscription.borrow_and_update();
    let any = SpotQuery::new(None, &[])?;
    assert_eq!(monitor.snapshot(&any, None, NOW).spots.len(), 2);
    let f = SpotFilter {
        mode: "cw".into(),
        band: Band::Band20m.into(),
        callsign_pattern: "ja?T*".into(),
        ..SpotFilter::default()
    };
    let q = SpotQuery::new(Some(f.clone()), &[])?;
    assert_eq!(monitor.snapshot(&q, None, NOW).spots.len(), 1);
    p.status(SpotSource::DxWeb, SpotFeedStatus::Error, "Unavailable");
    assert!(monitor
        .snapshot(&q, None, NOW)
        .spots
        .first()
        .is_some_and(|s| s.stale));
    assert!(monitor
        .snapshot(&any, None, NOW + time::Duration::HOUR)
        .spots
        .is_empty());
    assert!(SpotQuery::new(
        Some(SpotFilter {
            limit: 1001,
            ..f.clone()
        }),
        &[]
    )
    .is_err());
    assert!(SpotQuery::new(
        Some(SpotFilter {
            sources: vec![SpotSource::Sota.into()],
            ..f
        }),
        &[SpotSource::Pota]
    )
    .is_err());
    assert!(cluster("DX de abc: abc JA1ABC 2359Z", NOW).is_none());
    assert!(parse(SpotSource::Pota, b"{}", NOW).is_none());
    Ok(())
}

#[tokio::test]
async fn local_http_is_bounded_and_published() -> Result<(), Box<dyn std::error::Error>> {
    let server = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/", server.local_addr()?);
    let handle = tokio::spawn(async move {
        let (mut socket, _) = server.accept().await?;
        let mut buf = [0_u8; 1024];
        let _ = socket.read(&mut buf).await?;
        socket.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n[{\"activator\":\"W1TST\",\"spotTime\":\"2026-12-29T00:00:01Z\",\"reference\":\"US-0001\",\"frequency\":14070,\"longitude\":-122,\"latitude\":48}]").await
    });
    let data = read_feed(&url, None).await?;
    handle.await??;
    let (monitor, p) = SpotMonitor::example();
    p.publish(
        SpotSource::Pota,
        parse(SpotSource::Pota, &data, NOW).ok_or("park")?,
    );
    let from = GeoPoint {
        latitude: 47.0,
        longitude: -122.0,
    };
    let rows = monitor.snapshot(&SpotQuery::new(None, &[])?, Some(&from), NOW);
    assert!(rows
        .spots
        .first()
        .is_some_and(|s| s.distance_km.is_some_and(|km| km > 110.0) && s.bearing_deg == Some(0.0)));
    let file = tempfile::NamedTempFile::new()?;
    file.as_file().set_len(4_194_305)?;
    assert!(read_feed("", Some(file.path())).await.is_err());
    Ok(())
}

#[tokio::test]
async fn cluster_session_negotiates_without_posting() -> Result<(), Box<dyn std::error::Error>> {
    let (monitor, p) = SpotMonitor::example();
    let server = TcpListener::bind("127.0.0.1:0").await?;
    let addr = server.local_addr()?;
    let handle = tokio::spawn(async move {
        let (mut socket, _) = server.accept().await?;
        let mut login = [0_u8; 7];
        socket.read_exact(&mut login).await?;
        assert_eq!(&login, b"K7TST\r\n");
        socket.write_all(&[255, 251, 1]).await?;
        let mut reply = [0_u8; 3];
        socket.read_exact(&mut reply).await?;
        assert_eq!(reply, [255, 254, 1]);
        let now = OffsetDateTime::now_utc();
        let line = format!(
            "DX de WA1ABC:   14250.2 JA1XYZ SSB {:02}{:02}Z\r\n",
            now.hour(),
            now.minute()
        );
        socket.write_all(line.as_bytes()).await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        super::provider::connect("127.0.0.1", addr.port(), "K7TST", &p),
    )
    .await??;
    handle.await??;
    let snapshot = monitor.snapshot(&SpotQuery::new(None, &[])?, None, OffsetDateTime::now_utc());
    assert_eq!(snapshot.spots.len(), 1);
    assert_eq!(
        snapshot.spots.first().map(|s| s.frequency_hz),
        Some(14_250_200)
    );
    Ok(())
}
