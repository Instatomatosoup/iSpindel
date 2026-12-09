//! Ende-zu-Ende: digitale Spindel (spindel-sim) → HTTP → Ingest-Endpunkt des Servers.

use std::net::SocketAddr;
use std::time::Duration;

use clap::Parser;
use garwerk::ingest::{self, INGEST_PATH, IngestOptions};
use spindel_sim::clock::SimClock;
use spindel_sim::config::{Cli, SimConfig};
use spindel_sim::sender::HttpSender;
use spindel_sim::spindle::{self, DigitalSpindle, RunSummary};

#[tokio::test]
async fn simulator_sendet_einen_tag_an_den_server() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}{INGEST_PATH}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(
            listener,
            ingest::router(IngestOptions {
                accept_sim_time: true,
            })
            .into_make_service_with_connect_info::<SocketAddr>(),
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
}
