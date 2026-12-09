//! Ingest: HTTP-Endpunkt (axum), empfängt iSpindel-JSON und macht daraus eine
//! [`Measurement`] mit Zeitstempel.
//!
//! Aktueller Stand: jede Messung wird nur im Terminal ausgegeben, noch nicht
//! gespeichert oder verarbeitet.
//!
//! Der Body wird selbst als JSON gelesen, **unabhängig vom `Content-Type`**: Ob
//! jede Firmware-Version den Header korrekt setzt, ist nicht geprüft, und ein
//! falscher Header soll keine Messung kosten.
//!
//! Antworten: `200` bei gültigem Paket, `400` mit Fehlertext bei ungültigem JSON.
//!
//! # Zeitstempel
//!
//! Die echte iSpindel sendet keinen Zeitstempel, also gilt die **Empfangszeit**.
//! Nur wenn der Server mit `--accept-sim-time` läuft und das Paket `sim_time`
//! enthält (Simulator im Zeitraffer), gilt stattdessen `sim_time`. Das Paket selbst
//! bleibt unverändert: der Zeitstempel gehört zur Messung, nicht zum Paket.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::StatusCode;
use axum::routing::post;
use chrono::{DateTime, Utc};
use garwerk_core::payload::{IspindelPayload, TempUnit};

/// Pfad, den man in der iSpindel (und im Simulator) als Ziel einträgt.
pub const INGEST_PATH: &str = "/api/ispindel";

/// Höchstens so viele Zeichen eines ungültigen Bodys landen im Log.
const LOG_PREVIEW_CHARS: usize = 200;

/// Einstellungen des Empfangs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IngestOptions {
    /// `sim_time` aus dem Paket als Zeitstempel übernehmen (nur für den Simulator)
    pub accept_sim_time: bool,
}

/// Woher der Zeitstempel einer Messung stammt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimestampSource {
    /// Empfangszeit am Server (Normalbetrieb, echte Spindel)
    Received,
    /// `sim_time` aus dem Paket (Simulator, nur mit `--accept-sim-time`)
    SimTime,
}

/// Ein empfangenes Paket mit dem Zeitstempel, unter dem es gilt.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub timestamp: DateTime<Utc>,
    pub source: TimestampSource,
    /// Unverändert, wie von der Spindel gesendet
    pub payload: IspindelPayload,
}

impl Measurement {
    /// Wählt den Zeitstempel: `sim_time`, wenn erlaubt und vorhanden, sonst `received_at`.
    pub fn new(
        payload: IspindelPayload,
        received_at: DateTime<Utc>,
        accept_sim_time: bool,
    ) -> Self {
        let (timestamp, source) = match payload.sim_time {
            Some(sim) if accept_sim_time => (sim, TimestampSource::SimTime),
            _ => (received_at, TimestampSource::Received),
        };
        Self {
            timestamp,
            source,
            payload,
        }
    }

    /// `sim_time` war im Paket, wurde aber nicht verwendet.
    pub fn sim_time_ignored(&self) -> bool {
        self.payload.sim_time.is_some() && self.source == TimestampSource::Received
    }
}

/// Gemeinsamer Zustand aller Anfragen.
#[derive(Debug, Default)]
struct IngestState {
    options: IngestOptions,
    /// Hinweis auf ignoriertes `sim_time` nur einmal pro Serverlauf
    warned_sim_time_ignored: AtomicBool,
}

impl IngestState {
    /// `true` genau beim ersten Mal, dass `sim_time` ignoriert wird.
    fn first_ignored_sim_time(&self, m: &Measurement) -> bool {
        m.sim_time_ignored() && !self.warned_sim_time_ignored.swap(true, Ordering::Relaxed)
    }
}

/// Router mit dem Empfangs-Endpunkt.
///
/// Muss mit `into_make_service_with_connect_info::<SocketAddr>()` gestartet werden,
/// damit die Absenderadresse bekannt ist.
pub fn router(options: IngestOptions) -> Router {
    let state = Arc::new(IngestState {
        options,
        ..IngestState::default()
    });
    Router::new()
        .route(INGEST_PATH, post(receive))
        .with_state(state)
}

