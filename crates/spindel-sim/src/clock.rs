//! Zeitraffer: Abbildung von Simulationszeit auf echte Zeit.
//!
//! Die Modelle (Gärkurve, Temperatur) kennen nur die **Simulationszeit** seit dem
//! Abfüllen. Diese Uhr übersetzt sie in echte Zeit:
//!
//! ```text
//! Simulationszeit = echte Zeit seit Start · time_lapse
//! ```
//!
//! Bei `time_lapse = 1440` dauert ein simulierter Tag eine echte Minute, ein
//! Messintervall von 15 min also 0,625 s.
//!
//! # Simulierte Uhrzeit
//!
//! Die echte iSpindel sendet keinen Zeitstempel, der Server nimmt die Empfangszeit.
//! Im Zeitraffer wäre die für Diagramme und Report falsch. Deshalb liefert
//! [`SimClock::wall_time_at`] zusätzlich die simulierte Uhrzeit: Startzeitpunkt
//! plus Simulationszeit. Ob und wie sie mitgesendet wird, entscheidet der Versand.
//!
//! # Kein Auseinanderdriften
//!
//! [`SimClock::sleep_until`] wartet auf einen **absoluten** Zeitpunkt, nicht eine
//! Dauer. Verzögerungen (langsamer Server) summieren sich dadurch nicht auf; eine
//! verspätete Spindel holt automatisch auf.
//!
//! Die Uhr nutzt `tokio::time`. In Tests lässt sich die Zeit dadurch anhalten und
//! vorspulen (`#[tokio::test(start_paused = true)]`), ohne echt zu warten.

use std::time::{Duration, SystemTime};

use tokio::time::Instant;

/// Ungültiger Zeitraffer-Faktor.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("Zeitraffer-Faktor muss eine Zahl > 0 sein, war {0}")]
pub struct InvalidTimeLapse(pub f64);

/// Uhr der Simulation, gestartet beim Abfüllen (Simulationszeit 0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimClock {
    time_lapse: f64,
    /// Echter Startzeitpunkt (monoton, für das Warten)
    real_start: Instant,
    /// Simulierte Uhrzeit beim Start
    wall_start: SystemTime,
}

impl SimClock {
    /// Startet jetzt; die simulierte Uhrzeit beginnt bei der aktuellen Uhrzeit.
    pub fn start(time_lapse: f64) -> Result<Self, InvalidTimeLapse> {
        Self::start_at(time_lapse, SystemTime::now())
    }

    /// Startet jetzt; die simulierte Uhrzeit beginnt bei `wall_start`
    /// (z. B. um eine Gärung „von letzter Woche“ zu simulieren).
    pub fn start_at(time_lapse: f64, wall_start: SystemTime) -> Result<Self, InvalidTimeLapse> {
        if !(time_lapse.is_finite() && time_lapse > 0.0) {
            return Err(InvalidTimeLapse(time_lapse));
        }
        Ok(Self {
            time_lapse,
            real_start: Instant::now(),
            wall_start,
        })
    }

    pub fn time_lapse(&self) -> f64 {
        self.time_lapse
    }

    /// Simulierte Uhrzeit beim Start (Simulationszeit 0).
    pub fn wall_start(&self) -> SystemTime {
        self.wall_start
    }

    /// Echte Dauer, die eine Simulationsdauer braucht.
    pub fn sim_to_real(&self, sim: Duration) -> Duration {
        secs_saturating(sim.as_secs_f64() / self.time_lapse)
    }

    /// Simulationsdauer, die in einer echten Dauer vergeht.
    pub fn real_to_sim(&self, real: Duration) -> Duration {
        secs_saturating(real.as_secs_f64() * self.time_lapse)
    }

    /// Aktuelle Simulationszeit seit dem Start.
    pub fn now(&self) -> Duration {
        self.real_to_sim(self.real_start.elapsed())
    }

    /// Simulierte Uhrzeit zur Simulationszeit `sim`.
    pub fn wall_time_at(&self, sim: Duration) -> SystemTime {
        self.wall_start + sim
    }

