//! Gärkurve: Extraktabbau von OG nach FG über die Zeit.
//!
//! Das Modell kennt **keine echte Uhr**. Alle Funktionen bekommen die
//! Simulationszeit seit dem Anstellen der Hefe (`t`). Der Zeitraffer lebt
//! ausschließlich in `clock.rs`. Dadurch ist das Modell rein und ohne Warten testbar.
//!
//! # Kurvenform: modifizierte Gompertz-Funktion (Zwietering et al., 1990)
//!
//! ```text
//! y(t) = A · exp(−exp(μm · e / A · (λ − t) + 1))
//! ```
//!
//! - `A`: gesamter Extraktabbau (OG − FG)
//! - `μm`: maximale Abbaurate (°P/Tag), erreicht am Wendepunkt `t = λ + A / (μm · e)`
//! - `λ`: Anlaufphase, definiert als Schnittpunkt der Wendetangente mit der Startlinie
//!
//! Im Gegensatz zur logistischen Funktion ist die Kurve **asymmetrisch**: Der Wendepunkt
//! liegt bei ca. 37 % Vergärung, danach folgt ein langer, flacher Auslauf (Nachgärung).
//!
//! Intern wird mit `b = μm · e / A` (pro Tag) gerechnet. `b` wird so gewählt, dass nach
//! `duration` 95 % vergoren sind. Weil die Kurve bei t = 0 nicht exakt 0 ist, wird normiert:
//! `Fortschritt(t) = (F(t) − F(0)) / (1 − F(0))`. Damit startet sie **exakt bei OG**
//! und nähert sich FG asymptotisch an. Durch die Normierung liegt der Stützpunkt bei
//! `duration` minimal unter 95 % (siehe Tests).

use std::time::Duration;

use garwerk_core::units::Plato;

const SECS_PER_DAY: f64 = 86_400.0;

/// Fortschritt der (unnormierten) Kurve nach `duration`.
const PROGRESS_AT_DURATION: f64 = 0.95;

/// Ungültige Parameter für ein [`FermentationProfile`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProfileError {
    #[error("Restextrakt (FG {fg}) muss kleiner als die Stammwürze (OG {og}) sein")]
    FgNotBelowOg { og: Plato, fg: Plato },
    #[error(
        "Gärdauer ({}) muss länger als die Anlaufphase ({}) sein",
        humantime::format_duration(*.duration),
        humantime::format_duration(*.lag)
    )]
    DurationNotAfterLag { lag: Duration, duration: Duration },
}

/// Parameter und vorberechnete Kurvenkonstanten einer simulierten Gärung.
#[derive(Debug, Clone, PartialEq)]
pub struct FermentationProfile {
    og: Plato,
    fg: Plato,
    lag: Duration,
    duration: Duration,
    /// Gompertz-Steilheit `b = μm · e / A`, pro Tag
    b: f64,
    /// Anlaufphase λ in Tagen
    lag_days: f64,
    /// Wert der Kurve bei t = 0, für die Normierung
    f0: f64,
}

impl FermentationProfile {
    /// Erstellt ein Profil.
    ///
    /// - `og`: Stammwürze beim Anstellen
    /// - `fg`: erwarteter scheinbarer Restextrakt
    /// - `lag`: Anlaufphase λ (Schnittpunkt der Wendetangente mit der Startlinie)
    /// - `duration`: Zeit ab Anstellen, bis ca. 95 % vergoren sind
    pub fn new(
        og: Plato,
        fg: Plato,
        lag: Duration,
        duration: Duration,
    ) -> Result<Self, ProfileError> {
        if og.value().is_nan() || fg.value().is_nan() || fg.value() >= og.value() {
            return Err(ProfileError::FgNotBelowOg { og, fg });
        }
        if duration <= lag {
            return Err(ProfileError::DurationNotAfterLag { lag, duration });
        }

        let lag_days = days(lag);
        // Aus exp(−exp(b·(λ − T) + 1)) = 95 % folgt b:
        let b = (1.0 - (-PROGRESS_AT_DURATION.ln()).ln()) / (days(duration) - lag_days);
        let f0 = gompertz(b, lag_days, 0.0);

        Ok(Self {
            og,
            fg,
            lag,
            duration,
            b,
            lag_days,
            f0,
        })
    }

