//! Ende-zu-Ende: Spindel im Zeitraffer → HTTP → kleiner Testserver.
//!
//! Läuft in echter Zeit (Netzwerk und angehaltene tokio-Zeit vertragen sich nicht),
//! aber mit so starkem Zeitraffer, dass ein simulierter Tag nur Millisekunden dauert.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use clap::Parser;
use garwerk_core::payload::IspindelPayload;
use spindel_sim::clock::SimClock;
use spindel_sim::config::{Cli, SimConfig};
use spindel_sim::sender::HttpSender;
use spindel_sim::spindle::{self, DigitalSpindle, RunSummary};

type Received = Arc<Mutex<Vec<IspindelPayload>>>;

/// 1 Tag Pils, 15-min-Intervall: 97 Messungen (Tag 0 bis einschließlich Tag 1)
fn config(url: &str) -> SimConfig {
    let toml = format!(
        r#"
        target_url = "{url}"
        time_lapse = 900000   # 15 min Simulationszeit = 1 ms
        seed = 3

        [[spindle]]
        name = "Pils"
        id = 1002
        stop_after = "1d"

        [spindle.fermentation]
        yeast = "untergaerig"
        og_plato = 12.5
        fg_plato = 2.3
        lag = "1d"
        duration = "10d"

        [spindle.controller]
        "#
    );
    SimConfig::from_toml(&toml, &Cli::parse_from(["spindel-sim"])).unwrap()
}

/// Startet einen Testserver, der alle Pakete sammelt; antwortet mit `status`.
async fn test_server(status: StatusCode) -> (String, Received) {
    let received: Received = Arc::default();
    let app = Router::new()
        .route(
            "/api/ispindel",
            post(
                move |State(store): State<Received>, Json(p): Json<IspindelPayload>| async move {
                    store.lock().unwrap().push(p);
                    status
                },
            ),
        )
        .with_state(received.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api/ispindel", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, received)
}

async fn run_once(url: &str) -> RunSummary {
    let mut config = config(url);
    let clock = SimClock::start(config.time_lapse).unwrap();
    let sender = HttpSender::new(config.target_url.clone()).unwrap();
    let spindle = DigitalSpindle::new(config.spindles.remove(0)).unwrap();
    tokio::time::timeout(
        Duration::from_secs(30),
        spindle::run(spindle, clock, sender),
    )
    .await
    .expect("Lauf dauert zu lange")
}

#[tokio::test]
async fn pakete_kommen_vollstaendig_und_in_simulierter_zeit_an() {
    let (url, received) = test_server(StatusCode::OK).await;
    let summary = run_once(&url).await;
    assert_eq!(
        summary,
        RunSummary {
            sent: 97,
            failed: 0
        }
    );

    let packets = received.lock().unwrap().clone();
    assert_eq!(packets.len(), 97);
    assert!(
        packets
            .iter()
            .all(|p| p.name == "Pils" && p.interval_s == 900)
    );

    // sim_time: lückenlos im 15-min-Raster, obwohl in echt nur ~0,1 s vergangen sind
    let times: Vec<_> = packets.iter().map(|p| p.sim_time.unwrap()).collect();
    for pair in times.windows(2) {
        assert_eq!(pair[1] - pair[0], chrono::Duration::minutes(15));
    }
    assert_eq!(*times.last().unwrap() - times[0], chrono::Duration::days(1));

    // Plausible Messwerte: Start bei OG, Kühler zieht von 14 °C Abfülltemperatur nicht weg
    assert!(
        (packets[0].gravity - 12.5).abs() < 0.5,
        "{}",
        packets[0].gravity
    );
    assert!(
        packets
            .iter()
            .all(|p| (13.0..=15.0).contains(&p.temperature))
    );
}

#[tokio::test]
async fn server_fehler_verwirft_messungen() {
    let (url, received) = test_server(StatusCode::INTERNAL_SERVER_ERROR).await;
    let summary = run_once(&url).await;
    assert_eq!(
        summary,
        RunSummary {
            sent: 0,
            failed: 97
        }
    );
    // Der Server hat sie zwar bekommen, aber mit Fehler beantwortet
    assert_eq!(received.lock().unwrap().len(), 97);
}

#[tokio::test]
async fn server_nicht_erreichbar() {
    // Freien Port holen und sofort wieder freigeben: dort lauscht niemand
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api/ispindel", listener.local_addr().unwrap());
    drop(listener);
    let summary = run_once(&url).await;
    assert_eq!(
        summary,
        RunSummary {
            sent: 0,
            failed: 97
        }
    );
}
