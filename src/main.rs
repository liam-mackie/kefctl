use clap::{Parser, Subcommand};
use num_enum::TryFromPrimitive;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use anyhow::{Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Parser, Debug)]
#[command(author, version, about = "A minimal KEF speaker controller in Rust.")]
struct Cli {
    /// IP or hostname of the KEF speaker
    #[arg(long)]
    host: String,

    /// Port of the KEF speaker (defaults to 50001)
    #[arg(short, long, default_value_t = 50001)]
    port: u16,

    /// Subcommand: what to do
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Get the current volume (0..1) [None if muted]
    GetVolume,

    /// Set the volume (0..1). Values outside [0..1] are clamped.
    SetVolume {
        /// Desired volume in the range [0..1].
        volume: f32,
    },

    /// Get the current input source
    GetSource,

    /// Set the input source
    SetSource {
        #[arg(value_enum)]
        source: SourceBytes,
    },
}

// Constants from your Python script; simplified
const GET_START: u8 = b'G';
const GET_END: u8 = 128;
const SET_START: u8 = b'S';
const SET_MID: u8 = 129;
const RESPONSE_OK: u8 = 17; // The second byte in an "OK" response
// Our "Volume" command byte
const VOL_BYTE: u8 = b'%' as u8;
// "Source" command byte
const SOURCE_BYTE: u8 = b'0' as u8;

/// A tiny helper that constructs a "GET volume" message
fn get_volume_cmd() -> Vec<u8> {
    vec![GET_START, VOL_BYTE, GET_END]
}

/// A tiny helper that constructs a "SET volume" message, where `vol` is 0..100
fn set_volume_cmd(vol_0_to_100: u8) -> Vec<u8> {
    vec![SET_START, VOL_BYTE, SET_MID, vol_0_to_100]
}

/// A tiny helper that constructs a "GET source" message
fn get_source_cmd() -> Vec<u8> {
    vec![GET_START, SOURCE_BYTE, GET_END]
}

/// A tiny helper that constructs a "SET source" message
/// `src` is the raw byte you want to send (0..255).
fn set_source_cmd(src: u8) -> Vec<u8> {
    vec![SET_START, SOURCE_BYTE, SET_MID, src]
}

/// Send a single command, read a single response from the speaker.
async fn send_and_receive(host: &str, port: u16, command: &[u8]) -> Result<Vec<u8>> {
    // Make a TCP connection. For brevity, no complex retry logic.
    let addr = format!("{}:{}", host, port);
    let stream = TcpStream::connect(&addr)
        .await
        .with_context(|| format!("Failed to connect to KEF at {}", addr))?;

    // Split into read/write halves for convenience
    let (mut rx, mut tx) = stream.into_split();

    // Send the command
    tx.write_all(command).await.context("Failed to write to speaker")?;
    tx.flush().await.context("Failed to flush data")?;

    // Read up to 100 bytes with a timeout
    let mut buf = vec![0u8; 100];
    let read_fut = rx.read(&mut buf);
    let n = timeout(Duration::from_secs(2), read_fut)
        .await
        .context("Timed out waiting for reply")??;

    Ok(buf[..n].to_vec())
}

#[derive(clap::ValueEnum, Clone, Debug, Copy, TryFromPrimitive)]
#[repr(u8)]
enum SourceBytes {
    Bluetooth = 31,
    Aux = 26,
    Opt = 27,
    Wifi = 18,
}

fn parse_get_volume_response(data: &[u8]) -> Option<f32> {
    if data.len() < 2 {
        return None;
    }
    let vol_byte = data[data.len() - 2];
    if vol_byte >= 128 {
        // Means "muted"
        None
    } else {
        // Scale to [0..1]
        Some(vol_byte as f32 / 100.0)
    }
}

/// Check if the response indicates "OK" for a SET command
fn parse_set_ok(data: &[u8]) -> bool {
    if data.len() >= 2 && data[1] == RESPONSE_OK {
        true
    } else {
        false
    }
}

fn parse_get_source_response(data: &[u8]) -> Option<u8> {
    if data.len() < 2 {
        return None;
    }
    Some(data[data.len() - 2])
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::GetVolume => {
            let cmd = get_volume_cmd();
            let resp = send_and_receive(&cli.host, cli.port, &cmd).await?;
            match parse_get_volume_response(&resp) {
                Some(vol) => println!("Volume is: {:.2}", vol),
                None => println!("Speaker is muted or no valid response."),
            }
        }

        Command::SetVolume { volume } => {
            // clamp volume to 0..1
            let vol_clamped = volume.clamp(0.0, 1.0);
            let vol_byte = (vol_clamped * 100.0).round() as u8;
            let cmd = set_volume_cmd(vol_byte);
            let resp = send_and_receive(&cli.host, cli.port, &cmd).await?;
            if parse_set_ok(&resp) {
                println!("Volume successfully set to {:.2}", vol_clamped);
            } else {
                println!("Failed to set volume! Response = {:?}", resp);
            }
        }

        Command::GetSource => {
            let cmd = get_source_cmd();
            let resp = send_and_receive(&cli.host, cli.port, &cmd).await?;
            if let Some(src_byte) = parse_get_source_response(&resp) {
                if let Some(src_str) = SourceBytes::try_from(src_byte).ok() {
                    println!("Source is: {:?}", src_str);
                } else {
                    println!("Unknown source byte: {}", src_byte);
                }
            } else {
                println!("Failed to parse source from response: {:?}", resp);
            }
        }

        Command::SetSource { source } => {
            let raw_src_byte = source as u8;
            let cmd = set_source_cmd(raw_src_byte);
            let resp = send_and_receive(&cli.host, cli.port, &cmd).await?;
            if parse_set_ok(&resp) {
                println!("Source successfully set to '{:?}'", source);
            } else {
                println!("Failed to set source! Response = {:?}", resp);
            }
        }
    }

    Ok(())
}
