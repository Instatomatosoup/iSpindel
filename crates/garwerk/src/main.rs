//! `garwerk`: Server der Keller-Station. Start: `cargo server`

use std::net::SocketAddr;

use anyhow::Context;
use clap::Parser;
use garwerk::config::Cli;
use garwerk::ingest::{self, INGEST_PATH, IngestOptions};
use garwerk::storage::Storage;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cli = Cli::parse();
    let storage = Storage::open(&cli.db)
        .await
        .with_context(|| format!("Datenbank {} nicht nutzbar", cli.db.display()))?;
    tracing::info!(
        "Datenbank: {} ({} Messungen gespeichert)",
        cli.db.display(),
        storage.count().await?
    );

    let listener = tokio::net::TcpListener::bind(cli.listen)
        .await
        .with_context(|| format!("kann nicht auf {} lauschen (Port belegt?)", cli.listen))?;
    tracing::info!(
        "Empfange iSpindel-Daten: POST http://{}{INGEST_PATH} (Beenden mit Ctrl-C)",
        listener.local_addr()?
    );
    if cli.accept_sim_time {
        tracing::info!("Zeitstempel: sim_time aus dem Paket, falls vorhanden (Simulator-Modus)");
    } else {
        tracing::info!("Zeitstempel: Empfangszeit (sim_time wird ignoriert)");
    }
    let options = IngestOptions {
        accept_sim_time: cli.accept_sim_time,
    };

    axum::serve(
        listener,
        ingest::router(options, storage.clone())
            .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        // Schlägt das Abfangen fehl, läuft der Server einfach weiter bis zum Kill
        if tokio::signal::ctrl_c().await.is_ok() {
            tracing::info!("Ctrl-C: Server beendet");
        }
    })
    .await?;
    // Sauber schließen: SQLite schreibt das WAL zurück in die Datenbankdatei
    storage.close().await;
    Ok(())
}
