use clap::{Parser, Subcommand};
use kefctl::kef_control::{KefClient, SourceBytes};
use anyhow::{Context, Result};

#[derive(Parser, Debug)]
#[command(author, version, about = "A minimal KEF speaker controller in Rust.")]
struct Cli {
    /// IP or hostname of the KEF speaker
    #[arg(long, env = "KEF_HOST")]
    host: Option<String>,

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

    /// Mute the speaker
    Mute,

    /// Unmute the speaker
    Unmute,

    /// Get the current input source
    GetSource,

    /// Set the input source
    SetSource {
        #[arg(value_enum)]
        source: SourceBytes,
    },

    /// Turn the speaker off
    TurnOff,

    /// Turn the speaker on
    TurnOn,
    
    /// Toggle mute state
    ToggleMute,
    /// Toggle power state
    TogglePower,

    /// Increment volume by 5%
    IncrementVolume,

    /// Decrement volume by 5%
    DecrementVolume,

    /// Generate shell completions
    GenerateCompletion {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    if let Command::GenerateCompletion { shell } = cli.command {
        let mut cmd = <Cli as clap::CommandFactory>::command();
        let cmd_name = cmd.get_name().to_string();
        clap_complete::generate(shell, &mut cmd, cmd_name, &mut std::io::stdout());
        return Ok(());
    }

    let client = KefClient::new(cli.host.context("Host must be set")?, cli.port);

    match cli.command {
        Command::GetVolume => {
            if let Some(vol) = client.get_volume().await? {
                println!("Volume is: {:.2}", vol);
            } else {
                println!("Speaker is muted or no valid response.");
            }
        }

        Command::SetVolume { volume } => {
            client.set_volume(volume).await?;
            println!("Volume successfully set to {:.2}", volume.clamp(0.0, 1.0));
        }

        Command::GetSource => {
            if let Some(src) = client.get_source().await? {
                println!("Source is: {:?}", src);
            } else {
                println!("Unknown source response");
            }
        }

        Command::SetSource { source } => {
            client.set_source(source).await?;
            println!("Source successfully set to '{:?}'", source);
        }

        Command::TurnOff => {
            client.turn_off().await?;
            println!("Speaker turned off");
        }

        Command::Mute => {
            client.mute().await?;
            println!("Speaker muted");
        }

        Command::Unmute => {
            client.unmute().await?;
            println!("Speaker unmuted");
        }

        Command::TurnOn => {
            client.turn_on().await?;
            println!("Speaker turned on");
        }

        Command::ToggleMute => {
            client.toggle_mute().await?;
            println!("Toggled mute");
        }

        Command::TogglePower => {
            client.toggle_power().await?;
            println!("Toggled power");
        }

        Command::IncrementVolume => {
            if let Some(vol) = client.increment_volume().await? {
                println!("Volume successfully set to {:.2}", vol);
            } else {
                println!("Speaker is muted or no valid response.");
            }
        }

        Command::DecrementVolume => {
            if let Some(vol) = client.decrement_volume().await? {
                println!("Volume successfully set to {:.2}", vol);
            } else {
                println!("Speaker is muted or no valid response.");
            }
        }
        Command::GenerateCompletion { .. } => {
            // This is handled above, but needs to be in the match statement
        }
    }

    Ok(())
}
