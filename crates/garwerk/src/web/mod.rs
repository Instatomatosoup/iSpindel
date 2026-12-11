//! Alles, was der Server außer dem Empfang (`ingest`) über HTTP anbietet:
//!
//! - `dashboard`: Webseiten fürs Handy und der PDF-Bericht
//! - `api`: JSON-Schnittstelle für Sude und Auswertung (`/api/…`)

use std::sync::Arc;

use axum::Router;

use crate::config::ServerConfig;
use crate::report::Report;
use crate::storage::Storage;

mod api;
mod dashboard;

#[derive(Debug)]
struct WebState {
    storage: Storage,
    config: Arc<ServerConfig>,
    report: Report,
}

/// Router mit Dashboard und API. Legt die PDF-Vorlage samt Schriften einmal an.
pub fn router(storage: Storage, config: Arc<ServerConfig>) -> Router {
    let state = Arc::new(WebState {
        storage,
        config,
        report: Report::new(),
    });
    dashboard::router().merge(api::router()).with_state(state)
}
