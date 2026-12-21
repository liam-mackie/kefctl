use anyhow::{Context, Result};
use num_enum::TryFromPrimitive;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_retry::strategy::{jitter, ExponentialBackoff};
use tokio_retry::Retry;

const GET_START: u8 = b'G';
const SET_START: u8 = b'S';
const GET_END: u8 = 128;
const SET_MID: u8 = 129;
const RESPONSE_OK: u8 = 17; // The second byte in an "OK" response
                           // Our "Volume" command byte
const VOL_BYTE: u8 = b'%' as u8;
// "Source" command byte
const SOURCE_BYTE: u8 = b'0' as u8;

/// How long a single TCP connect attempt may take before it is abandoned.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
/// How many times a failed connect is retried (on top of the first attempt).
const CONNECT_RETRIES: usize = 3;
/// How long to wait for the speaker to answer a command.
const READ_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(clap::ValueEnum, Clone, Debug, Copy, TryFromPrimitive, PartialEq)]
#[repr(u8)]
pub enum SourceBytes {
    Bluetooth = 31,
    Aux = 26,
    Opt = 27,
    Wifi = 18,
}

pub struct KefClient {
    host: String,
    port: u16,
}

impl KefClient {
    pub fn new(host: String, port: u16) -> Self {
        Self { host, port }
    }

