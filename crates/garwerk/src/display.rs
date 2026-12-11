//! Was Dashboard und PDF-Bericht anzeigen: Kennzahlen, Diagramme, Texte. Beide
//! nutzen dieselbe [`BatchView`], damit Seite und Bericht immer dieselben Zahlen
//! zeigen. Zahlen deutsch (Komma), Zeiten in der Ortszeit des Pi.
//!
//! # Gärtage
//!
//! Ein Gärtag ist ein **Kalendertag in Ortszeit**: Tag 1 ist der Tag des Anstellens
//! (vom Beginn bis Mitternacht), um 00:00 beginnt Tag 2 usw. Der Stand am Ende eines
//! Tages ist die letzte Messung vor Mitternacht. Für Menschen intuitiver als
//! „24 Stunden ab Anstellen“; dafür ist Tag 1 oft kürzer. Die Zeitzone des Pi muss
//! deshalb stimmen.

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeDelta, Utc};
use garwerk_core::units::{Plato, apparent_attenuation};

use crate::charts::{Chart, YAxis};
use crate::processing::{Evaluation, OgSource, Summary};
use crate::storage::Batch;

/// Die Abbaurate ist in den ersten Stunden nach der ersten Messung noch
/// unbestimmt (der Filter kennt nur einen Punkt); im Diagramm ab hier zeigen.
const RATE_CHART_SKIP_HOURS: i64 = 6;

/// Ist die Spanne der Abbaurate (±2σ) breiter als das, heißt es „noch unsicher“
/// statt einer Spanne wie „-10 bis 10“ (z. B. direkt nach dem Anstellen).
const RATE_UNCERTAIN_SPAN: f64 = 3.0;

/// Ohne bekanntes Intervall: so lange Stille ist noch normal.
const MIN_SILENCE: TimeDelta = TimeDelta::minutes(30);

/// Hinweis „Extrakt war vor dem Abfüllen stabil“: Der geglättete Extrakt schwankt
/// höchstens so viel (≈ 0,001 SG) …
const STABLE_SPAN_PLATO: f64 = 0.2;
/// … und das mindestens so lange …
const STABLE_MIN: TimeDelta = TimeDelta::hours(48);
/// … ohne größere Lücke dazwischen (Lücken zählen nie als „stabil“).
const STABLE_MAX_GAP: TimeDelta = TimeDelta::hours(6);

/// Zahl mit fester Nachkommastelle und Komma; nie „-0,0“.
pub fn de(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return "–".into();
    }
    let s = format!("{v:.decimals$}");
    let s = if s
        .trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        s.trim_start_matches('-').to_owned()
    } else {
        s
    };
    s.replace('.', ",")
}

/// `10.12.2026, 14:32` in Ortszeit
pub fn date_time(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local)
        .format("%d.%m.%Y, %H:%M")
        .to_string()
}

/// `10.12., 14:32` in Ortszeit
pub fn short_date_time(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%d.%m., %H:%M").to_string()
}

/// „vor 5 min“, „vor 3 h 10 min“, „vor 4 Tagen“
pub fn ago(d: TimeDelta) -> String {
    let minutes = d.num_minutes();
    if minutes < 1 {
        "gerade eben".into()
    } else if minutes < 60 {
        format!("vor {minutes} min")
    } else if minutes < 48 * 60 {
        match minutes % 60 {
            0 => format!("vor {} h", minutes / 60),
            m => format!("vor {} h {m} min", minutes / 60),
        }
    } else {
        format!("vor {} Tagen", minutes / (24 * 60))
    }
}

/// Kalenderdatum (Ortszeit) eines Zeitpunkts.
pub fn local_date(t: DateTime<Utc>) -> NaiveDate {
    t.with_timezone(&Local).date_naive()
}

/// Mitternacht (Ortszeit) zu Beginn von `date`, als UTC. Fällt Mitternacht in eine
/// Zeitumstellung (gibt es in manchen Zeitzonen), zählt die erste gültige Zeit danach.
pub fn day_start(date: NaiveDate) -> DateTime<Utc> {
    let midnight = date.and_hms_opt(0, 0, 0).expect("00:00 gibt es immer");
    (0..3)
        .find_map(|h| {
            (midnight + TimeDelta::hours(h))
                .and_local_timezone(Local)
                .earliest()
        })
        .expect("Zeitumstellung dauert höchstens 2 Stunden")
        .with_timezone(&Utc)
}

