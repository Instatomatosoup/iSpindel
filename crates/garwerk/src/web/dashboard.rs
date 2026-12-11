//! Dashboard: Webseiten fürs Handy und der PDF-Bericht. Der Server baut die
//! fertigen Seiten (HTML mit `maud`, Diagramme als SVG); im Browser läuft nur ein
//! kleines Skript, das die Seite aktuell hält (`assets/app.js`).
//!
//! | Pfad | Seite |
//! |---|---|
//! | `/` | Übersicht: laufende Sude, Spindeln, abgefüllte Sude |
//! | `/sud/neu` | Formular „Neuer Sud“ (`POST` legt ihn an) |
//! | `/sud/{id}` | Sud mit Kennzahlen und Diagrammen |
//! | `/sud/{id}/beenden` | `POST`: abgefüllt, Messung beenden (Zeitpunkt optional) |
//! | `/sud/{id}/bericht.pdf` | Gärbericht als PDF |
//! | `/sud/{id}/tag/{n}` | Rückblick: Stand am Ende von Gärtag `n`, so wie damals |
//! | `/sud/{id}/tag/{n}/bericht.pdf` | Zwischenbericht dieses Tages als PDF |

use std::sync::Arc;

use axum::Router;
use axum::extract::{Form, Path, State};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use chrono::{DateTime, Local, NaiveDateTime, TimeDelta, Utc};
use maud::{DOCTYPE, Markup, PreEscaped, html};
use serde::Deserialize;

use super::WebState;
use super::api::status_of;
use crate::charts;
use crate::config::ServerConfig;
use crate::display::{BatchView, ago, date_of_day, date_time, day_start, de, weekday_date};
use crate::ingest::Measurement;
use crate::processing::{self, Evaluation};
use crate::storage::{Batch, BatchError, NewBatch, SpindleSeen, StorageError};

pub(super) fn router() -> Router<Arc<WebState>> {
    Router::new()
        .route("/", get(overview))
        .route("/sud/neu", get(new_batch_form).post(create_batch))
        .route("/sud/{id}", get(batch_page))
        .route("/sud/{id}/beenden", post(end_batch))
        .route("/sud/{id}/bericht.pdf", get(report_pdf))
        .route("/sud/{id}/tag/{day}", get(day_page))
        .route("/sud/{id}/tag/{day}/bericht.pdf", get(day_report_pdf))
        .route("/static/style.css", get(style))
        .route("/static/app.js", get(script))
}

// ---- Daten laden ----

/// Ein Sud mit Auswertung, wie ihn Seite und Bericht brauchen.
struct Loaded {
    batch: Batch,
    measurements: Vec<Measurement>,
    evaluation: Evaluation,
    /// Sendeintervall der Spindel (letzte Messung)
    interval: Option<TimeDelta>,
    spindle_name: String,
    /// Rückblick: Gärtag und Mitternacht an seinem Ende
    as_of: Option<(u32, DateTime<Utc>)>,
}

impl Loaded {
    fn view(&self, config: &ServerConfig, now: DateTime<Utc>) -> BatchView<'_> {
        BatchView {
            batch: &self.batch,
            evaluation: &self.evaluation,
            interval: self.interval,
            // Rückblick: „jetzt“ ist das Ende jenes Tages
            now: self.as_of.map(|(_, end)| end).unwrap_or(now),
            provisional_hours: config.dashboard.provisional_hours,
            as_of_day: self.as_of.map(|(day, _)| day),
        }
    }

    /// Stand am Ende von Gärtag `day`: nur die Messungen vor Mitternacht, so
    /// ausgewertet wie damals (der Sud lief da noch).
    fn until_day(&self, config: &ServerConfig, day: u32) -> Loaded {
        let end = day_start(date_of_day(self.batch.started_at, day) + TimeDelta::days(1));
        let measurements: Vec<Measurement> = self
            .measurements
            .iter()
            .filter(|m| m.timestamp < end)
            .cloned()
            .collect();
        let mut batch = self.batch.clone();
        batch.ended_at = None;
        Loaded {
            evaluation: evaluate_for(config, &batch, &measurements),
            batch,
            measurements,
            interval: self.interval,
            spindle_name: self.spindle_name.clone(),
            as_of: Some((day, end)),
        }
    }
}

fn evaluate_for(config: &ServerConfig, batch: &Batch, measurements: &[Measurement]) -> Evaluation {
    let unit = config.gravity_unit(&batch.spindle_id);
    let params = config.processing_for(&batch.spindle_id);
    processing::evaluate(measurements, unit, batch.og_plato, &params)
}

