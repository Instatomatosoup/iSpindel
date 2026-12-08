//! `spindel-sim`: digitale iSpindel. Start: `cargo sim` (liest `./sim.toml`)
//!
//! Jede Spindel läuft als eigener tokio-Task. Beenden mit Ctrl-C, oder von selbst,
//! wenn alle Spindeln ihr `stop_after` erreicht haben.

use std::time::Duration;

use clap::Parser;
use spindel_sim::clock::SimClock;
use spindel_sim::config::{Cli, SimConfig};
use spindel_sim::sender::HttpSender;
use spindel_sim::spindle::{self, DigitalSpindle};
use tokio::task::JoinSet;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cli = Cli::parse();
    let config = SimConfig::load(&cli)?;
    for warning in &config.warnings {
        tracing::warn!("{warning}");
    }

    let clock = SimClock::start(config.time_lapse)?;
    let sender = HttpSender::new(config.target_url.clone())?;
    tracing::info!(
        "Sende an {}, Zeitraffer ×{}, Seed {}",
        config.target_url,
        config.time_lapse,
        config.seed
    );

    let real = |d| humantime::format_duration(round_ms(clock.sim_to_real(d)));
    let mut tasks = JoinSet::new();
    for setup in config.spindles {
        tracing::info!("Spindel {setup}");
        tracing::info!(
            "  echt: Messung alle {}, 95 % vergoren nach {}{}",
            real(setup.interval),
            real(setup.profile.duration()),
            setup
                .stop_after
                .map(|s| format!(", Ende nach {}", real(s)))
                .unwrap_or_default(),
        );
        let name = setup.name.clone();
        let spindle = DigitalSpindle::new(setup)?;
        let sender = sender.clone();
        tasks.spawn(async move { (name, spindle::run(spindle, clock, sender).await) });
    }

    let all_done = async {
        while let Some(result) = tasks.join_next().await {
            match result {
                Ok((name, s)) => {
                    tracing::info!(
                        "„{name}“ fertig: {} gesendet, {} verloren",
                        s.sent,
                        s.failed
                    );
                }
                Err(e) => tracing::error!("Spindel-Task abgebrochen: {e}"),
            }
        }
    };
    tokio::select! {
        () = all_done => tracing::info!("Alle Spindeln fertig"),
        result = tokio::signal::ctrl_c() => {
            result?;
            tracing::info!("Ctrl-C: Simulation beendet");
        }
    }
    Ok(())
}

/// Auf Millisekunden runden, damit die Anzeige lesbar bleibt.
fn round_ms(d: Duration) -> Duration {
    Duration::from_millis(d.as_millis().try_into().unwrap_or(u64::MAX))
}
