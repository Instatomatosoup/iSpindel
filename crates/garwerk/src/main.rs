//! `garwerk`: Server der Keller-Station. Start: `cargo server`

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    tracing::info!("garwerk gestartet (noch ohne Funktion)");
    Ok(())
}