async fn receive(
    State(state): State<Arc<IngestState>>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Result<StatusCode, (StatusCode, String)> {
    let received_at = Utc::now();
    match serde_json::from_slice::<IspindelPayload>(&body) {
        Ok(payload) => {
            let m = Measurement::new(payload, received_at, state.options.accept_sim_time);
            if state.first_ignored_sim_time(&m) {
                tracing::warn!(
                    "Paket enthält sim_time (Simulator?), der Server nutzt aber die Empfangszeit. \
                     Für Zeitraffer-Zeitstempel mit `cargo server --accept-sim-time` starten."
                );
            }
            tracing::info!("{} (von {})", describe(&m), from.ip());
            Ok(StatusCode::OK)
        }
        Err(e) => {
            tracing::warn!(
                "Ungültiges Paket von {}: {e}; Inhalt: {}",
                from.ip(),
                preview(&body)
            );
            Err((
                StatusCode::BAD_REQUEST,
                format!("ungültiges iSpindel-JSON: {e}"),
            ))
        }
    }
}

/// Eine Zeile mit Zeitstempel und allen Feldern des Pakets, für das Terminal.
pub fn describe(m: &Measurement) -> String {
    let p = &m.payload;
    let source = match m.source {
        TimestampSource::Received => "Empfang",
        TimestampSource::SimTime => "sim_time",
    };
    let unit = match p.temp_units {
        TempUnit::Celsius => String::new(),
        other => format!(" (gesendet {:.2} {other:?})", p.temperature),
    };
    let mut line = format!(
        "{} UTC ({source}) „{}“ (ID {}): {:.2} °P, Winkel {:.2}°, {:.2} °C{unit}, Akku {:.2} V, RSSI {} dBm, Intervall {} s",
        m.timestamp.format("%Y-%m-%d %H:%M:%S"),
        p.name,
        p.id,
        p.gravity,
        p.angle_deg,
        p.temperature_c(),
        p.battery_v,
        p.rssi_dbm,
        p.interval_s,
    );
    if p.token.is_some() {
        line.push_str(", mit Token");
    }
    if m.sim_time_ignored() {
        line.push_str(", sim_time ignoriert");
    }
    line
}

/// Anfang des Bodys als Text, für die Fehlersuche im Log.
fn preview(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let mut short: String = text.chars().take(LOG_PREVIEW_CHARS).collect();
    if text.chars().count() > LOG_PREVIEW_CHARS {
        short.push('…');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;
    use garwerk_core::payload::DeviceId;

    /// Startet den Router auf einem freien Port, liefert die Ziel-URL.
    async fn start() -> String {
        start_with(IngestOptions::default()).await
    }

    async fn start_with(options: IngestOptions) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}{INGEST_PATH}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(
                listener,
                router(options).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        url
    }

    async fn post_raw(url: &str, body: &str, content_type: Option<&str>) -> reqwest::Response {
        let mut request = reqwest::Client::new().post(url).body(body.to_owned());
        if let Some(ct) = content_type {
            request = request.header("content-type", ct);
        }
        request.send().await.unwrap()
    }

    const ORIGINAL: &str = r#"{"name":"iSpindel001","ID":1234567,"angle":48.25,"temperature":14.0625,"temp_units":"C","battery":4.05,"gravity":11.8,"interval":900,"RSSI":-71}"#;

    #[tokio::test]
    async fn gueltiges_paket_wird_angenommen() {
        let url = start().await;
        let res = post_raw(&url, ORIGINAL, Some("application/json")).await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn content_type_ist_egal() {
        let url = start().await;
        assert_eq!(
            post_raw(&url, ORIGINAL, None).await.status(),
            StatusCode::OK
        );
        assert_eq!(
            post_raw(&url, ORIGINAL, Some("text/plain")).await.status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn gravitymon_format_wird_angenommen() {
        let url = start().await;
        let body = r#"{"name":"gravmon","ID":"2E6753","token":"gravmon","interval":900,"temperature":20.5,"temp_units":"C","gravity":1.0050,"angle":45.34,"battery":3.67,"rssi":-12,"corr-gravity":1.0050,"gravity-unit":"G","run-time":6}"#;
        assert_eq!(post_raw(&url, body, None).await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn ungueltiges_json_gibt_400_mit_grund() {
        let url = start().await;
        let res = post_raw(&url, r#"{"name":"x"}"#, None).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let text = res.text().await.unwrap();
        assert!(text.contains("missing field"), "{text}");

        let res = post_raw(&url, "kein json", None).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn falscher_pfad_und_methode() {
        let url = start().await;
        let other = url.replace(INGEST_PATH, "/api/anderes");
        assert_eq!(
            post_raw(&other, ORIGINAL, None).await.status(),
            StatusCode::NOT_FOUND
        );
        let get = reqwest::get(&url).await.unwrap();
        assert_eq!(get.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    fn payload(sim_time: Option<&str>) -> IspindelPayload {
        IspindelPayload {
            name: "Pils".into(),
            id: DeviceId::Number(1002),
            token: None,
            angle_deg: 48.339,
            temperature: 68.0,
            temp_units: TempUnit::Fahrenheit,
            battery_v: 4.094,
            gravity: 12.41,
            interval_s: 900,
            rssi_dbm: -72,
            sim_time: sim_time.map(|t| t.parse().unwrap()),
        }
    }

    fn received() -> DateTime<Utc> {
        "2026-12-08T17:00:00Z".parse().unwrap()
    }

    const SIM: &str = "2027-01-20T15:36:00Z";

    #[test]
    fn zeitstempel_aus_sim_time_nur_wenn_erlaubt() {
        let m = Measurement::new(payload(Some(SIM)), received(), true);
        assert_eq!(m.timestamp, SIM.parse::<DateTime<Utc>>().unwrap());
        assert_eq!(m.source, TimestampSource::SimTime);
        assert!(!m.sim_time_ignored());

        let m = Measurement::new(payload(Some(SIM)), received(), false);
        assert_eq!(m.timestamp, received());
        assert_eq!(m.source, TimestampSource::Received);
        assert!(m.sim_time_ignored());
    }

    #[test]
    fn ohne_sim_time_immer_empfangszeit() {
        for accept in [true, false] {
            let m = Measurement::new(payload(None), received(), accept);
            assert_eq!(m.timestamp, received());
            assert_eq!(m.source, TimestampSource::Received);
            assert!(!m.sim_time_ignored());
        }
    }

    #[test]
    fn paket_bleibt_unveraendert() {
        let m = Measurement::new(payload(Some(SIM)), received(), true);
        assert_eq!(m.payload, payload(Some(SIM)));
    }

    #[test]
    fn hinweis_auf_ignoriertes_sim_time_nur_einmal() {
        let state = IngestState::default();
        let with_sim = Measurement::new(payload(Some(SIM)), received(), false);
        let without = Measurement::new(payload(None), received(), false);
        assert!(!state.first_ignored_sim_time(&without));
        assert!(state.first_ignored_sim_time(&with_sim));
        assert!(!state.first_ignored_sim_time(&with_sim));
    }

    #[test]
    fn beschreibung_enthaelt_zeitstempel_und_alle_felder() {
        let m = Measurement::new(payload(Some(SIM)), received(), true);
        assert_eq!(
            describe(&m),
            "2027-01-20 15:36:00 UTC (sim_time) „Pils“ (ID 1002): 12.41 °P, Winkel 48.34°, \
             20.00 °C (gesendet 68.00 Fahrenheit), Akku 4.09 V, RSSI -72 dBm, Intervall 900 s"
        );
        let m = Measurement::new(payload(Some(SIM)), received(), false);
        let line = describe(&m);
        assert!(
            line.starts_with("2026-12-08 17:00:00 UTC (Empfang)"),
            "{line}"
        );
        assert!(line.ends_with(", sim_time ignoriert"), "{line}");
    }

    #[tokio::test]
    async fn mit_und_ohne_schalter_wird_angenommen() {
        let body = serde_json::to_string(&payload(Some(SIM))).unwrap();
        for accept_sim_time in [true, false] {
            let url = start_with(IngestOptions { accept_sim_time }).await;
            assert_eq!(post_raw(&url, &body, None).await.status(), StatusCode::OK);
        }
    }

    #[test]
    fn vorschau_wird_gekuerzt() {
        let long = "x".repeat(500);
        let short = preview(long.as_bytes());
        assert_eq!(short.chars().count(), LOG_PREVIEW_CHARS + 1);
        assert!(short.ends_with('…'));
        assert_eq!(preview(b"kurz"), "kurz");
    }
}