    async fn send_and_receive(&self, command: &[u8]) -> Result<Vec<u8>> {
        let addr = format!("{}:{}", self.host, self.port);
        let retry_strategy = ExponentialBackoff::from_millis(100)
            .max_delay(Duration::from_secs(1))
            .map(jitter)
            .take(CONNECT_RETRIES);

        let stream = Retry::spawn(retry_strategy, || async {
            match timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr)).await {
                Ok(res) => res.with_context(|| format!("Failed to connect to KEF at {}", addr)),
                Err(_) => Err(anyhow::anyhow!(
                    "Timed out after {:?} connecting to KEF at {}",
                    CONNECT_TIMEOUT,
                    addr
                )),
            }
        })
        .await
        .with_context(|| {
            format!(
                "Giving up on KEF at {} after {} attempts",
                addr,
                CONNECT_RETRIES + 1
            )
        })?;

        let (mut rx, mut tx) = stream.into_split();

        tx.write_all(command)
            .await
            .context("Failed to write to speaker")?;
        tx.flush().await.context("Failed to flush data")?;

        let mut buf = vec![0u8; 100];
        let read_fut = rx.read(&mut buf);
        let n = timeout(READ_TIMEOUT, read_fut)
            .await
            .with_context(|| format!("Timed out waiting for reply from KEF at {}", addr))?
            .context("Failed to read from speaker")?;

        Ok(buf[..n].to_vec())
    }

    async fn set_property_bit(&self, cmd_byte: u8, entity: &str, set: bool) -> Result<()> {
        let get_cmd = vec![GET_START, cmd_byte, GET_END];
        let resp = self.send_and_receive(&get_cmd).await?;

        if let Some(val) = parse_get_raw_response(&resp) {
            let new_val = if set { val | 128 } else { val & !128 };
            if new_val == val {
                return Ok(());
            }
            let set_cmd = vec![SET_START, cmd_byte, SET_MID, new_val];
            let set_resp = self.send_and_receive(&set_cmd).await?;
            if parse_set_ok(&set_resp) {
                Ok(())
            } else {
                Err(anyhow::anyhow!(
                    "Failed to set {}! Response = {:?}",
                    entity,
                    set_resp
                ))
            }
        } else {
            Err(anyhow::anyhow!("Failed to get current {} state", entity))
        }
    }

    async fn toggle_property(&self, cmd_byte: u8, entity: &str) -> Result<()> {
        let get_cmd = vec![GET_START, cmd_byte, GET_END];
        let resp = self.send_and_receive(&get_cmd).await?;

        if let Some(val) = parse_get_raw_response(&resp) {
            let new_val = val ^ 128;
            let set_cmd = vec![SET_START, cmd_byte, SET_MID, new_val];
            let set_resp = self.send_and_receive(&set_cmd).await?;
            if parse_set_ok(&set_resp) {
                Ok(())
            } else {
                Err(anyhow::anyhow!(
                    "Failed to toggle {}! Response = {:?}",
                    entity,
                    set_resp
                ))
            }
        } else {
            Err(anyhow::anyhow!("Failed to get current {} state", entity))
        }
    }

    pub async fn get_volume(&self) -> Result<Option<f32>> {
        let cmd = vec![GET_START, VOL_BYTE, GET_END];
        let resp = self.send_and_receive(&cmd).await?;
        Ok(parse_get_volume_response(&resp))
    }

    pub async fn set_volume(&self, volume: f32) -> Result<()> {
        let vol_clamped = volume.clamp(0.0, 1.0);
        let vol_byte = (vol_clamped * 100.0).round() as u8;
        let cmd = vec![SET_START, VOL_BYTE, SET_MID, vol_byte];
        let resp = self.send_and_receive(&cmd).await?;
        if parse_set_ok(&resp) {
            Ok(())
        } else {
            Err(anyhow::anyhow!(
                "Failed to set volume! Response = {:?}",
                resp
            ))
        }
    }

    pub async fn get_source(&self) -> Result<Option<SourceBytes>> {
        let cmd = vec![GET_START, SOURCE_BYTE, GET_END];
        let resp = self.send_and_receive(&cmd).await?;
        Ok(parse_get_source_response(&resp)
            .and_then(|byte| SourceBytes::try_from(byte).ok()))
    }

    pub async fn set_source(&self, source: SourceBytes) -> Result<()> {
        let raw_src_byte = source as u8;
        let cmd = vec![SET_START, SOURCE_BYTE, SET_MID, raw_src_byte];
        let resp = self.send_and_receive(&cmd).await?;
        if parse_set_ok(&resp) {
            Ok(())
        } else {
            Err(anyhow::anyhow!(
                "Failed to set source! Response = {:?}",
                resp
            ))
        }
    }

    pub async fn turn_off(&self) -> Result<()> {
        self.set_property_bit(SOURCE_BYTE, "power", true).await
    }

    pub async fn turn_on(&self) -> Result<()> {
        self.set_property_bit(SOURCE_BYTE, "power", false).await
    }

    pub async fn mute(&self) -> Result<()> {
        self.set_property_bit(VOL_BYTE, "mute", true).await
    }

    pub async fn unmute(&self) -> Result<()> {
        self.set_property_bit(VOL_BYTE, "mute", false).await
    }

    pub async fn toggle_mute(&self) -> Result<()> {
        self.toggle_property(VOL_BYTE, "mute").await
    }

    pub async fn toggle_power(&self) -> Result<()> {
        self.toggle_property(SOURCE_BYTE, "power").await
    }

    pub async fn increment_volume(&self) -> Result<Option<f32>> {
        if let Some(current_volume) = self.get_volume().await? {
            let new_volume = (current_volume + 0.05).clamp(0.0, 1.0);
            self.set_volume(new_volume).await?;
            Ok(Some(new_volume))
        } else {
            Ok(None)
        }
    }

    pub async fn decrement_volume(&self) -> Result<Option<f32>> {
        if let Some(current_volume) = self.get_volume().await? {
            let new_volume = (current_volume - 0.05).clamp(0.0, 1.0);
            self.set_volume(new_volume).await?;
            Ok(Some(new_volume))
        } else {
            Ok(None)
        }
    }
}

fn parse_get_volume_response(data: &[u8]) -> Option<f32> {
    if data.len() < 2 {
        return None;
    }
    let vol_byte = data[data.len() - 2];
    if vol_byte >= 128 {
        None
    } else {
        Some(vol_byte as f32 / 100.0)
    }
}

fn parse_get_raw_response(data: &[u8]) -> Option<u8> {
    if data.len() < 2 {
        return None;
    }
    Some(data[data.len() - 2])
}

fn parse_set_ok(data: &[u8]) -> bool {
    data.len() >= 2 && data[1] == RESPONSE_OK
}

fn parse_get_source_response(data: &[u8]) -> Option<u8> {
    if data.len() < 2 {
        return None;
    }
    Some(data[data.len() - 2])
}