    pub fn og(&self) -> Plato {
        self.og
    }

    pub fn fg(&self) -> Plato {
        self.fg
    }

    pub fn lag(&self) -> Duration {
        self.lag
    }

    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Zeitpunkt der stärksten Gärung (Wendepunkt): `λ + 1 / b`.
    pub fn peak_at(&self) -> Duration {
        Duration::from_secs_f64((self.lag_days + 1.0 / self.b) * SECS_PER_DAY)
    }

    /// Vergärungsfortschritt: 0.0 beim Anstellen, gegen 1.0 bei Erreichen von FG.
    pub fn progress_at(&self, t: Duration) -> f64 {
        let f = gompertz(self.b, self.lag_days, days(t));
        ((f - self.f0) / (1.0 - self.f0)).clamp(0.0, 1.0)
    }

    /// Scheinbarer Extrakt zum Zeitpunkt `t` (ohne Messrauschen).
    pub fn gravity_at(&self, t: Duration) -> Plato {
        Plato(self.og.value() - self.total_drop() * self.progress_at(t))
    }

    /// Abbaurate in °P pro Tag (positiv = Extrakt sinkt).
    pub fn rate_at(&self, t: Duration) -> f64 {
        // dF/dt = b · u · e^(−u)  mit  u = exp(b·(λ − t) + 1)
        let u = self.inner(t);
        self.total_drop() * self.b * u * (-u).exp() / (1.0 - self.f0)
    }

    /// Gäraktivität normiert auf 0.0–1.0 (1.0 = maximale Abbaurate am Wendepunkt).
    ///
    /// Grundlage für Erwärmung durch die Gärung und für die Rauschstärke
    /// (CO₂-Bläschen bewegen die Spindel).
    pub fn activity_at(&self, t: Duration) -> f64 {
        // u · e^(−u) hat sein Maximum 1/e bei u = 1 (Wendepunkt)
        let u = self.inner(t);
        u * (-u).exp() * std::f64::consts::E
    }

    fn total_drop(&self) -> f64 {
        self.og.value() - self.fg.value()
    }

    fn inner(&self, t: Duration) -> f64 {
        (self.b * (self.lag_days - days(t)) + 1.0).exp()
    }
}

/// Unnormierte Gompertz-Kurve (0..1) zum Zeitpunkt `t` (Tage).
fn gompertz(b: f64, lag_days: f64, t: f64) -> f64 {
    (-(b * (lag_days - t) + 1.0).exp()).exp()
}

