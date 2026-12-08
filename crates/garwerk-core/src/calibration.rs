//! Kalibrierpolynom der iSpindel: Neigungswinkel → Extrakt in °P, und umgekehrt.
//!
//! Die iSpindel misst nur den Winkel (`tilt`). Die Dichte rechnet sie mit einem
//! Polynom aus, das man pro Spindel einmal selbst bestimmt (in der Firmware als
//! Formel, z. B. `-0.00031*tilt^2+0.557*tilt-14.054`). Bei uns ist das Polynom
//! immer auf **°P** kalibriert.
//!
//! - Server: Winkel → °P (z. B. um mit einer korrigierten Kalibrierung neu zu rechnen)
//! - Simulator: °P der Gärkurve → Winkel (Umkehrung), dort wird gerauscht, dann
//!   wieder → °P, genau wie in der echten Spindel
//!
//! Die Umkehrung wird numerisch per Bisektion gerechnet. Dafür muss das Polynom im
//! gültigen Winkelbereich streng steigen; das prüft [`Calibration::new`].

use std::ops::RangeInclusive;

use crate::units::Plato;

/// Ungültige Kalibrierung oder Wert außerhalb des Kalibrierbereichs.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CalibrationError {
    #[error("Kalibrierpolynom braucht mindestens einen Koeffizienten")]
    NoCoefficients,
    #[error("Koeffizienten und Winkelbereich müssen endliche Zahlen sein")]
    NonFinite,
    #[error("ungültiger Winkelbereich {min}° … {max}°")]
    InvalidRange { min: f64, max: f64 },
    #[error("Kalibrierpolynom steigt nicht überall im Bereich {min}° … {max}°")]
    NotIncreasing { min: f64, max: f64 },
    #[error("{gravity} liegt außerhalb des Kalibrierbereichs ({min} … {max})")]
    OutOfRange {
        gravity: Plato,
        min: Plato,
        max: Plato,
    },
}

/// Polynom `°P = c0 + c1·tilt + c2·tilt² + …`, gültig in einem Winkelbereich.
#[derive(Debug, Clone, PartialEq)]
pub struct Calibration {
    /// Koeffizienten aufsteigend nach Potenz: `[c0, c1, c2, …]`
    coeffs: Vec<f64>,
    tilt_range: RangeInclusive<f64>,
}

/// Physikalisch möglicher Winkelbereich der Spindel.
pub const FULL_TILT_RANGE: RangeInclusive<f64> = 0.0..=90.0;

/// Schrittweite für die Prüfung, ob das Polynom steigt.
const MONOTONY_CHECK_STEP_DEG: f64 = 0.1;

impl Calibration {
    /// Erstellt eine Kalibrierung aus Koeffizienten `[c0, c1, c2, …]` (aufsteigend).
    ///
    /// `tilt_range`: Winkelbereich, in dem das Polynom gilt und streng steigt.
    pub fn new(
        coeffs: Vec<f64>,
        tilt_range: RangeInclusive<f64>,
    ) -> Result<Self, CalibrationError> {
        if coeffs.is_empty() {
            return Err(CalibrationError::NoCoefficients);
        }
        let (min, max) = (*tilt_range.start(), *tilt_range.end());
        if coeffs.iter().chain([&min, &max]).any(|c| !c.is_finite()) {
            return Err(CalibrationError::NonFinite);
        }
        if min >= max || min < *FULL_TILT_RANGE.start() || max > *FULL_TILT_RANGE.end() {
            return Err(CalibrationError::InvalidRange { min, max });
        }

        let cal = Self { coeffs, tilt_range };
        let steps = ((max - min) / MONOTONY_CHECK_STEP_DEG).ceil() as usize;
        let mut prev = cal.eval(min);
        for i in 1..=steps {
            let tilt = (min + i as f64 * MONOTONY_CHECK_STEP_DEG).min(max);
            let next = cal.eval(tilt);
            if next <= prev {
                return Err(CalibrationError::NotIncreasing { min, max });
            }
            prev = next;
        }
        Ok(cal)
    }

    /// Beispielkalibrierung `-0.00031·tilt² + 0.557·tilt − 14.054` (°P).
    ///
    /// Stammt aus dem Eingabehinweis im Konfigurationsportal der iSpindel-Firmware,
    /// **nicht** aus einer echten Kalibrierung. Ergibt ca. 26° in Wasser und ca. 49°
    /// bei 12 °P. Für den Simulator, bis echte Spindeln kalibriert sind.
    pub fn example() -> Self {
        Self::new(vec![-14.054, 0.557, -0.00031], FULL_TILT_RANGE)
            .expect("Beispielkalibrierung ist gültig")
    }

