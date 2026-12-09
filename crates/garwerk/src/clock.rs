//! Plausibilitätsprüfung der Systemuhr.
//!
//! Raspberry Pi und Orange Pi haben in der Regel keine batteriegepufferte Uhr
//! (RTC). Ohne Internet (Pi als eigener Access Point) startet das System nach
//! einem Stromausfall mit falscher Zeit, und jede Empfangszeit wäre falsch.
//!
//! Erkennen lässt sich sicher nur ein Fall: Die Uhr steht **vor dem
//! Build-Zeitpunkt** des Programms. Dann wird gewarnt, beim Start und beim ersten
//! betroffenen Paket; ebenso, wenn die Uhr wieder stimmt. Die Messungen werden
//! trotzdem gespeichert (Rohdaten, Original-JSON bleibt erhalten).
//!
//! Nicht erkennbar: eine Uhr, die zwar nach dem Build-Zeitpunkt, aber trotzdem
//! falsch steht (z. B. wenn das System beim Booten die zuletzt gespeicherte Zeit
//! wiederherstellt). Dagegen hilft nur Hardware, siehe README „Keller-Station“.

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Utc};

/// Zeitpunkt, zu dem dieses Programm gebaut wurde.
pub fn build_time() -> DateTime<Utc> {
    env!("GARWERK_BUILD_UNIX")
        .parse::<i64>()
        .ok()
        .and_then(|secs| DateTime::from_timestamp(secs, 0))
        .unwrap_or(DateTime::UNIX_EPOCH)
}

/// Zustandswechsel der Uhr, über den einmal gewarnt bzw. informiert wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockChange {
    /// Die Uhr steht (jetzt) vor dem Build-Zeitpunkt
    BecameWrong,
    /// Die Uhr steht wieder nach dem Build-Zeitpunkt
    BecameOk,
}

/// Merkt sich, ob die Uhr zuletzt falsch war, und meldet nur Wechsel.
#[derive(Debug)]
pub struct ClockCheck {
    not_before: DateTime<Utc>,
    wrong: AtomicBool,
}

impl ClockCheck {
    /// Prüfung gegen einen festen Zeitpunkt (Tests); im Server [`build_time`].
    pub fn new(not_before: DateTime<Utc>) -> Self {
        Self {
            not_before,
            wrong: AtomicBool::new(false),
        }
    }

    pub fn not_before(&self) -> DateTime<Utc> {
        self.not_before
    }

    /// Prüft `now`; liefert einen Wechsel nur beim ersten falschen bzw. ersten
    /// wieder richtigen Zeitpunkt.
    pub fn observe(&self, now: DateTime<Utc>) -> Option<ClockChange> {
        let wrong = now < self.not_before;
        match (self.wrong.swap(wrong, Ordering::Relaxed), wrong) {
            (false, true) => Some(ClockChange::BecameWrong),
            (true, false) => Some(ClockChange::BecameOk),
            _ => None,
        }
    }

    /// Prüft `now` und schreibt bei einem Wechsel eine Zeile ins Log.
    pub fn observe_and_log(&self, now: DateTime<Utc>) {
        match self.observe(now) {
            Some(ClockChange::BecameWrong) => tracing::warn!(
                "Systemuhr steht auf {} UTC, vor dem Build-Zeitpunkt {} UTC: die Uhrzeit ist \
                 sicher falsch (Pi ohne RTC-Modul und ohne Internet?). Empfangszeitstempel sind \
                 falsch, bis die Uhr stimmt.",
                now.format("%Y-%m-%d %H:%M:%S"),
                self.not_before.format("%Y-%m-%d %H:%M:%S"),
            ),
            Some(ClockChange::BecameOk) => tracing::info!(
                "Systemuhr wieder plausibel ({} UTC); Zeitstempel ab jetzt korrekt",
                now.format("%Y-%m-%d %H:%M:%S")
            ),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: &str) -> DateTime<Utc> {
        t.parse().unwrap()
    }

    #[test]
    fn build_zeitpunkt_ist_gesetzt_und_nicht_in_der_zukunft() {
        let b = build_time();
        assert!(b > at("2026-01-01T00:00:00Z"), "{b}");
        assert!(b <= Utc::now());
    }

    #[test]
    fn richtige_uhr_meldet_nichts() {
        let check = ClockCheck::new(at("2026-12-09T00:00:00Z"));
        assert_eq!(check.observe(at("2026-12-09T00:00:00Z")), None);
        assert_eq!(check.observe(at("2027-03-01T12:00:00Z")), None);
    }

    #[test]
    fn falsche_uhr_nur_beim_wechsel_gemeldet() {
        let check = ClockCheck::new(at("2026-12-09T00:00:00Z"));
        // Pi ohne RTC nach Stromausfall: 1970 bzw. ein altes Datum
        assert_eq!(
            check.observe(at("1970-01-01T00:00:10Z")),
            Some(ClockChange::BecameWrong)
        );
        assert_eq!(check.observe(at("1970-01-01T00:15:10Z")), None);
        // Uhr wird gestellt (NTP oder RTC)
        assert_eq!(
            check.observe(at("2026-12-10T08:00:00Z")),
            Some(ClockChange::BecameOk)
        );
        assert_eq!(check.observe(at("2026-12-10T08:15:00Z")), None);
    }
}