async fn load(state: &WebState, batch: Batch) -> Result<Loaded, StorageError> {
    let measurements = state.storage.batch_measurements(&batch).await?;
    let evaluation = evaluate_for(&state.config, &batch, &measurements);
    let last = match measurements.last() {
        Some(m) => Some(m.clone()),
        // Noch keine Messung im Sud: Name und Intervall aus der letzten überhaupt
        None => {
            state
                .storage
                .last_measurement(&batch.spindle_id, Utc::now())
                .await?
        }
    };
    let interval = last
        .as_ref()
        .map(|m| TimeDelta::seconds(i64::from(m.payload.interval_s)));
    let spindle_name = last
        .map(|m| m.payload.name)
        .unwrap_or_else(|| format!("ID {}", batch.spindle_id));
    Ok(Loaded {
        batch,
        measurements,
        evaluation,
        interval,
        spindle_name,
        as_of: None,
    })
}

/// Rückblick auf Gärtag `day`. Der letzte Tag ist der aktuelle Stand: dorthin
/// umleiten. Tage außerhalb des Suds: 404.
async fn load_day(
    state: &WebState,
    id: i64,
    day: u32,
) -> Result<Result<Loaded, Redirect>, PageError> {
    let loaded = load(state, find(state, id).await?).await?;
    let last = loaded.view(&state.config, Utc::now()).day_rows().len() as u32;
    if day == 0 || day > last {
        return Err(PageError {
            status: StatusCode::NOT_FOUND,
            message: format!("Diesen Sud gibt es an Tag {day} nicht (Tag 1 bis {last})."),
            back: Some(format!("/sud/{id}")),
        });
    }
    if day == last {
        return Ok(Err(Redirect::to(&format!("/sud/{id}"))));
    }
    Ok(Ok(loaded.until_day(&state.config, day)))
}

async fn find(state: &WebState, id: i64) -> Result<Batch, StorageError> {
    state
        .storage
        .batch(id)
        .await?
        .ok_or(StorageError::Batch(BatchError::NotFound(id)))
}

// ---- Seiten ----

async fn overview(State(state): State<Arc<WebState>>) -> Result<Html<String>, PageError> {
    let now = Utc::now();
    let batches = state.storage.batches().await?;
    let spindles = state.storage.spindles().await?;
    let mut running = Vec::new();
    for b in batches.iter().filter(|b| b.is_running()) {
        running.push(load(&state, b.clone()).await?);
    }
    let finished: Vec<&Batch> = batches.iter().filter(|b| !b.is_running()).collect();
    let config = &state.config;

    let body = html! {
        h1 { "Laufende Sude" }
        @if running.is_empty() {
            p.sub { "Gerade läuft kein Sud." }
        }
        div.cards {
            @for l in &running {
                @let v = l.view(config, now);
                a.card href=(format!("/sud/{}", l.batch.id)) {
                    strong { (l.batch.name) }
                    div.small {
                        "Spindel " (l.spindle_name)
                        @if let Some(n) = v.current_day() { " · Gärtag " (n) }
                    }
                    @if let Some(s) = v.summary() {
                        div.figures {
                            span { b { (de(s.gravity_plato, 1)) } " °P" }
                            @if let Some(a) = s.apparent_attenuation_percent {
                                span { b { (de(a, 0)) } " % vergoren" }
                            }
                            span { b { (de(s.rate_plato_per_day, 1)) } " °P/Tag" }
                            span { b { (de(s.temperature_c, 1)) } " °C" }
                        }
                    } @else {
                        div.small { "Noch keine Messung" }
                    }
                    @if let Some(notice) = v.notice() {
                        div.notice { (notice) }
                    }
                }
            }
        }
        a.button.primary.wide href="/sud/neu" { "Neuen Sud anlegen" }

        h2 { "Spindeln" }
        @if spindles.is_empty() {
            p.small {
                "Noch keine Spindel hat Daten geschickt. Spindel einschalten und mit dem WLAN \
                 des Gärwerks verbinden."
            }
        }
        div.cards {
            @for s in &spindles {
                @let in_batch = running.iter().find(|l| l.batch.spindle_id == s.spindle_id);
                div.card {
                    strong { (s.name) }
                    div.small {
                        "ID " (s.spindle_id) " · zuletzt " (ago(now - s.last_seen))
                        " · Akku " (de(s.battery_v, 2)) " V"
                    }
                    div.small {
                        @match in_batch {
                            Some(l) => { "im Sud „" (l.batch.name) "“" },
                            None => "frei",
                        }
                    }
                }
            }
        }

        @if !finished.is_empty() {
            h2 { "Abgefüllt" }
            div.cards {
                @for b in &finished {
                    a.card href=(format!("/sud/{}", b.id)) {
                        strong { (b.name) }
                        div.small {
                            "angestellt " (date_time(b.started_at))
                            @if let Some(end) = b.ended_at { " · abgefüllt " (date_time(end)) }
                        }
                    }
                }
            }
        }
    };
    Ok(Html(layout(
        "Übersicht",
        config.dashboard.refresh_seconds,
        body,
    )))
}

