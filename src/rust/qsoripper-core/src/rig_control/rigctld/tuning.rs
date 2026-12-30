use super::{
    frequency_hz_to_band, RigControlProviderError as Error, RigctldConnection, RigctldProvider,
};
use crate::proto::qsoripper::domain::Band;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

const FAILED: &str = "Check the radio frequency and mode.";

async fn response(socket: &mut RigctldConnection) -> Result<String, Error> {
    let mut bytes = Vec::new();
    (&mut socket.reader)
        .take(96)
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|_| Error::transport(FAILED))?;
    if bytes.last() != Some(&b'\n') {
        return Err(Error::parse(FAILED));
    }
    Ok(String::from_utf8(bytes)
        .map_err(|_| Error::parse(FAILED))?
        .trim()
        .to_string())
}

async fn command(
    socket: &mut RigctldConnection,
    command: &str,
    expected: &str,
) -> Result<(), Error> {
    socket
        .writer
        .write_all(command.as_bytes())
        .await
        .map_err(|_| Error::transport(FAILED))?;
    if response(socket).await? != expected {
        return Err(Error::parse(FAILED));
    }
    Ok(())
}

impl RigctldProvider {
    pub(super) async fn tune_once(&self, hz: u64, mode: &str) -> Result<(), Error> {
        if frequency_hz_to_band(hz) == Band::Unspecified
            || !matches!(
                mode,
                "" | "CW" | "CWR" | "AM" | "FM" | "USB" | "LSB" | "RTTY"
            )
        {
            return Err(Error::parse("Invalid tuning parameters."));
        }
        tokio::time::timeout(
            self.config.read_timeout.min(Duration::from_secs(4)),
            async {
                // A write with an uncertain result must never be replayed on reconnect.
                let mut slot = self.connection.lock().await;
                let mut socket = if let Some(current) = slot.take() {
                    current
                } else {
                    self.connect().await?
                };
                command(&mut socket, "t\n", "0").await?;
                command(&mut socket, "s\n", "0").await?;
                let vfo = response(&mut socket).await?;
                if vfo.is_empty() || vfo.starts_with("RPRT") {
                    return Err(Error::parse(FAILED));
                }
                command(&mut socket, &format!("F {hz}\n"), "RPRT 0").await?;
                if !mode.is_empty() {
                    command(&mut socket, &format!("M {mode} 0\n"), "RPRT 0").await?;
                }
                *slot = Some(socket);
                Ok(())
            },
        )
        .await
        .map_err(|_| Error::timeout(FAILED))?
    }
}

#[cfg(test)]
mod tests {
    use crate::rig_control::{RigControlProvider, RigctldConfig, RigctldProvider};
    use std::time::Duration;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    #[tokio::test]
    async fn tune_checks_receive_and_split_and_never_retries(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let server = TcpListener::bind("127.0.0.1:0").await?;
        let cfg = RigctldConfig {
            host: "127.0.0.1".into(),
            port: server.local_addr()?.port(),
            read_timeout: Duration::from_secs(2),
        };
        assert!(RigctldProvider::new(cfg.clone())
            .tune(14_250_000, "USB\nT 1")
            .await
            .is_err());
        assert!(RigctldProvider::new(cfg.clone())
            .tune(900_000, "")
            .await
            .is_err());
        let ok = [
            ("t", "0\n"),
            ("s", "0\nVFOA\n"),
            ("F 14250000", "RPRT 0\n"),
            ("M USB 0", "RPRT 0\n"),
        ];
        for (steps, mode, expected) in [
            (ok.to_vec(), "USB", true),
            (ok.iter().take(3).copied().collect(), "", true),
            (vec![("t", "1\n")], "USB", false),
            (vec![("t", "0\n"), ("s", "1\nVFOB\n")], "USB", false),
            (
                vec![
                    ("t", "0\n"),
                    ("s", "0\nVFOA\n"),
                    ("F 14250000", "RPRT -1\n"),
                ],
                "USB",
                false,
            ),
            (
                vec![("t", "0\n"), ("s", "0\nVFOA\n"), ("F 14250000", "")],
                "USB",
                false,
            ),
        ] {
            let peer = async {
                let (mut socket, _) = server.accept().await?;
                let (rx, mut tx) = socket.split();
                let mut lines = BufReader::new(rx).lines();
                for (command, reply) in steps {
                    assert_eq!(lines.next_line().await?.as_deref(), Some(command));
                    tx.write_all(reply.as_bytes()).await?;
                }
                Ok::<_, std::io::Error>(())
            };
            let rig = RigctldProvider::new(cfg.clone());
            let (server_result, result) = tokio::time::timeout(Duration::from_secs(4), async {
                tokio::join!(peer, rig.tune(14_250_000, mode))
            })
            .await?;
            server_result?;
            assert_eq!(result.is_ok(), expected);
        }
        Ok(())
    }
}
