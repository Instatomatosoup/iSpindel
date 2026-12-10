//! Ende-zu-Ende: digitale Spindel (spindel-sim) → HTTP → Ingest-Endpunkt → Datenbank.

use std::net::SocketAddr;
use std::time::Duration;

use clap::Parser;
use garwerk::config::default_processing_params;
use garwerk::ingest::{self, INGEST_PATH, IngestOptions, TimestampSource};
use garwerk::processing;
use garwerk::storage::{NewBatch, Storage};
use garwerk_core::units::GravityUnit;
use spindel_sim::clock::SimClock;
use spindel_sim::config::{Cli, SimConfig};
use spindel_sim::sender::HttpSender;
use spindel_sim::spindle::{self, DigitalSpindle, RunSummary};

#[tokio::test]
async fn simulator_sendet_einen_tag_an_den_server() {
    let storage = Storage::open_in_memory().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}{INGEST_PATH}", listener.local_addr().unwrap());
    let app = ingest::router(
        IngestOptions {
            accept_sim_time: true,
            ..IngestOptions::default()
        },
        storage.clone(),
    );
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    // Altbier aus der Beispielkonfiguration, 1 Tag, 15 min Simulationszeit = 1 ms
    let example = include_str!("../../spindel-sim/sim.example.toml")
        .replace(r#"stop_after = "8d""#, r#"stop_after = "1d""#);
    let cli = Cli::parse_from([
        "spindel-sim",
        "--target-url",
        &url,
        "--time-lapse",
        "900000",
    ]);
    let mut config = SimConfig::from_toml(&example, &cli).unwrap();
    let setup = config.spindles.remove(0);
    assert_eq!(setup.name, "Altbier");
    let profile = setup.profile.clone();

    let clock = SimClock::start(config.time_lapse).unwrap();
    let sender = HttpSender::new(config.target_url.clone()).unwrap();
    let spindle = DigitalSpindle::new(setup).unwrap();
    let summary = tokio::time::timeout(
        Duration::from_secs(30),
        spindle::run(spindle, clock, sender),
    )
    .await
    .expect("Lauf dauert zu lange");

    // Jede der 97 Messungen (Tag 0 bis einschließlich Tag 1) wurde mit 200 angenommen
    assert_eq!(
        summary,
        RunSummary {
            sent: 97,
            failed: 0
        }
    );

    // Alle 97 gespeichert, mit Simulationszeit im 15-min-Takt über genau einen Tag
    let stored = storage
        .between(
            "1001",
            "2000-01-01T00:00:00Z".parse().unwrap(),
            "2100-01-01T00:00:00Z".parse().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stored.len(), 97);
    assert!(stored.iter().all(|m| m.source == TimestampSource::SimTime));
    for pair in stored.windows(2) {
        assert_eq!(
            pair[1].timestamp - pair[0].timestamp,
            chrono::TimeDelta::minutes(15)
        );
    }

    // Sud über den ganzen Lauf, Auswertung mit den Standard-Filterwerten
    let batch = storage
        .create_batch(&NewBatch {
            spindle_id: "1001".into(),
            name: "Altbier".into(),
            started_at: stored[0].timestamp,
            og_plato: Some(11.5),
        })
        .await
        .unwrap();
    let measurements = storage.batch_measurements(&batch).await.unwrap();
    assert_eq!(measurements.len(), 97);
    let evaluation = processing::evaluate(
        &measurements,
        GravityUnit::Plato,
        batch.og_plato,
        &default_processing_params(),
    );
    let summary = evaluation.summary.unwrap();
    assert_eq!(summary.restart_count, 0);
    // Nach einem Tag (12 h Anlauf): gefilterter Extrakt nah an der wahren Kurve
    let truth = profile.gravity_at(Duration::from_secs(86_400)).value();
    assert!(
        (summary.gravity_plato - truth).abs() < 0.3,
        "gefiltert {} vs. wahr {truth}",
        summary.gravity_plato
    );
}