async fn batch_page(
    State(state): State<Arc<WebState>>,
    Path(id): Path<i64>,
) -> Result<Html<String>, PageError> {
    let loaded = load(&state, find(&state, id).await?).await?;
    let config = &state.config;
    let v = loaded.view(config, Utc::now());
    let body = batch_body(&v, &loaded);
    Ok(Html(layout(
        &loaded.batch.name,
        config.dashboard.refresh_seconds,
        body,
    )))
}

async fn day_page(
    State(state): State<Arc<WebState>>,
    Path((id, day)): Path<(i64, u32)>,
) -> Result<Response, PageError> {
    let loaded = match load_day(&state, id, day).await? {
        Ok(loaded) => loaded,
        Err(redirect) => return Ok(redirect.into_response()),
    };
    let v = loaded.view(&state.config, Utc::now());
    // Vergangenheit ändert sich nicht: kein automatisches Neuladen
    let title = format!("{}, Tag {day}", loaded.batch.name);
    Ok(Html(layout(&title, 0, batch_body(&v, &loaded))).into_response())
}

/// Sud-Seite: aktueller Stand oder Rückblick auf einen Tag.
fn batch_body(v: &BatchView, loaded: &Loaded) -> Markup {
    let b = &loaded.batch;
    let as_of = v.as_of_day;
    let pdf_href = match as_of {
        Some(day) => format!("/sud/{}/tag/{day}/bericht.pdf", b.id),
        None => format!("/sud/{}/bericht.pdf", b.id),
    };
    html! {
        @match as_of {
            Some(day) => {
                a.back href=(format!("/sud/{}", b.id)) { "← Aktueller Stand" }
                h1 { (b.name) }
                div.notice {
                    "Rückblick: So sah es am Ende von Tag " (day) " ("
                    (weekday_date(date_of_day(b.started_at, day))) ") aus."
                }
                nav.days-nav {
                    @if day > 1 {
                        a.button href=(format!("/sud/{}/tag/{}", b.id, day - 1)) { "← Tag " (day - 1) }
                    }
                    a.button href=(format!("/sud/{}/tag/{}", b.id, day + 1)) { "Tag " (day + 1) " →" }
                }
            },
            None => {
                a.back href="/" { "← Übersicht" }
                h1 { (b.name) }
                p.sub { (v.period()) " · Spindel " (loaded.spindle_name) }
            },
        }
        @if let Some(notice) = v.notice() {
            div.notice { (notice) }
        }
        @if let Some(s) = v.summary() {
            div.tiles {
                @for t in v.tiles() {
                    div.tile {
                        div.label { (t.label) }
                        div.value { (t.value) @if !t.unit.is_empty() { span.unit { (t.unit) } } }
                        div.note { (t.note) }
                    }
                }
            }
            @if let Some(note) = v.end_note() {
                p { (note) }
            }
            a.button.primary.wide href=(pdf_href) {
                @if as_of.is_some() { "PDF-Bericht dieses Tages" } @else { "PDF-Bericht herunterladen" }
            }
            @let charts = v.charts();
            @if charts.is_empty() {
                p.sub { "Diagramme gibt es, sobald ein paar Messungen da sind." }
            }
            div.charts {
                @for c in charts {
                    section {
                        h2 { (c.title) }
                        (PreEscaped(charts::render(&c.chart, &charts::WEB)))
                    }
                }
            }
            p.small { (v.legend()) }
            @if as_of.is_none() {
                (day_table(v, b.id))
            }
            p.small {
                (s.measurement_count) " Messungen, davon " (s.rejected_count)
                " als Ausreißer verworfen."
            }
        } @else {
            p { "Noch keine Messungen in diesem Sud." }
        }
        @if b.is_running() && as_of.is_none() {
            form.end.stack method="post" action=(format!("/sud/{}/beenden", b.id))
                onsubmit="return confirm('Abfüllen eintragen? Danach zählen keine Messungen mehr zu diesem Sud.')" {
                h2 { "Abfüllen" }
                div {
                    label for="ended_at" { "Abgefüllt am (optional)" }
                    input #ended_at name="ended_at" type="datetime-local";
                    div.help {
                        "Leer lassen = jetzt. Nur ausfüllen, wenn die Spindel schon früher aus \
                         dem Bier kam: was sie danach misst, zählt dann nicht mehr."
                    }
                }
                div {
                    button.danger type="submit" { "Abgefüllt, Messung beenden" }
                    div.help { "Der Sud wandert zu „Abgefüllt“, der Endbericht bleibt abrufbar." }
                }
            }
        }
    }
}

