//! `spindel-sim`: digitale iSpindel. Start: `cargo sim`

mod clock;
mod config;
mod model;
mod sender;
mod spindle;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    tracing::info!("spindel-sim gestartet (noch ohne Funktion)");
    Ok(())
}
