//! HTTP-API für Sude und Auswertung (JSON). Später nutzt das Live-Dashboard
//! dieselben Endpunkte; bis dahin geht alles mit `curl`.
//!
//! | Methode | Pfad | Zweck |
//! |---|---|---|
//! | `GET`  | `/api/batches` | alle Sude, neuester zuerst |
//! | `POST` | `/api/batches` | Sud starten: `{"spindle_id": 1001, "name": "Altbier 1", "og_plato": 11.5}` |
//! | `POST` | `/api/batches/{id}/end` | Sud beenden, optional `{"ended_at": "…"}` |
//! | `GET`  | `/api/batches/{id}` | Sud mit Auswertung: Zusammenfassung + alle Punkte |
//!
//! `started_at`/`ended_at` sind optional (RFC 3339, UTC), Standard ist „jetzt“.
//! `spindle_id` als Zahl oder Text, wie im Paket der Spindel.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use garwerk_core::payload::DeviceId;
use serde::{Deserialize, Serialize};

use crate::config::ServerConfig;
use crate::processing::{self, Evaluation};
use crate::storage::{Batch, BatchError, NewBatch, Storage, StorageError};

#[derive(Debug)]
struct WebState {
    storage: Storage,
    config: Arc<ServerConfig>,
}

/// Router mit allen API-Endpunkten außer dem Empfang (siehe `ingest`).
pub fn router(storage: Storage, config: Arc<ServerConfig>) -> Router {
    Router::new()
        .route("/api/batches", get(list_batches).post(create_batch))
        .route("/api/batches/{id}", get(batch_with_evaluation))
        .route("/api/batches/{id}/end", post(end_batch))
        .with_state(Arc::new(WebState { storage, config }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateBatch {
    spindle_id: DeviceId,
    name: String,
    started_at: Option<DateTime<Utc>>,
    og_plato: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EndBatch {
    ended_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
struct BatchEvaluation {
    batch: Batch,
    /// Einheit, in der die Spindel sendet (`plato` oder `sg`); alle Werte unten in °P
    gravity_unit: garwerk_core::units::GravityUnit,
    #[serde(flatten)]
    evaluation: Evaluation,
}

async fn list_batches(State(state): State<Arc<WebState>>) -> Result<Json<Vec<Batch>>, ApiError> {
    Ok(Json(state.storage.batches().await?))
}

async fn create_batch(
    State(state): State<Arc<WebState>>,
    Json(req): Json<CreateBatch>,
) -> Result<(StatusCode, Json<Batch>), ApiError> {
    let new = NewBatch {
        spindle_id: req.spindle_id.to_string(),
        name: req.name,
        started_at: req.started_at.unwrap_or_else(Utc::now),
        og_plato: req.og_plato,
    };
    let batch = state.storage.create_batch(&new).await?;
    tracing::info!(
        "Sud #{} „{}“ gestartet: Spindel {}, ab {}",
        batch.id,
        batch.name,
        batch.spindle_id,
        batch.started_at.format("%Y-%m-%d %H:%M:%S UTC")
    );
    if state.config.spindle(&batch.spindle_id).is_none() {
        tracing::info!(
            "Spindel {} ist nicht in [[spindle]] eingetragen: Auswertung in °P mit den Werten aus [filter]",
            batch.spindle_id
        );
    }
    Ok((StatusCode::CREATED, Json(batch)))
}

/// Body optional: leer = jetzt beenden.
async fn end_batch(
    State(state): State<Arc<WebState>>,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Json<Batch>, ApiError> {
    let req: EndBatch = if body.iter().all(u8::is_ascii_whitespace) {
        EndBatch::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("ungültiges JSON: {e}")))?
    };
    let batch = state
        .storage
        .end_batch(id, req.ended_at.unwrap_or_else(Utc::now))
        .await?;
    tracing::info!("Sud #{} „{}“ beendet", batch.id, batch.name);
    Ok(Json(batch))
}

async fn batch_with_evaluation(
    State(state): State<Arc<WebState>>,
    Path(id): Path<i64>,
) -> Result<Json<BatchEvaluation>, ApiError> {
    let batch = state
        .storage
        .batch(id)
        .await?
        .ok_or(StorageError::Batch(BatchError::NotFound(id)))?;
    let measurements = state.storage.batch_measurements(&batch).await?;
    let unit = state.config.gravity_unit(&batch.spindle_id);
    let params = state.config.processing_for(&batch.spindle_id);
    let evaluation = processing::evaluate(&measurements, unit, batch.og_plato, &params);
    Ok(Json(BatchEvaluation {
        batch,
        gravity_unit: unit,
        evaluation,
    }))
}

/// Fehlerantwort: Text mit passendem Statuscode.
#[derive(Debug)]
enum ApiError {
    BadRequest(String),
    Storage(StorageError),
}

impl From<StorageError> for ApiError {
    fn from(e: StorageError) -> Self {
        Self::Storage(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Storage(StorageError::Batch(e)) => match e {
                BatchError::NotFound(_) => StatusCode::NOT_FOUND,
                BatchError::AlreadyRunning { .. }
                | BatchError::Overlaps { .. }
                | BatchError::AlreadyEnded(_) => StatusCode::CONFLICT,
                BatchError::EndNotAfterStart { .. }
                | BatchError::EmptyName
                | BatchError::EmptySpindleId
                | BatchError::InvalidOg(_) => StatusCode::BAD_REQUEST,
            },
            Self::Storage(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let message = match self {
            Self::BadRequest(m) => m,
            Self::Storage(e) => {
                if status == StatusCode::INTERNAL_SERVER_ERROR {
                    tracing::error!("API: {e}");
                }
                e.to_string()
            }
        };
        (status, message).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Cli, ServerConfig};
    use crate::ingest::Measurement;
    use clap::Parser;
    use garwerk_core::payload::{IspindelPayload, TempUnit};
    use serde_json::{Value, json};

    async fn start() -> (String, Storage) {
        start_with_config("").await
    }

    async fn start_with_config(toml: &str) -> (String, Storage) {
        let config = ServerConfig::from_toml(
            toml,
            std::path::Path::new("garwerk.toml"),
            &Cli::parse_from(["garwerk"]),
        )
        .unwrap();
        let storage = Storage::open_in_memory().await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = router(storage.clone(), Arc::new(config));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, storage)
    }

    async fn store(s: &Storage, id: u32, t: &str, gravity: f64) {
        let p = IspindelPayload {
            name: "S".into(),
            id: DeviceId::Number(id),
            token: None,
            angle_deg: 40.0,
            temperature: 18.0,
            temp_units: TempUnit::Celsius,
            battery_v: 4.0,
            gravity,
            interval_s: 900,
            rssi_dbm: -70,
            sim_time: None,
        };
        let raw = serde_json::to_string(&p).unwrap();
        s.insert(&Measurement::new(p, t.parse().unwrap(), false), &raw)
            .await
            .unwrap();
    }

    fn client() -> reqwest::Client {
        reqwest::Client::new()
    }

    #[tokio::test]
    async fn sud_starten_auswerten_beenden() {
        let (base, storage) = start().await;
        store(&storage, 1001, "2026-12-01T10:00:00Z", 11.6).await;
        store(&storage, 1001, "2026-12-01T10:15:00Z", 11.5).await;

        let res = client()
            .post(format!("{base}/api/batches"))
            .json(&json!({"spindle_id": 1001, "name": "Altbier 1",
                          "started_at": "2026-12-01T09:00:00Z", "og_plato": 11.5}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let batch: Value = res.json().await.unwrap();
        assert_eq!(batch["id"], 1);
        assert_eq!(batch["spindle_id"], "1001");
        assert_eq!(batch["ended_at"], Value::Null);

        let eval: Value = client()
            .get(format!("{base}/api/batches/1"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(eval["batch"]["name"], "Altbier 1");
        assert_eq!(eval["gravity_unit"], "plato");
        assert_eq!(eval["points"].as_array().unwrap().len(), 2);
        assert_eq!(eval["summary"]["measurement_count"], 2);
        assert_eq!(eval["summary"]["og_source"], "manual");
        assert_eq!(eval["points"][0]["outcome"], "start");

        // Beenden ohne Body = jetzt
        let res = client()
            .post(format!("{base}/api/batches/1/end"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let list: Value = client()
            .get(format!("{base}/api/batches"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_ne!(list[0]["ended_at"], Value::Null);
    }

    #[tokio::test]
    async fn fehler_mit_passendem_status() {
        let (base, _) = start().await;
        let create = |body: Value| {
            let base = base.clone();
            async move {
                client()
                    .post(format!("{base}/api/batches"))
                    .json(&body)
                    .send()
                    .await
                    .unwrap()
            }
        };
        assert_eq!(
            create(json!({"spindle_id": 1, "name": "A"})).await.status(),
            StatusCode::CREATED
        );
        // zweiter laufender Sud derselben Spindel
        let res = create(json!({"spindle_id": "1", "name": "B"})).await;
        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert!(res.text().await.unwrap().contains("laufenden Sud"));
        // ungültige Eingaben
        assert_eq!(
            create(json!({"spindle_id": 2, "name": ""})).await.status(),
            StatusCode::BAD_REQUEST
        );
        assert!(
            create(json!({"spindle_id": 2}))
                .await
                .status()
                .is_client_error()
        );
        assert!(
            create(json!({"spindle_id": 2, "name": "X", "tippfehler": 1}))
                .await
                .status()
                .is_client_error()
        );
        // unbekannter Sud
        let res = client()
            .get(format!("{base}/api/batches/99"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let res = client()
            .post(format!("{base}/api/batches/1/end"))
            .body("kein json")
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn spindel_in_sg_wird_umgerechnet() {
        let (base, storage) = start_with_config("[[spindle]]\nid = 7\ngravity_unit = \"sg\"").await;
        store(&storage, 7, "2026-12-01T10:00:00Z", 1.048).await;
        client()
            .post(format!("{base}/api/batches"))
            .json(&json!({"spindle_id": 7, "name": "SG", "started_at": "2026-12-01T09:00:00Z"}))
            .send()
            .await
            .unwrap();
        let eval: Value = client()
            .get(format!("{base}/api/batches/1"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(eval["gravity_unit"], "sg");
        let g = eval["points"][0]["gravity_plato"].as_f64().unwrap();
        assert!((g - 11.9).abs() < 0.1, "{g}");
    }
}
