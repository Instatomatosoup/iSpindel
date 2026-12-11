//! `garwerk`: Server der Keller-Station. Start: `cargo server`

use std::io::IsTerminal;
use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Context;
use chrono::Utc;
use clap::Parser;
use garwerk::clock::{self, ClockCheck};
use garwerk::config::{Cli, ConfigSource, DEFAULT_CONFIG_FILE, ServerConfig};
use garwerk::ingest::{self, INGEST_PATH, IngestOptions};
use garwerk::storage::Storage;
use garwerk::web;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = ServerConfig::load(&Cli::parse())?;

    tracing_subscriber::fmt()
        // RUST_LOG hat Vorrang vor [log] level
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&config.log_level)),
        )
        // Farbcodes nur im Terminal; als systemd-Dienst landen sie sonst als
        // Steuerzeichen im Journal
        .with_ansi(std::io::stdout().is_terminal())
        .init();

    match &config.source {
        ConfigSource::File(path) => tracing::info!("Konfiguration: {}", path.display()),
        ConfigSource::Defaults => tracing::info!(
            "Konfiguration: Standardwerte ({DEFAULT_CONFIG_FILE} nicht vorhanden, \
             Vorlage: crates/garwerk/garwerk.example.toml)"
        ),
    }

    let filter = config.processing.gravity;
    tracing::info!(
        "Filter: Messrauschen {} °P, rate_change_sd {}, Ausreißer ab {} σ; {} Spindel(n) eingetragen",
        filter.measurement_sd_plato,
        filter.rate_change_sd,
        filter.outlier_sigma,
        config.spindles.len()
    );

    // Uhrzeit-Prüfung beim Start; bei jedem Empfang erneut (siehe ingest)
    let not_before = clock::build_time();
    ClockCheck::new(not_before).observe_and_log(Utc::now());

    let storage = Storage::open(&config.db_path)
        .await
        .with_context(|| format!("Datenbank {} nicht nutzbar", config.db_path.display()))?;
    tracing::info!(
        "Datenbank: {} ({} Messungen gespeichert)",
        config.db_path.display(),
        storage.count().await?
    );

    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("kann nicht auf {} lauschen (Port belegt?)", config.listen))?;
    let addr = listener.local_addr()?;
    tracing::info!("Empfange iSpindel-Daten: POST http://{addr}{INGEST_PATH} (Beenden mit Ctrl-C)");
    tracing::info!(
        "Dashboard: http://{addr}/{}",
        if addr.ip().is_unspecified() {
            " (0.0.0.0 = auf allen Adressen dieses Rechners, im Browser z. B. localhost oder die IP)"
        } else {
            ""
        }
    );
    if config.accept_sim_time {
        tracing::info!("Zeitstempel: sim_time aus dem Paket, falls vorhanden (Simulator-Modus)");
    } else {
        tracing::info!("Zeitstempel: Empfangszeit (sim_time wird ignoriert)");
    }
    let options = IngestOptions {
        accept_sim_time: config.accept_sim_time,
        clock_not_before: Some(not_before),
    };

    let app = ingest::router(options, storage.clone())
        .merge(web::router(storage.clone(), Arc::new(config)));
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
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
