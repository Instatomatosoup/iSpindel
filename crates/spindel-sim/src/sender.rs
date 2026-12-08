//! Versand der Messpakete per HTTP POST (JSON), wie der generische HTTP-Sender
//! der iSpindel. Nur `http://`, ohne TLS.

use std::time::Duration;

use garwerk_core::payload::IspindelPayload;
use reqwest::{StatusCode, Url};

/// Längste Wartezeit auf den Server pro Messung (echte Zeit).
pub const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Fehler beim Senden. Die Spindel verwirft die Messung dann, wie die echte.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("HTTP-Client konnte nicht erstellt werden: {0}")]
    Client(reqwest::Error),
    #[error("Server nicht erreichbar: {0}")]
    Request(reqwest::Error),
    #[error("Server antwortet mit {0}")]
    Status(StatusCode),
}

/// Sendet an eine feste Ziel-URL. Günstig zu klonen (gemeinsamer Verbindungspool).
#[derive(Debug, Clone)]
pub struct HttpSender {
    client: reqwest::Client,
    url: Url,
}

impl HttpSender {
    pub fn new(url: Url) -> Result<Self, SendError> {
        let client = reqwest::Client::builder()
            .timeout(SEND_TIMEOUT)
            .user_agent(concat!("spindel-sim/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(SendError::Client)?;
        Ok(Self { client, url })
    }

    pub fn url(&self) -> &Url {
        &self.url
    }

    /// Sendet ein Paket. Erfolgreich ist jede 2xx-Antwort.
    pub async fn send(&self, payload: &IspindelPayload) -> Result<(), SendError> {
        let response = self
            .client
            .post(self.url.clone())
            .json(payload)
            .send()
            .await
            .map_err(SendError::Request)?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(SendError::Status(status))
        }
    }
}