    pub fn coeffs(&self) -> &[f64] {
        &self.coeffs
    }

    pub fn tilt_range(&self) -> &RangeInclusive<f64> {
        &self.tilt_range
    }

    /// Extrakt zu einem Winkel. Außerhalb des Bereichs wird das Polynom trotzdem
    /// ausgewertet (die echte Spindel macht das auch), das Ergebnis ist dann unsicher.
    pub fn gravity_at(&self, tilt_deg: f64) -> Plato {
        Plato(self.eval(tilt_deg))
    }

    /// Winkel, bei dem die Spindel den Extrakt `gravity` anzeigt (Umkehrung).
    pub fn tilt_for(&self, gravity: Plato) -> Result<f64, CalibrationError> {
        let (mut lo, mut hi) = (*self.tilt_range.start(), *self.tilt_range.end());
        let (min, max) = (self.eval(lo), self.eval(hi));
        let target = gravity.value();
        if !(min..=max).contains(&target) {
            return Err(CalibrationError::OutOfRange {
                gravity,
                min: Plato(min),
                max: Plato(max),
            });
        }
        // Polynom steigt streng: Bisektion konvergiert sicher
        while hi - lo > 1e-9 {
            let mid = (lo + hi) / 2.0;
            if self.eval(mid) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok((lo + hi) / 2.0)
    }

    /// Horner-Schema
    fn eval(&self, x: f64) -> f64 {
        self.coeffs.iter().rev().fold(0.0, |acc, c| acc * x + c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beispielkalibrierung_plausibel() {
        let cal = Calibration::example();
        // Wasser (0 °P) bei ca. 26°, Vollbier-Würze (12 °P) bei ca. 49°
        let water = cal.tilt_for(Plato(0.0)).unwrap();
        assert!((25.0..=27.0).contains(&water), "Wasser bei {water}°");
        let wort = cal.tilt_for(Plato(12.0)).unwrap();
        assert!((48.0..=50.0).contains(&wort), "12 °P bei {wort}°");
    }

    #[test]
    fn auswertung_wie_firmware_formel() {
        // -0.00031*tilt^2+0.557*tilt-14.054 bei tilt = 50
        let p = Calibration::example().gravity_at(50.0).value();
        let expected = -0.00031 * 50.0 * 50.0 + 0.557 * 50.0 - 14.054;
        assert!((p - expected).abs() < 1e-12);
    }

    #[test]
    fn umkehrung_hin_und_zurueck() {
        let cal = Calibration::example();
        for p in [-1.0, 0.0, 2.5, 8.0, 12.0, 16.0, 20.0] {
            let tilt = cal.tilt_for(Plato(p)).unwrap();
            let back = cal.gravity_at(tilt).value();
            assert!((back - p).abs() < 1e-6, "{p} °P -> {tilt}° -> {back} °P");
        }
    }

    #[test]
    fn ausserhalb_des_bereichs() {
        let cal = Calibration::new(vec![-14.054, 0.557, -0.00031], 20.0..=70.0).unwrap();
        assert!(matches!(
            cal.tilt_for(Plato(40.0)),
            Err(CalibrationError::OutOfRange { .. })
        ));
        assert!(matches!(
            cal.tilt_for(Plato(-5.0)),
            Err(CalibrationError::OutOfRange { .. })
        ));
    }

    #[test]
    fn nicht_steigendes_polynom_wird_abgelehnt() {
        // Scheitelpunkt bei 45°: fällt danach
        let err = Calibration::new(vec![0.0, 0.9, -0.01], FULL_TILT_RANGE).unwrap_err();
        assert!(matches!(err, CalibrationError::NotIncreasing { .. }));
        // Im Bereich vor dem Scheitel ist dasselbe Polynom in Ordnung
        assert!(Calibration::new(vec![0.0, 0.9, -0.01], 0.0..=40.0).is_ok());
    }

    #[test]
    fn ungueltige_parameter() {
        assert_eq!(
            Calibration::new(vec![], FULL_TILT_RANGE),
            Err(CalibrationError::NoCoefficients)
        );
        assert_eq!(
            Calibration::new(vec![0.0, f64::NAN], FULL_TILT_RANGE),
            Err(CalibrationError::NonFinite)
        );
        assert!(matches!(
            Calibration::new(vec![0.0, 1.0], 50.0..=20.0),
            Err(CalibrationError::InvalidRange { .. })
        ));
        assert!(matches!(
            Calibration::new(vec![0.0, 1.0], 0.0..=120.0),
            Err(CalibrationError::InvalidRange { .. })
        ));
    }
}