/// Gärtag (Kalendertag, ab 1) von `t` in einem Sud, der bei `start` begann.
pub fn calendar_day(start: DateTime<Utc>, t: DateTime<Utc>) -> u32 {
    let days = (local_date(t) - local_date(start)).num_days();
    u32::try_from(days + 1).unwrap_or(1).max(1)
}

/// Datum des Gärtags `n` eines Suds, der bei `start` begann.
pub fn date_of_day(start: DateTime<Utc>, n: u32) -> NaiveDate {
    local_date(start) + TimeDelta::days(i64::from(n.max(1)) - 1)
}

/// `Mi 10.12.`
pub fn weekday_date(date: NaiveDate) -> String {
    const DAYS: [&str; 7] = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
    format!(
        "{} {}",
        DAYS[date.weekday().num_days_from_monday() as usize],
        date.format("%d.%m.")
    )
}

/// Eine Zeile der Tagesübersicht (Stand am Ende des Tages, vorwärts gefiltert,
/// also so, wie es an dem Tag live zu sehen war).
#[derive(Debug, Clone, PartialEq)]
pub struct DayRow {
    pub number: u32,
    pub date: NaiveDate,
    /// Messungen an diesem Tag
    pub measurements: usize,
    /// Extrakt bei der letzten Messung des Tages
    pub gravity_plato: Option<f64>,
    /// Scheinbarer Vergärungsgrad am Tagesende (%)
    pub attenuation_percent: Option<f64>,
    /// So viel °P hat der Extrakt an diesem Tag abgenommen
    pub drop_plato: Option<f64>,
    /// Mittlere Temperatur des Tages
    pub temperature_c: Option<f64>,
    /// Laufender Sud, letzter Tag: noch nicht vorbei
    pub in_progress: bool,
}

/// Eine Kennzahl-Kachel.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub label: &'static str,
    pub value: String,
    pub unit: &'static str,
    /// Kleine Zeile darunter (Herkunft, Spanne, …)
    pub note: String,
}

/// Ein Diagramm mit Überschrift.
#[derive(Debug, Clone)]
pub struct NamedChart {
    pub title: &'static str,
    pub chart: Chart,
}

/// Ein Sud mit Auswertung, fertig zum Anzeigen.
#[derive(Debug, Clone, Copy)]
pub struct BatchView<'a> {
    pub batch: &'a Batch,
    pub evaluation: &'a Evaluation,
    /// Sendeintervall der Spindel (aus der letzten Messung)
    pub interval: Option<TimeDelta>,
    pub now: DateTime<Utc>,
    /// So viele Stunden am rechten Rand sind vorläufig (`[dashboard]`)
    pub provisional_hours: f64,
    /// Rückblick: Stand am Ende dieses Gärtags (`evaluation` enthält dann nur die
    /// Messungen bis dahin). `None` = aktueller Stand.
    pub as_of_day: Option<u32>,
}