fn days(d: Duration) -> f64 {
    d.as_secs_f64() / SECS_PER_DAY
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(n: f64) -> Duration {
        Duration::from_secs_f64(n * SECS_PER_DAY)
    }

    /// Typisches Vollbier: 12 °P → 2.5 °P, 1 Tag Anlauf, 95 % nach 10 Tagen.
    fn vollbier() -> FermentationProfile {
        FermentationProfile::new(Plato(12.0), Plato(2.5), d(1.0), d(10.0)).unwrap()
    }

    /// Stündliche Zeitpunkte über 30 Tage
    fn hourly_30_days() -> impl Iterator<Item = Duration> {
        (0..=30 * 24).map(|h| Duration::from_secs(h * 3600))
    }

    #[test]
    fn startet_exakt_bei_og() {
        assert!((vollbier().gravity_at(Duration::ZERO).value() - 12.0).abs() < 1e-9);
    }

    #[test]
    fn faellt_monoton_und_bleibt_zwischen_og_und_fg() {
        let p = vollbier();
        let mut prev = p.gravity_at(Duration::ZERO).value();
        for t in hourly_30_days() {
            let g = p.gravity_at(t).value();
            assert!(g <= prev + 1e-12, "steigt bei {t:?}: {prev} -> {g}");
            assert!((2.5..=12.0).contains(&g), "außerhalb OG/FG bei {t:?}: {g}");
            prev = g;
        }
    }

    #[test]
    fn anlaufphase_ist_ruhig() {
        let p = vollbier();
        let half_lag = p.progress_at(d(0.5));
        assert!(half_lag < 0.03, "nach halber Anlaufphase schon {half_lag}");
        // λ ist der Schnittpunkt der Wendetangente, die Kurve hat dort schon leicht angezogen
        let at_lag = p.progress_at(d(1.0));
        assert!(at_lag < 0.07, "nach der Anlaufphase schon {at_lag}");
    }

    #[test]
    fn nach_duration_etwa_95_prozent() {
        let progress = vollbier().progress_at(d(10.0));
        assert!((0.93..=0.95).contains(&progress), "war {progress}");
    }

    #[test]
    fn naehert_sich_fg_an() {
        let g = vollbier().gravity_at(d(30.0)).value();
        assert!(g - 2.5 < 0.01, "nach 30 Tagen noch {g}");
    }

    #[test]
    fn asymmetrisch_frueher_peak_langer_auslauf() {
        let p = vollbier();
        let peak = days(p.peak_at());
        let middle = (1.0 + 10.0) / 2.0;
        assert!(
            peak < middle,
            "Wendepunkt {peak} nicht vor der Mitte {middle}"
        );
        assert!(p.progress_at(d(middle)) > 0.5);
    }

    #[test]
    fn aktivitaet_peak_am_wendepunkt() {
        let p = vollbier();
        let peak = p.activity_at(p.peak_at());
        assert!((peak - 1.0).abs() < 1e-9, "Peak war {peak}");
        for t in hourly_30_days() {
            let a = p.activity_at(t);
            assert!((0.0..=1.0).contains(&a));
        }
        assert!(p.activity_at(d(20.0)) < 0.05);
    }

    #[test]
    fn rate_passt_zur_kurve() {
        // Numerische Ableitung vs. analytische Rate
        let p = vollbier();
        for day in [0.5, 2.0, days(p.peak_at()), 8.0] {
            let h = 1e-4;
            let numeric = (p.gravity_at(d(day)).value() - p.gravity_at(d(day + h)).value()) / h;
            let analytic = p.rate_at(d(day));
            assert!(
                (numeric - analytic).abs() < 1e-3,
                "Tag {day}: {numeric} vs {analytic}"
            );
        }
    }

    #[test]
    fn ohne_anlaufphase_moeglich() {
        let p = FermentationProfile::new(Plato(12.0), Plato(2.5), Duration::ZERO, d(7.0)).unwrap();
        assert!((p.gravity_at(Duration::ZERO).value() - 12.0).abs() < 1e-9);
    }

    #[test]
    fn ungueltige_parameter_werden_abgelehnt() {
        assert!(matches!(
            FermentationProfile::new(Plato(2.5), Plato(12.0), d(1.0), d(10.0)),
            Err(ProfileError::FgNotBelowOg { .. })
        ));
        assert!(matches!(
            FermentationProfile::new(Plato(12.0), Plato(f64::NAN), d(1.0), d(10.0)),
            Err(ProfileError::FgNotBelowOg { .. })
        ));
        assert!(matches!(
            FermentationProfile::new(Plato(12.0), Plato(2.5), d(10.0), d(10.0)),
            Err(ProfileError::DurationNotAfterLag { .. })
        ));
    }

    #[test]
    fn fehlermeldung_lesbar() {
        let err = FermentationProfile::new(Plato(12.0), Plato(2.5), d(2.0), d(1.0)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Gärdauer (1day) muss länger als die Anlaufphase (2days) sein"
        );
    }
}
