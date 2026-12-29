use super::{monitor::Publisher, parse};
use crate::proto::qsoripper::domain::{SpotFeedStatus as Status, SpotSource as Source};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use time::OffsetDateTime;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    task::JoinSet,
    time::{sleep, timeout},
};

const MAX_BYTES: usize = 4_194_304;
const UNAVAILABLE: &str = "Spot feed unavailable";
const BAD_DATA: &str = "Invalid spot feed";

fn setting(name: &str) -> Option<String> {
    std::env::var(format!("QSORIPPER_SPOTTING_{name}"))
        .ok()
        .or_else(|| std::env::var(format!("SPOTTING_{name}")).ok())
}

fn enabled(prefix: &str) -> bool {
    setting(&format!("{prefix}_ENABLED"))
        .is_some_and(|s| s == "1" || s.eq_ignore_ascii_case("true"))
}

enum Provider {
    Poll {
        url: &'static str,
        path: Option<PathBuf>,
        interval: Duration,
    },
    Cluster {
        host: String,
        port: u16,
        call: String,
    },
}

impl Provider {
    fn configured(source: Source) -> Result<Option<Self>, &'static str> {
        let (prefix, url) = match source {
            Source::Pota => ("POTA", "https://api.pota.app/spot/activator"),
            Source::Sota => ("SOTA", "https://api2.sota.org.uk/api/spots/100/all/all"),
            Source::DxWeb => (
                if enabled("DX_WEB") {
                    "DX_WEB"
                } else {
                    "DXWATCH"
                },
                "https://www.spottedham.com/api/v1/spots?source=cluster&limit=200",
            ),
            Source::DxCluster if enabled("DX_CLUSTER") => {
                let host = setting("DX_CLUSTER_ADDRESS").unwrap_or_default();
                let port = setting("DX_CLUSTER_PORT")
                    .map_or(Some(7300), |s| s.parse::<u16>().ok())
                    .unwrap_or_default();
                let call = setting("DX_CLUSTER_CALLSIGN")
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_uppercase();
                if port == 0
                    || host.trim().is_empty()
                    || host.len() > 253
                    || !parse::valid_call(&call)
                {
                    return Err("Check cluster address, port and callsign.");
                }
                return Ok(Some(Self::Cluster { host, port, call }));
            }
            _ => return Ok(None),
        };
        if !enabled(prefix) {
            return Ok(None);
        }
        let path = setting(&format!("{prefix}_FILE")).map(PathBuf::from);
        let min = if path.is_some() { 1 } else { 30 };
        let seconds = setting(&format!("{prefix}_POLL_INTERVAL_SECONDS"))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(60)
            .clamp(min, 3600);
        Ok(Some(Self::Poll {
            url,
            path,
            interval: Duration::from_secs(seconds),
        }))
    }

    async fn run(self, source: Source, publisher: Publisher) {
        match self {
            Self::Poll {
                url,
                path,
                interval,
            } => loop {
                match read_feed(url, path.as_deref()).await.and_then(|bytes| {
                    parse::parse(source, &bytes, OffsetDateTime::now_utc()).ok_or(BAD_DATA)
                }) {
                    Ok(spots) => publisher.publish(source, spots),
                    Err(detail) => publisher.status(source, Status::Error, detail),
                }
                sleep(interval).await;
            },
            Self::Cluster { host, port, call } => {
                let mut delay = 1;
                loop {
                    let started = tokio::time::Instant::now();
                    let detail = connect(&host, port, &call, &publisher)
                        .await
                        .err()
                        .unwrap_or("Cluster disconnected");
                    publisher.status(source, Status::Disconnected, detail);
                    if started.elapsed() >= Duration::from_secs(60) {
                        delay = 1;
                    }
                    sleep(Duration::from_secs(delay)).await;
                    delay = (delay * 2).min(60);
                    publisher.status(source, Status::Connecting, "");
                }
            }
        }
    }
}

pub(super) fn start(source: Source, publisher: Publisher, jobs: &mut JoinSet<()>) {
    match Provider::configured(source) {
        Ok(Some(provider)) => {
            publisher.status(source, Status::Connecting, "");
            jobs.spawn(provider.run(source, publisher));
        }
        Err(detail) => publisher.status(source, Status::Error, detail),
        Ok(None) => {}
    }
}

/// Read a bounded provider response or a local fixture. Do not expose URLs or file paths in errors.
/// # Errors
/// Returns a static message on an I/O error, redirect, timeout or excessive size.
pub async fn read_feed(url: &str, path: Option<&Path>) -> Result<Vec<u8>, &'static str> {
    let mut data = Vec::new();
    if let Some(file) = path {
        tokio::fs::File::open(file)
            .await
            .map_err(|_| UNAVAILABLE)?
            .take(4_194_305)
            .read_to_end(&mut data)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if data.len() > MAX_BYTES {
            return Err(BAD_DATA);
        }
        return Ok(data);
    }
    let mut response = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("QsoRipper/0.1")
        .build()
        .map_err(|_| UNAVAILABLE)?
        .get(url)
        .send()
        .await
        .map_err(|_| UNAVAILABLE)?;
    if !response.status().is_success() {
        return Err(UNAVAILABLE);
    }
    while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
        if data.len() + chunk.len() > MAX_BYTES {
            return Err(BAD_DATA);
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

const LOST: &str = "Cluster connection lost. Retrying.";

pub(super) async fn connect(
    host: &str,
    port: u16,
    call: &str,
    publisher: &Publisher,
) -> Result<(), &'static str> {
    let mut socket = timeout(Duration::from_secs(6), TcpStream::connect((host, port)))
        .await
        .map_err(|_| LOST)?
        .map_err(|_| LOST)?;
    let login = format!("{call}\r\n");
    write(&mut socket, login.as_bytes()).await?;
    publisher.status(Source::DxCluster, Status::Connected, "");
    let mut data = [0_u8; 2048];
    let mut line = Vec::new();
    let mut iac = 0;
    loop {
        let n = timeout(Duration::from_secs(300), socket.read(&mut data))
            .await
            .map_err(|_| LOST)?
            .map_err(|_| LOST)?;
        if n == 0 {
            return Ok(());
        }
        for &c in data.iter().take(n) {
            match (iac, c) {
                (0, 255) => iac = 255,
                (255, 251..=254) => iac = c,
                (251, option) => {
                    write(&mut socket, &[255, 254, option]).await?;
                    iac = 0;
                }
                (253, option) => {
                    write(&mut socket, &[255, 252, option]).await?;
                    iac = 0;
                }
                (0, b'\r' | b'\n') => {
                    if let Ok(text) = std::str::from_utf8(&line) {
                        if let Some(item) = parse::cluster(text, OffsetDateTime::now_utc()) {
                            publisher.publish(Source::DxCluster, vec![item]);
                        }
                    }
                    line.clear();
                }
                (0, _) if line.len() >= 4096 => return Err("Cluster line too long. Retrying."),
                (0, _) => line.push(c),
                _ => iac = 0,
            }
        }
    }
}

async fn write(socket: &mut TcpStream, bytes: &[u8]) -> Result<(), &'static str> {
    timeout(Duration::from_secs(4), socket.write_all(bytes))
        .await
        .map_err(|_| LOST)?
        .map_err(|_| LOST)
}