impl BatchView<'_> {
    pub fn summary(&self) -> Option<&Summary> {
        self.evaluation.summary.as_ref()
    }

    /// Tage seit Sudbeginn
    pub fn day(&self, t: DateTime<Utc>) -> f64 {
        (t - self.batch.started_at).num_milliseconds() as f64 / 86_400_000.0
    }

    /// Dauer in Tagen: laufend bis zur letzten Messung, beendet bis zum Ende.
    pub fn days(&self) -> Option<f64> {
        match self.batch.ended_at {
            Some(end) => Some(self.day(end)),
            None => self.summary().map(|s| self.day(s.last_timestamp)),
        }
    }

    /// Gärtag (Kalendertag) der letzten Messung bzw. des Sudendes.
    pub fn current_day(&self) -> Option<u32> {
        let t = match self.batch.ended_at {
            Some(end) => end,
            None => self.summary()?.last_timestamp,
        };
        Some(calendar_day(self.batch.started_at, t))
    }

    /// Tagesübersicht von Tag 1 bis heute bzw. bis zum Sudende. Tage ohne Messung
    /// stehen mit drin (Spindel war still).
    pub fn day_rows(&self) -> Vec<DayRow> {
        let start = self.batch.started_at;
        let points = &self.evaluation.points;
        let last = match self.batch.ended_at {
            Some(end) => calendar_day(start, end),
            None => {
                let latest = points
                    .last()
                    .map(|p| p.timestamp)
                    .unwrap_or(start)
                    .max(self.now);
                calendar_day(start, latest)
            }
        };
        let og = self.summary().map(|s| s.og_plato);
        let mut before = og;
        (1..=last)
            .map(|n| {
                let day: Vec<_> = points
                    .iter()
                    .filter(|p| calendar_day(start, p.timestamp) == n)
                    .collect();
                let end = day.last().map(|p| p.gravity_plato);
                let row = DayRow {
                    number: n,
                    date: date_of_day(start, n),
                    measurements: day.len(),
                    gravity_plato: end,
                    attenuation_percent: og
                        .zip(end)
                        .and_then(|(og, g)| apparent_attenuation(Plato(og), Plato(g)))
                        .map(|a| a * 100.0),
                    drop_plato: before.zip(end).map(|(b, e)| b - e),
                    temperature_c: (!day.is_empty()).then(|| {
                        day.iter().map(|p| p.temperature_c).sum::<f64>() / day.len() as f64
                    }),
                    in_progress: self.batch.ended_at.is_none() && n == last,
                };
                before = end.or(before);
                row
            })
            .collect()
    }

    /// „läuft seit …“ bzw. „… bis …“
    pub fn period(&self) -> String {
        match self.batch.ended_at {
            None => format!("läuft seit {}", date_time(self.batch.started_at)),
            Some(end) => format!(
                "angestellt {} · abgefüllt {}",
                date_time(self.batch.started_at),
                date_time(end)
            ),
        }
    }

    /// Nur bei laufendem Sud: Wie lange schon keine Messung, wenn das länger
    /// ist als normal (3 Intervalle, mindestens 30 min). Heißt „Spindel meldet
    /// sich nicht“, nie „fertig“.
    pub fn silence(&self) -> Option<TimeDelta> {
        if self.batch.ended_at.is_some() {
            return None;
        }
        let since = self
            .summary()
            .map(|s| s.last_timestamp)
            .unwrap_or(self.batch.started_at);
        let limit = self
            .interval
            .map(|i| i * 3)
            .unwrap_or(MIN_SILENCE)
            .max(MIN_SILENCE);
        let silent = self.now - since;
        (silent > limit).then_some(silent)
    }

    /// Ab diesem Tag ist die geglättete Kurve noch vorläufig (nur laufende Sude).
    pub fn provisional_from(&self) -> Option<f64> {
        if self.batch.ended_at.is_some() || self.provisional_hours <= 0.0 {
            return None;
        }
        let last = self.summary()?.last_timestamp;
        Some(self.day(last) - self.provisional_hours / 24.0)
    }

    pub fn tiles(&self) -> Vec<Tile> {
        let Some(s) = self.summary() else {
            return Vec::new();
        };
        let running = self.batch.ended_at.is_none();
        let rate_lo = s.rate_plato_per_day - 2.0 * s.rate_sd_plato_per_day;
        let rate_hi = s.rate_plato_per_day + 2.0 * s.rate_sd_plato_per_day;
        let days = self.days().unwrap_or(0.0);
        vec![
            Tile {
                label: "Stammwürze",
                value: de(s.og_plato, 1),
                unit: "°P",
                note: match s.og_source {
                    OgSource::Manual => "eingetragen".into(),
                    OgSource::FirstMeasurement => "aus erster Messung".into(),
                },
            },
            Tile {
                label: if running {
                    "Extrakt jetzt"
                } else {
                    "Beim Abfüllen"
                },
                value: de(s.gravity_plato, 1),
                unit: "°P",
                note: "scheinbar".into(),
            },
            Tile {
                label: "Vergärungsgrad",
                value: s
                    .apparent_attenuation_percent
                    .map(|a| de(a, 0))
                    .unwrap_or_else(|| "–".into()),
                unit: "%",
                note: "scheinbar".into(),
            },
            Tile {
                label: "Alkohol",
                value: de(s.abv_percent, 1),
                unit: "% vol",
                note: "ungefähr".into(),
            },
            Tile {
                label: "Abbaurate",
                value: de(s.rate_plato_per_day, 1),
                unit: "°P/Tag",
                note: if rate_hi - rate_lo > RATE_UNCERTAIN_SPAN {
                    "noch unsicher".into()
                } else {
                    format!("etwa {} bis {}", de(rate_lo, 1), de(rate_hi, 1))
                },
            },
            Tile {
                label: "Temperatur",
                value: de(s.temperature_c, 1),
                unit: "°C",
                note: "geglättet".into(),
            },
            if running {
                Tile {
                    label: "Gärtag",
                    value: self.current_day().unwrap_or(1).to_string(),
                    unit: "",
                    note: format!(
                        "angestellt {}",
                        weekday_date(local_date(self.batch.started_at))
                    ),
                }
            } else {
                Tile {
                    label: "Gärdauer",
                    value: de(days, 1),
                    unit: "Tage",
                    note: "bis zum Abfüllen".into(),
                }
            },
            Tile {
                label: "Letzte Messung",
                value: short_date_time(s.last_timestamp),
                unit: "",
                note: format!("Akku {} V", de(s.battery_v, 2)),
            },
        ]
    }

    /// Extrakt, Abbaurate, Temperatur: immer die geglätteten Werte. Nur Diagramme
    /// mit genug Punkten (die Rate erst nach der Anlaufzeit).
    pub fn charts(&self) -> Vec<NamedChart> {
        let mut charts = self.all_charts();
        charts.retain(|c| c.chart.is_drawable());
        charts
    }

    fn all_charts(&self) -> Vec<NamedChart> {
        let points = &self.evaluation.points;
        // Tag-Achse in Kalendertagen: jeder Tag ein Abschnitt bis Mitternacht
        let start = self.batch.started_at;
        let days: Vec<(f64, f64, String)> = (1..=self.current_day().unwrap_or(1))
            .map(|n| {
                let date = date_of_day(start, n);
                let from = self.day(day_start(date)).max(0.0);
                let to = self.day(day_start(date + TimeDelta::days(1)));
                (from, to, n.to_string())
            })
            .collect();
        let x_max = days.last().map(|d| d.1).unwrap_or(1.0);
        let provisional_from = self.provisional_from();
        let first = points.first().map(|p| p.timestamp);
        let rate_points = points.iter().filter(|p| {
            first.is_some_and(|f| p.timestamp - f >= TimeDelta::hours(RATE_CHART_SKIP_HOURS))
        });
        let chart = |line, band, dots, provisional_from, min_span, include_zero| Chart {
            x_max,
            days: days.clone(),
            y: YAxis {
                min_span,
                include_zero,
            },
            line,
            provisional_from,
            band,
            dots,
        };
        vec![
            NamedChart {
                title: "Extrakt (°P)",
                chart: chart(
                    points
                        .iter()
                        .map(|p| (self.day(p.timestamp), p.gravity_smoothed_plato))
                        .collect(),
                    Vec::new(),
                    points
                        .iter()
                        .map(|p| (self.day(p.timestamp), p.gravity_measured_plato))
                        .collect(),
                    provisional_from,
                    2.0,
                    false,
                ),
            },
            NamedChart {
                title: "Abbaurate (°P pro Tag)",
                chart: chart(
                    rate_points
                        .clone()
                        .map(|p| (self.day(p.timestamp), p.rate_smoothed_plato_per_day))
                        .collect(),
                    rate_points
                        .map(|p| {
                            let r = p.rate_smoothed_plato_per_day;
                            let sd = 2.0 * p.rate_smoothed_sd_plato_per_day;
                            (self.day(p.timestamp), r - sd, r + sd)
                        })
                        .collect(),
                    Vec::new(),
                    provisional_from,
                    1.0,
                    true,
                ),
            },
            NamedChart {
                title: "Temperatur (°C)",
                chart: chart(
                    points
                        .iter()
                        .map(|p| (self.day(p.timestamp), p.temperature_smoothed_c))
                        .collect(),
                    Vec::new(),
                    Vec::new(),
                    // Die Temperatur wird nicht nachträglich geglättet: nichts vorläufig
                    None,
                    4.0,
                    false,
                ),
            },
        ]
    }

    /// Kopfzeile unter dem Namen: Art des Berichts, Zeitraum, Spindel
    pub fn subtitle(&self, spindle: &str) -> String {
        if let Some(n) = self.as_of_day {
            return format!(
                "Zwischenbericht, Stand am Ende von Tag {n} ({}) · angestellt {} · Spindel {spindle}",
                weekday_date(date_of_day(self.batch.started_at, n)),
                date_time(self.batch.started_at)
            );
        }
        let kind = match self.batch.ended_at {
            None => "Zwischenbericht, die Gärung läuft noch",
            Some(_) => "Endbericht",
        };
        format!("{kind} · {} · Spindel {spindle}", self.period())
    }

    /// Warnung, wenn die Spindel sich nicht meldet (sonst `None`).
    pub fn notice(&self) -> Option<String> {
        let silent = self.silence()?;
        Some(match self.summary() {
            Some(_) => format!(
                "Die Spindel meldet sich seit {} nicht mehr (Akku leer? WLAN?). \
                 Alle Werte zeigen den Stand der letzten Messung.",
                ago(silent).trim_start_matches("vor ")
            ),
            None => format!(
                "Seit dem Anstellen ({}) ist noch keine Messung angekommen. \
                 Ist die Spindel eingeschaltet und mit dem WLAN des Gärwerks verbunden?",
                ago(silent)
            ),
        })
    }

    /// Nur abgefüllte Sude: ein sachlicher Satz, wenn der Extrakt vor dem Abfüllen
    /// wirklich stabil war (Gärung im Tank durch). Sonst nichts, keine Wertung:
    /// Wann abgefüllt wird, entscheiden die Brauer.
    pub fn end_note(&self) -> Option<String> {
        let end = self.batch.ended_at?;
        let points = &self.evaluation.points;
        let last = points.last()?;
        // Kamen bis zum Abfüllen keine Messungen mehr, wissen wir es nicht
        if end - last.timestamp > STABLE_MAX_GAP {
            return None;
        }
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut since = last.timestamp;
        for p in points.iter().rev() {
            if since - p.timestamp > STABLE_MAX_GAP {
                break;
            }
            lo = lo.min(p.gravity_smoothed_plato);
            hi = hi.max(p.gravity_smoothed_plato);
            if hi - lo > STABLE_SPAN_PLATO {
                break;
            }
            since = p.timestamp;
        }
        let stable = last.timestamp - since;
        (stable >= STABLE_MIN).then(|| {
            format!(
                "Der Extrakt war vor dem Abfüllen {} Tage lang stabil \
                 (Schwankung unter {} °P).",
                de(stable.num_minutes() as f64 / 1440.0, 1),
                de(STABLE_SPAN_PLATO, 1)
            )
        })
    }

    /// Erklärung unter den Diagrammen
    pub fn legend(&self) -> String {
        let mut text = String::from(
            "Linien: geglätteter Verlauf. Graue Punkte: einzelne Messungen. \
             Grüne Fläche: Unsicherheit der Abbaurate.",
        );
        if self.provisional_from().is_some() {
            text.push_str(&format!(
                " Gestrichelt: die letzten {} Stunden, {}",
                de(self.provisional_hours, 0),
                if self.as_of_day.is_some() {
                    "so wie sie damals vorläufig aussahen."
                } else {
                    "sie werden mit neuen Messungen noch genauer."
                }
            ));
        }
        text
    }

    /// Dateiname des Berichts, nur ASCII: `Gaerbericht_Pils_Dezember_Tag3.pdf`
    pub fn report_file_name(&self) -> String {
        let mut name = String::new();
        for c in self.batch.name.chars() {
            match c {
                'ä' => name.push_str("ae"),
                'ö' => name.push_str("oe"),
                'ü' => name.push_str("ue"),
                'Ä' => name.push_str("Ae"),
                'Ö' => name.push_str("Oe"),
                'Ü' => name.push_str("Ue"),
                'ß' => name.push_str("ss"),
                c if c.is_ascii_alphanumeric() || c == '-' => name.push(c),
                _ if !name.ends_with('_') => name.push('_'),
                _ => {}
            }
        }
        let name = name.trim_matches('_');
        let name = if name.is_empty() { "Sud" } else { name };
        match (self.batch.ended_at, self.current_day()) {
            (None, Some(n)) => format!("Gaerbericht_{name}_Tag{n}.pdf"),
            _ => format!("Gaerbericht_{name}.pdf"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processing::{Point, kalman::Outcome};

    #[test]
    fn deutsche_zahlen() {
        assert_eq!(de(12.345, 1), "12,3");
        assert_eq!(de(-0.04, 1), "0,0");
        assert_eq!(de(-1.25, 2), "-1,25");
        assert_eq!(de(3.0, 0), "3");
        assert_eq!(de(f64::NAN, 1), "–");
    }

    #[test]
    fn zeitabstand_lesbar() {
        assert_eq!(ago(TimeDelta::seconds(20)), "gerade eben");
        assert_eq!(ago(TimeDelta::minutes(5)), "vor 5 min");
        assert_eq!(ago(TimeDelta::minutes(120)), "vor 2 h");
        assert_eq!(ago(TimeDelta::minutes(190)), "vor 3 h 10 min");
        assert_eq!(ago(TimeDelta::days(4)), "vor 4 Tagen");
    }

    fn at(t: &str) -> DateTime<Utc> {
        t.parse().unwrap()
    }

    fn batch(name: &str, ended: Option<&str>) -> Batch {
        Batch {
            id: 1,
            spindle_id: "1".into(),
            name: name.into(),
            started_at: at("2026-12-01T00:00:00Z"),
            ended_at: ended.map(at),
            og_plato: Some(12.0),
        }
    }

    fn evaluation(hours: i64) -> Evaluation {
        let points = (0..=hours * 4)
            .map(|i| {
                let t = at("2026-12-01T00:00:00Z") + TimeDelta::minutes(15 * i);
                Point {
                    timestamp: t,
                    gravity_measured_plato: 12.0,
                    gravity_plato: 12.0,
                    gravity_sd_plato: 0.1,
                    rate_plato_per_day: 1.0,
                    rate_sd_plato_per_day: 0.2,
                    gravity_smoothed_plato: 12.0,
                    gravity_smoothed_sd_plato: 0.1,
                    rate_smoothed_plato_per_day: 1.0,
                    rate_smoothed_sd_plato_per_day: 0.2,
                    outcome: Outcome::Accepted,
                    temperature_c: 14.0,
                    temperature_smoothed_c: 14.0,
                    angle_deg: 40.0,
                    battery_v: 4.0,
                    rssi_dbm: -60,
                }
            })
            .collect();
        crate::processing::Evaluation::from_points(points, Some(12.0))
    }

    fn view<'a>(b: &'a Batch, e: &'a Evaluation, now: &str) -> BatchView<'a> {
        BatchView {
            batch: b,
            evaluation: e,
            interval: Some(TimeDelta::minutes(15)),
            now: at(now),
            provisional_hours: 12.0,
            as_of_day: None,
        }
    }

    #[test]
    fn laufender_sud_vorlaeufiger_rand_und_stille() {
        let b = batch("Pils", None);
        let e = evaluation(48);
        let v = view(&b, &e, "2026-12-03T00:10:00Z");
        assert_eq!(v.days(), Some(2.0));
        assert_eq!(v.provisional_from(), Some(1.5));
        assert_eq!(v.silence(), None);
        // 3 h nach der letzten Messung: Spindel meldet sich nicht (nicht „fertig“)
        let v = view(&b, &e, "2026-12-03T03:00:00Z");
        assert_eq!(v.silence(), Some(TimeDelta::hours(3)));
        assert_eq!(v.tiles().len(), 8);
        assert_eq!(v.report_file_name(), "Gaerbericht_Pils_Tag3.pdf");
    }

    #[test]
    fn beendeter_sud_ohne_vorlaeufig_und_ohne_stille() {
        let b = batch("Märzen (Tank 2)", Some("2026-12-05T00:00:00Z"));
        let e = evaluation(48);
        let v = view(&b, &e, "2026-12-20T00:00:00Z");
        assert_eq!(v.days(), Some(4.0));
        assert_eq!(v.provisional_from(), None);
        assert_eq!(v.silence(), None);
        assert!(
            v.charts()
                .iter()
                .all(|c| c.chart.provisional_from.is_none())
        );
        assert_eq!(v.report_file_name(), "Gaerbericht_Maerzen_Tank_2.pdf");
    }

    /// Extrakt fällt `fall_hours` lang um 1 °P/Tag, dann bleibt er stehen.
    fn evaluation_flat_after(hours: i64, fall_hours: i64) -> Evaluation {
        let mut e = evaluation(hours);
        for p in &mut e.points {
            let h = (p.timestamp - at("2026-12-01T00:00:00Z")).num_minutes() as f64 / 60.0;
            p.gravity_smoothed_plato = 12.0 - h.min(fall_hours as f64) / 24.0;
        }
        e
    }

    #[test]
    fn hinweis_stabil_vor_dem_abfuellen() {
        // 3 Tage Gärung, dann 2,5 Tage stabil, abgefüllt 1 h nach der letzten Messung
        let e = evaluation_flat_after(132, 72);
        let b = batch("Pils", Some("2026-12-06T13:00:00Z"));
        let v = view(&b, &e, "2026-12-20T00:00:00Z");
        let note = v.end_note().unwrap();
        // 60 h flach plus 4,8 h vor dem Knick (0,2 °P bei 1 °P/Tag)
        assert!(note.contains("2,7 Tage"), "{note}");

        // nur 1,5 Tage stabil: kein Hinweis
        let e = evaluation_flat_after(132, 96);
        assert_eq!(view(&b, &e, "2026-12-20T00:00:00Z").end_note(), None);

        // läuft noch: nie ein Hinweis
        let e = evaluation_flat_after(132, 72);
        let running = batch("Pils", None);
        assert_eq!(view(&running, &e, "2026-12-06T12:00:00Z").end_note(), None);

        // Lücke von 12 h im stabilen Teil: zählt nicht als stabil
        let mut gappy = evaluation_flat_after(132, 72);
        gappy.points.retain(|p| {
            let h = (p.timestamp - at("2026-12-01T00:00:00Z")).num_hours();
            !(100..112).contains(&h)
        });
        assert_eq!(view(&b, &gappy, "2026-12-20T00:00:00Z").end_note(), None);

        // Spindel war 2 Tage vor dem Abfüllen still: wir wissen es nicht
        let late = batch("Pils", Some("2026-12-08T12:00:00Z"));
        assert_eq!(view(&late, &e, "2026-12-20T00:00:00Z").end_note(), None);
    }

    #[test]
    fn rate_erst_nach_der_anlaufzeit() {
        let b = batch("A", None);
        let e = evaluation(24);
        let charts = view(&b, &e, "2026-12-02T00:00:00Z").charts();
        let first_rate_day = charts[1].chart.line[0].0;
        assert!((first_rate_day - 0.25).abs() < 1e-9, "{first_rate_day}");
        assert_eq!(charts[0].chart.line[0].0, 0.0);
    }

    #[test]
    fn kurz_nach_dem_anstellen_keine_leeren_diagramme() {
        let b = batch("A", None);
        // eine Messung: gar kein Diagramm; 2 h: Extrakt und Temperatur, Rate noch nicht
        let e = evaluation(0);
        assert!(view(&b, &e, "2026-12-01T00:05:00Z").charts().is_empty());
        let e = evaluation(2);
        let titles: Vec<_> = view(&b, &e, "2026-12-01T02:05:00Z")
            .charts()
            .iter()
            .map(|c| c.title)
            .collect();
        assert_eq!(titles, ["Extrakt (°P)", "Temperatur (°C)"]);
    }

    #[test]
    fn ohne_messungen_keine_kacheln() {
        let b = batch("A", None);
        let e = crate::processing::Evaluation::from_points(Vec::new(), None);
        let v = view(&b, &e, "2026-12-01T00:20:00Z");
        assert!(v.tiles().is_empty());
        assert_eq!(v.silence(), None);
        let v = view(&b, &e, "2026-12-01T02:00:00Z");
        assert_eq!(v.silence(), Some(TimeDelta::hours(2)));
    }

    fn local(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
        use chrono::TimeZone;
        Local
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn gaertag_wechselt_um_mitternacht() {
        let start = local(2026, 12, 10, 22, 0);
        assert_eq!(calendar_day(start, local(2026, 12, 10, 23, 59)), 1);
        assert_eq!(calendar_day(start, local(2026, 12, 11, 0, 0)), 2);
        assert_eq!(calendar_day(start, local(2026, 12, 11, 0, 1)), 2);
        assert_eq!(calendar_day(start, local(2026, 12, 13, 12, 0)), 4);
        // vor dem Beginn (Uhr falsch o. ä.) nie Tag 0
        assert_eq!(calendar_day(start, local(2026, 12, 9, 12, 0)), 1);
        assert_eq!(weekday_date(date_of_day(start, 2)), "Fr 11.12.");
        assert_eq!(day_start(date_of_day(start, 2)), local(2026, 12, 11, 0, 0));
    }

    /// Alle 15 min ab `start`, Extrakt sinkt 0,1 °P pro Stunde ab 12
    fn falling(start: DateTime<Utc>, hours: i64) -> Evaluation {
        let mut e = evaluation(hours);
        for (i, p) in e.points.iter_mut().enumerate() {
            p.timestamp = start + TimeDelta::minutes(15 * i as i64);
            p.gravity_plato = 12.0 - 0.025 * i as f64;
            p.temperature_c = if i % 2 == 0 { 14.0 } else { 16.0 };
        }
        Evaluation::from_points(e.points, Some(12.0))
    }

    #[test]
    fn tagesuebersicht_nach_kalendertagen() {
        let start = local(2026, 12, 10, 22, 0);
        let mut b = batch("A", None);
        b.started_at = start;
        // 30 h: Tag 1 hat 8 Messungen (22:00 bis 23:45), Tag 2 alle 96, Tag 3 den Rest
        let e = falling(start, 30);
        let v = BatchView {
            now: local(2026, 12, 12, 4, 0),
            ..view(&b, &e, "2026-12-12T00:00:00Z")
        };
        let rows = v.day_rows();
        assert_eq!(
            rows.iter().map(|r| r.measurements).collect::<Vec<_>>(),
            [8, 96, 17]
        );
        assert_eq!(rows[0].date, date_of_day(start, 1));
        // Tag 1 endet mit der Messung um 23:45: 7 Schritte à 0,025 °P
        assert!((rows[0].gravity_plato.unwrap() - 11.825).abs() < 1e-9);
        assert!((rows[0].drop_plato.unwrap() - 0.175).abs() < 1e-9);
        assert!((rows[1].drop_plato.unwrap() - 2.4).abs() < 1e-9);
        assert_eq!(rows[1].temperature_c, Some(15.0));
        assert!(!rows[1].in_progress && rows[2].in_progress);
        assert_eq!(v.current_day(), Some(3));
        assert_eq!(v.tiles()[6].value, "3");
        // Tag-Achse: 3 Kalendertage, der erste nur 2 Stunden lang
        let days = &v.charts()[0].chart.days;
        assert_eq!(days.len(), 3);
        assert!((days[0].1 - 2.0 / 24.0).abs() < 1e-9, "{days:?}");
    }

    #[test]
    fn stille_tage_stehen_in_der_uebersicht() {
        let start = local(2026, 12, 10, 8, 0);
        let mut b = batch("A", None);
        b.started_at = start;
        let e = falling(start, 4);
        // Zwei Tage später ohne neue Messung: Tag 2 und 3 leer
        let v = BatchView {
            now: local(2026, 12, 12, 9, 0),
            ..view(&b, &e, "2026-12-12T00:00:00Z")
        };
        let rows = v.day_rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].measurements, 0);
        assert_eq!(rows[1].gravity_plato, None);
        assert_eq!(rows[1].drop_plato, None);
        assert!(v.notice().is_some());
    }
}