/// Tagesübersicht: eine Zeile pro Gärtag, Stand am Tagesende. Antippen zeigt den
/// Stand von damals.
fn day_table(v: &BatchView, id: i64) -> Markup {
    let rows = v.day_rows();
    let last = rows.len() as u32;
    html! {
        h2 { "Tag für Tag" }
        p.small {
            "Stand jeweils am Ende des Tages (letzte Messung vor Mitternacht). \
             Tippen auf einen Tag zeigt den Stand von damals, mit eigenem PDF."
        }
        table.days {
            thead {
                tr { th { "Tag" } th { "Extrakt" } th { "vergoren" } th { "Abbau" } th { "Temp." } }
            }
            tbody {
                @for r in &rows {
                    tr {
                        td {
                            @let href = if r.number == last {
                                format!("/sud/{id}")
                            } else {
                                format!("/sud/{id}/tag/{}", r.number)
                            };
                            a href=(href) { "Tag " (r.number) }
                            br;
                            span.small {
                                (weekday_date(r.date))
                                @if r.in_progress { " · läuft" }
                            }
                        }
                        @match r.gravity_plato {
                            Some(g) => {
                                td { (de(g, 1)) " °P" }
                                td { (r.attenuation_percent.map(|a| de(a, 0)).unwrap_or_else(|| "–".into())) " %" }
                                td { (r.drop_plato.map(|d| de(d, 1)).unwrap_or_else(|| "–".into())) " °P" }
                                td { (r.temperature_c.map(|t| de(t, 1)).unwrap_or_else(|| "–".into())) " °C" }
                            },
                            None => {
                                td.small colspan="4" { "keine Messung" }
                            },
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct NewBatchForm {
    spindle_id: String,
    name: String,
    /// Text, damit „12,5“ (Komma) geht und leer erlaubt ist
    og_plato: String,
    /// `datetime-local` aus dem Browser, Ortszeit; leer = jetzt
    started_at: String,
}

async fn new_batch_form(State(state): State<Arc<WebState>>) -> Result<Html<String>, PageError> {
    let page = batch_form(&state, &NewBatchForm::default(), None).await?;
    Ok(Html(page))
}

async fn create_batch(
    State(state): State<Arc<WebState>>,
    Form(form): Form<NewBatchForm>,
) -> Result<Response, PageError> {
    let new = match parse_form(&form) {
        Ok(new) => new,
        Err(message) => return form_error(&state, &form, StatusCode::BAD_REQUEST, &message).await,
    };
    match state.storage.create_batch(&new).await {
        Ok(batch) => {
            tracing::info!(
                "Sud #{} „{}“ über das Dashboard gestartet: Spindel {}",
                batch.id,
                batch.name,
                batch.spindle_id
            );
            Ok(Redirect::to(&format!("/sud/{}", batch.id)).into_response())
        }
        Err(e @ StorageError::Batch(_)) => {
            form_error(&state, &form, status_of(&e), &e.to_string()).await
        }
        Err(e) => Err(e.into()),
    }
}

async fn form_error(
    state: &WebState,
    form: &NewBatchForm,
    status: StatusCode,
    message: &str,
) -> Result<Response, PageError> {
    let page = batch_form(state, form, Some(message)).await?;
    Ok((status, Html(page)).into_response())
}

fn parse_form(form: &NewBatchForm) -> Result<NewBatch, String> {
    if form.spindle_id.trim().is_empty() {
        return Err("Bitte eine Spindel auswählen.".into());
    }
    let og = form.og_plato.trim();
    let og_plato = if og.is_empty() {
        None
    } else {
        Some(
            og.replace(',', ".")
                .parse::<f64>()
                .map_err(|_| format!("Stammwürze „{og}“ ist keine Zahl (z. B. 12,5)."))?,
        )
    };
    let started_at = local_time(&form.started_at, "Beginn")?.unwrap_or_else(Utc::now);
    Ok(NewBatch {
        spindle_id: form.spindle_id.trim().to_owned(),
        name: form.name.trim().to_owned(),
        started_at,
        og_plato,
    })
}

/// Zeitpunkt aus einem `datetime-local`-Feld (Ortszeit des Pi); leer = `None`.
fn local_time(text: &str, what: &str) -> Result<Option<DateTime<Utc>>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let naive = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M")
        .map_err(|_| format!("{what} „{text}“ ist kein gültiger Zeitpunkt."))?;
    let t = naive
        .and_local_timezone(Local)
        .earliest()
        .ok_or_else(|| format!("{what} „{text}“ gibt es wegen der Zeitumstellung nicht."))?;
    Ok(Some(t.with_timezone(&Utc)))
}

async fn batch_form(
    state: &WebState,
    form: &NewBatchForm,
    error: Option<&str>,
) -> Result<String, StorageError> {
    let now = Utc::now();
    let spindles = state.storage.spindles().await?;
    let busy = state.storage.batches().await?;
    let running_name = |s: &SpindleSeen| {
        busy.iter()
            .find(|b| b.is_running() && b.spindle_id == s.spindle_id)
            .map(|b| b.name.clone())
    };
    let body = html! {
        a.back href="/" { "← Übersicht" }
        h1 { "Neuer Sud" }
        @if let Some(e) = error {
            div.notice.error { (e) }
        }
        @if spindles.is_empty() {
            div.notice {
                "Noch keine Spindel hat Daten geschickt. Spindel einschalten, mit dem WLAN \
                 des Gärwerks verbinden und diese Seite nach ein paar Minuten neu laden."
            }
        } @else {
            form.stack method="post" action="/sud/neu" {
                div {
                    label for="spindle_id" { "Spindel" }
                    select #spindle_id name="spindle_id" required {
                        @for s in &spindles {
                            @let running = running_name(s);
                            option value=(s.spindle_id)
                                selected[form.spindle_id == s.spindle_id]
                                disabled[running.is_some()] {
                                (s.name) " (zuletzt " (ago(now - s.last_seen)) ")"
                                @if let Some(name) = &running { " – im Sud „" (name) "“" }
                            }
                        }
                    }
                }
                div {
                    label for="name" { "Name des Suds" }
                    input #name name="name" required maxlength="80"
                        placeholder="z. B. Pils Dezember" value=(form.name);
                }
                div {
                    label for="og_plato" { "Stammwürze in °P (freiwillig)" }
                    input #og_plato name="og_plato" inputmode="decimal"
                        placeholder="z. B. 12,5" value=(form.og_plato);
                    div.help {
                        "Mit Refraktometer oder Bierspindel gemessen. Leer lassen: dann gilt \
                         die erste Messung der iSpindel (ungenauer)."
                    }
                }
                div {
                    label for="started_at" { "Beginn (freiwillig)" }
                    input #started_at name="started_at" type="datetime-local"
                        value=(form.started_at);
                    div.help {
                        "Leer lassen = jetzt. Nur ausfüllen, wenn die Spindel schon länger im \
                         Tank schwimmt."
                    }
                }
                button.primary type="submit" { "Sud starten" }
            }
        }
    };
    // Formular nicht automatisch neu laden: Eingaben gingen sonst verloren
    Ok(layout("Neuer Sud", 0, body))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EndForm {
    /// `datetime-local`, Ortszeit; leer = jetzt
    ended_at: String,
}

async fn end_batch(
    State(state): State<Arc<WebState>>,
    Path(id): Path<i64>,
    Form(form): Form<EndForm>,
) -> Result<Redirect, PageError> {
    let back = |status, message| PageError {
        status,
        message,
        back: Some(format!("/sud/{id}")),
    };
    let now = Utc::now();
    let ended_at = local_time(&form.ended_at, "Abfüllzeit")
        .map_err(|m| back(StatusCode::BAD_REQUEST, m))?
        .unwrap_or(now);
    // eine Minute Spielraum: das Formular füllt man ja „jetzt“ aus
    if ended_at > now + TimeDelta::minutes(1) {
        return Err(back(
            StatusCode::BAD_REQUEST,
            format!(
                "Die Abfüllzeit {} liegt in der Zukunft.",
                date_time(ended_at)
            ),
        ));
    }
    let batch = match state.storage.end_batch(id, ended_at).await {
        Ok(batch) => batch,
        Err(e @ StorageError::Batch(_)) => return Err(back(status_of(&e), e.to_string())),
        Err(e) => return Err(e.into()),
    };
    tracing::info!(
        "Sud #{} „{}“ über das Dashboard abgefüllt ({})",
        batch.id,
        batch.name,
        date_time(ended_at)
    );
    Ok(Redirect::to(&format!("/sud/{id}")))
}

async fn report_pdf(
    State(state): State<Arc<WebState>>,
    Path(id): Path<i64>,
) -> Result<Response, PageError> {
    let loaded = load(&state, find(&state, id).await?).await?;
    pdf_response(state, loaded).await
}

async fn day_report_pdf(
    State(state): State<Arc<WebState>>,
    Path((id, day)): Path<(i64, u32)>,
) -> Result<Response, PageError> {
    match load_day(&state, id, day).await? {
        Ok(loaded) => pdf_response(state, loaded).await,
        // Letzter Tag = aktueller Stand
        Err(_) => Ok(Redirect::to(&format!("/sud/{id}/bericht.pdf")).into_response()),
    }
}

async fn pdf_response(state: Arc<WebState>, loaded: Loaded) -> Result<Response, PageError> {
    let now = Utc::now();
    // Typst rechnet ein paar Millisekunden (auf dem Pi mehr): nicht im Async-Thread
    let (pdf, file_name) = tokio::task::spawn_blocking(move || {
        let view = loaded.view(&state.config, now);
        let pdf = state.report.pdf(&view, &loaded.spindle_name, now)?;
        Ok::<_, crate::report::ReportError>((pdf, view.report_file_name()))
    })
    .await
    .map_err(|e| PageError::internal(format!("Bericht abgebrochen: {e}")))?
    .map_err(|e| PageError::internal(e.to_string()))?;
    Ok((
        [
            (CONTENT_TYPE, "application/pdf".to_owned()),
            // inline: das Handy zeigt das PDF an, von dort teilen, drucken, speichern
            (
                CONTENT_DISPOSITION,
                format!("inline; filename=\"{file_name}\""),
            ),
        ],
        pdf,
    )
        .into_response())
}

async fn style() -> impl IntoResponse {
    (
        [(CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("assets/style.css"),
    )
}

async fn script() -> impl IntoResponse {
    (
        [(CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("assets/app.js"),
    )
}

// ---- Rahmen und Fehler ----

/// Seitenrahmen. `refresh_seconds` = 0: die Seite lädt sich nicht selbst neu.
fn layout(title: &str, refresh_seconds: u32, body: Markup) -> String {
    html! {
        (DOCTYPE)
        html lang="de" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="theme-color" content="#1a7f37";
                title { (title) " · Gärwerk" }
                link rel="stylesheet" href="/static/style.css";
            }
            body data-refresh=(refresh_seconds) {
                header { a href="/" { "🍺 Gärwerk" } }
                main { (body) }
                script src="/static/app.js" defer {}
            }
        }
    }
    .into_string()
}

/// Fehlerseite mit verständlichem Text.
#[derive(Debug)]
struct PageError {
    status: StatusCode,
    message: String,
    /// Link „Zurück“ (z. B. zum Sud); sonst zur Übersicht
    back: Option<String>,
}

impl PageError {
    fn internal(message: String) -> Self {
        tracing::error!("Dashboard: {message}");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message,
            back: None,
        }
    }
}

impl From<StorageError> for PageError {
    fn from(e: StorageError) -> Self {
        let status = status_of(&e);
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            return Self::internal(e.to_string());
        }
        Self {
            status,
            message: e.to_string(),
            back: None,
        }
    }
}

impl IntoResponse for PageError {
    fn into_response(self) -> Response {
        let body = html! {
            h1 { "Das hat nicht geklappt" }
            div.notice.error { (self.message) }
            p {
                @match &self.back {
                    Some(href) => a href=(href) { "Zurück" },
                    None => a href="/" { "Zur Übersicht" },
                }
            }
        };
        (self.status, Html(layout("Fehler", 0, body))).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Cli, ServerConfig};
    use crate::ingest::Measurement;
    use crate::storage::Storage;
    use crate::web::router;
    use clap::Parser;
    use garwerk_core::payload::{DeviceId, IspindelPayload, TempUnit};

    async fn start() -> (String, Storage) {
        let config = ServerConfig::defaults(&Cli::parse_from(["garwerk"])).unwrap();
        let storage = Storage::open_in_memory().await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = router(storage.clone(), Arc::new(config));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, storage)
    }

    /// Messungen der letzten `hours` Stunden bis jetzt, alle 15 min
    async fn fill(s: &Storage, hours: i64) {
        let now = Utc::now();
        for i in 0..hours * 4 {
            let t = now - TimeDelta::minutes(15 * (hours * 4 - i));
            let p = IspindelPayload {
                name: "Kellerspindel".into(),
                id: DeviceId::Number(7),
                token: None,
                angle_deg: 40.0,
                temperature: 14.0,
                temp_units: TempUnit::Celsius,
                battery_v: 3.9,
                gravity: 12.0 - i as f64 * 0.02,
                interval_s: 900,
                rssi_dbm: -60,
                sim_time: None,
            };
            let raw = serde_json::to_string(&p).unwrap();
            s.insert(&Measurement::new(p, t, false), &raw)
                .await
                .unwrap();
        }
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    async fn text(url: String) -> (StatusCode, String) {
        let res = client().get(url).send().await.unwrap();
        (res.status(), res.text().await.unwrap())
    }

    #[tokio::test]
    async fn sud_per_formular_anlegen_ansehen_bericht_beenden() {
        let (base, storage) = start().await;
        fill(&storage, 24).await;

        let (status, page) = text(format!("{base}/")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Gerade läuft kein Sud"));
        assert!(page.contains("Kellerspindel"));

        let (_, form) = text(format!("{base}/sud/neu")).await;
        assert!(form.contains(r#"<option value="7""#), "{form}");

        // Beginn vor den Messungen, Stammwürze mit Komma
        let start = (Local::now() - TimeDelta::days(2))
            .format("%Y-%m-%dT%H:%M")
            .to_string();
        let res = client()
            .post(format!("{base}/sud/neu"))
            .form(&[
                ("spindle_id", "7"),
                ("name", "Pils <Dezember>"),
                ("og_plato", "12,5"),
                ("started_at", start.as_str()),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(res.headers()["location"], "/sud/1");

        let (status, page) = text(format!("{base}/sud/1")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Pils &lt;Dezember&gt;"), "Name wird escaped");
        assert!(page.contains("12,5"));
        assert_eq!(page.matches("<svg").count(), 3);
        assert!(page.contains("PDF-Bericht herunterladen"));
        assert!(page.contains("Abgefüllt, Messung beenden"));
        assert!(page.contains(r#"data-refresh="60""#));

        let res = client()
            .get(format!("{base}/sud/1/bericht.pdf"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[CONTENT_TYPE], "application/pdf");
        let disposition = res.headers()[CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(
            disposition.contains("Gaerbericht_Pils_Dezember_Tag"),
            "{disposition}"
        );
        assert!(res.bytes().await.unwrap().starts_with(b"%PDF"));

        // Übersicht zeigt den laufenden Sud
        let (_, page) = text(format!("{base}/")).await;
        assert!(page.contains(r#"href="/sud/1""#));
        assert!(page.contains("im Sud „Pils &lt;Dezember&gt;“"));

        let end = |ended_at: String| {
            let base = base.clone();
            async move {
                let res = client()
                    .post(format!("{base}/sud/1/beenden"))
                    .form(&[("ended_at", ended_at)])
                    .send()
                    .await
                    .unwrap();
                (res.status(), res.text().await.unwrap())
            }
        };
        let local = |t: DateTime<Utc>| t.with_timezone(&Local).format("%Y-%m-%dT%H:%M").to_string();
        // Zukunft und vor dem Anstellen: abgelehnt, mit Link zurück zum Sud
        let (status, page) = end(local(Utc::now() + TimeDelta::hours(2))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(page.contains("liegt in der Zukunft"), "{page}");
        assert!(page.contains(r#"href="/sud/1""#));
        let (status, _) = end(local(Utc::now() - TimeDelta::days(30))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = end("gestern".into()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        // leer = jetzt
        let (status, _) = end(String::new()).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (_, page) = text(format!("{base}/sud/1")).await;
        assert!(!page.contains("Messung beenden"));
        assert!(page.contains("abgefüllt"));
        let (_, page) = text(format!("{base}/")).await;
        assert!(page.contains("<h2>Abgefüllt</h2>"));
        // zweimal abfüllen geht nicht
        let (status, _) = end(String::new()).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn fehler_im_formular_bleiben_auf_der_seite() {
        let (base, storage) = start().await;
        fill(&storage, 2).await;
        let post = |fields: Vec<(&'static str, &'static str)>| {
            let base = base.clone();
            async move {
                let res = client()
                    .post(format!("{base}/sud/neu"))
                    .form(&fields)
                    .send()
                    .await
                    .unwrap();
                (res.status(), res.text().await.unwrap())
            }
        };
        let (status, page) = post(vec![
            ("spindle_id", "7"),
            ("name", "A"),
            ("og_plato", "zwölf"),
        ])
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(page.contains("keine Zahl"));
        // Eingaben bleiben erhalten
        assert!(page.contains(r#"value="zwölf""#));

        let (status, _) = post(vec![("spindle_id", "7"), ("name", "A")]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (status, page) = post(vec![("spindle_id", "7"), ("name", "B")]).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("laufenden Sud"), "{page}");
    }

    #[tokio::test]
    async fn unbekannter_sud_und_leerer_sud() {
        let (base, storage) = start().await;
        let (status, page) = text(format!("{base}/sud/99")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(page.contains("Das hat nicht geklappt"));
        assert_eq!(
            client()
                .get(format!("{base}/sud/99/bericht.pdf"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );

        // Sud ohne Messungen: Seite und PDF funktionieren trotzdem
        storage
            .create_batch(&NewBatch {
                spindle_id: "5".into(),
                name: "Leer".into(),
                started_at: Utc::now(),
                og_plato: None,
            })
            .await
            .unwrap();
        let (status, page) = text(format!("{base}/sud/1")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Noch keine Messungen"));
        let res = client()
            .get(format!("{base}/sud/1/bericht.pdf"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn rueckblick_auf_vergangene_tage() {
        let (base, storage) = start().await;
        fill(&storage, 60).await;
        // Angestellt vorgestern um 6 Uhr: Tag 1 = vorgestern, Tag 3 = heute
        let start = (Local::now() - TimeDelta::days(2))
            .date_naive()
            .and_hms_opt(6, 0, 0)
            .unwrap()
            .and_local_timezone(Local)
            .earliest()
            .unwrap()
            .with_timezone(&Utc);
        storage
            .create_batch(&NewBatch {
                spindle_id: "7".into(),
                name: "Pils".into(),
                started_at: start,
                og_plato: Some(12.5),
            })
            .await
            .unwrap();

        let (_, page) = text(format!("{base}/sud/1")).await;
        assert!(page.contains("Tag für Tag"));
        assert!(page.contains(r#"href="/sud/1/tag/1""#) && page.contains(r#"href="/sud/1/tag/2""#));
        assert!(page.contains("läuft"));
        assert!(page.contains(r#"<div class="value">3</div>"#), "Gärtag 3");
        // Übersicht zählt genauso (Kalendertage, keine Kommazahl)
        let (_, page) = text(format!("{base}/")).await;
        assert!(page.contains("Gärtag 3<"), "{page}");

        let (status, page) = text(format!("{base}/sud/1/tag/1")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Rückblick: So sah es am Ende von Tag 1"));
        assert!(page.contains(r#"data-refresh="0""#));
        assert!(!page.contains("Messung beenden"));
        assert!(page.contains("/sud/1/tag/1/bericht.pdf"));

        let res = client()
            .get(format!("{base}/sud/1/tag/2/bericht.pdf"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let disposition = res.headers()[CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(
            disposition.contains("Gaerbericht_Pils_Tag2.pdf"),
            "{disposition}"
        );

        // Heute = aktueller Stand; außerhalb des Suds: 404
        let res = client()
            .get(format!("{base}/sud/1/tag/3"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(res.headers()["location"], "/sud/1");
        assert_eq!(
            text(format!("{base}/sud/1/tag/0")).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            text(format!("{base}/sud/1/tag/9")).await.0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn stil_und_skript_werden_ausgeliefert() {
        let (base, _) = start().await;
        let res = client()
            .get(format!("{base}/static/style.css"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.headers()[CONTENT_TYPE], "text/css; charset=utf-8");
        let res = client()
            .get(format!("{base}/static/app.js"))
            .send()
            .await
            .unwrap();
        assert!(res.text().await.unwrap().contains("data"));
    }

    #[test]
    fn formular_zahlen_und_zeiten() {
        let mut f = NewBatchForm {
            spindle_id: " 7 ".into(),
            name: " Pils ".into(),
            og_plato: "12,5".into(),
            started_at: "2026-12-01T08:30".into(),
        };
        let new = parse_form(&f).unwrap();
        assert_eq!(new.spindle_id, "7");
        assert_eq!(new.name, "Pils");
        assert_eq!(new.og_plato, Some(12.5));
        assert_eq!(
            new.started_at
                .with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string(),
            "2026-12-01 08:30"
        );
        f.og_plato = String::new();
        f.started_at = String::new();
        let new = parse_form(&f).unwrap();
        assert_eq!(new.og_plato, None);
        assert!(Utc::now() - new.started_at < TimeDelta::seconds(5));
        f.spindle_id = String::new();
        assert!(parse_form(&f).is_err());
    }
}