    /// Wartet, bis die Simulationszeit `sim` erreicht ist. Liegt sie schon in
    /// der Vergangenheit, kehrt die Funktion sofort zurück.
    pub async fn sleep_until(&self, sim: Duration) {
        let deadline = self
            .real_start
            .checked_add(self.sim_to_real(sim))
            .unwrap_or_else(far_future);
        tokio::time::sleep_until(deadline).await;
    }
}

/// Sekunden → Duration, bei Überlauf `Duration::MAX` statt Panik.
fn secs_saturating(secs: f64) -> Duration {
    Duration::try_from_secs_f64(secs).unwrap_or(Duration::MAX)
}

/// Ein Zeitpunkt, der praktisch nie erreicht wird (ca. 30 Jahre).
fn far_future() -> Instant {
    Instant::now() + Duration::from_secs(86_400 * 365 * 30)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);
    const DAY: Duration = Duration::from_secs(86_400);

    #[test]
    fn umrechnung_ein_tag_pro_minute() {
        let clock = SimClock::start(1440.0).unwrap();
        assert_eq!(clock.sim_to_real(DAY), MINUTE);
        assert_eq!(clock.real_to_sim(MINUTE), DAY);
        // 15-min-Intervall der Spindel: 0,625 s
        assert_eq!(clock.sim_to_real(15 * MINUTE), Duration::from_millis(625));
    }

    #[test]
    fn echtzeit_und_zeitlupe() {
        let realtime = SimClock::start(1.0).unwrap();
        assert_eq!(realtime.sim_to_real(DAY), DAY);
        let slow = SimClock::start(0.5).unwrap();
        assert_eq!(slow.sim_to_real(MINUTE), 2 * MINUTE);
    }

    #[test]
    fn ungueltiger_faktor() {
        for lapse in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(SimClock::start(lapse).is_err(), "{lapse}");
        }
    }

    #[test]
    fn ueberlauf_ohne_panik() {
        let clock = SimClock::start(f64::MAX).unwrap();
        assert_eq!(clock.real_to_sim(DAY), Duration::MAX);
    }

    #[test]
    fn simulierte_uhrzeit() {
        let start = SystemTime::UNIX_EPOCH + 1000 * DAY;
        let clock = SimClock::start_at(1440.0, start).unwrap();
        assert_eq!(clock.wall_start(), start);
        assert_eq!(clock.wall_time_at(3 * DAY), start + 3 * DAY);
    }

    #[tokio::test(start_paused = true)]
    async fn simulationszeit_laeuft_im_zeitraffer() {
        let clock = SimClock::start(1440.0).unwrap();
        assert_eq!(clock.now(), Duration::ZERO);
        tokio::time::advance(Duration::from_secs(90)).await;
        assert_eq!(clock.now(), DAY + DAY / 2);
    }

    #[tokio::test(start_paused = true)]
    async fn warten_bis_simulationszeitpunkt() {
        let clock = SimClock::start(1440.0).unwrap();
        let real_start = Instant::now();
        clock.sleep_until(15 * MINUTE).await;
        assert_eq!(real_start.elapsed(), Duration::from_millis(625));
        assert_eq!(clock.now(), 15 * MINUTE);
    }

    #[tokio::test(start_paused = true)]
    async fn verpasster_zeitpunkt_kehrt_sofort_zurueck() {
        let clock = SimClock::start(1440.0).unwrap();
        tokio::time::advance(Duration::from_secs(10)).await;
        let before = Instant::now();
        clock.sleep_until(MINUTE).await;
        assert_eq!(before.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn kein_auseinanderdriften_bei_verzoegerung() {
        // Jede Messung braucht 0,2 s (z. B. langsamer Server); trotzdem landet
        // die 100. Messung genau bei 100 · 0,625 s, nicht später
        let clock = SimClock::start(1440.0).unwrap();
        let real_start = Instant::now();
        for n in 1..=100u32 {
            clock.sleep_until(n * 15 * MINUTE).await;
            tokio::time::advance(Duration::from_millis(200)).await;
        }
        let expected = 100 * Duration::from_millis(625) + Duration::from_millis(200);
        assert_eq!(real_start.elapsed(), expected);
    }
}
