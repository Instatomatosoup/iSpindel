//! Einheiten und Umrechnungen.
//!
//! **Interne Recheneinheit ist Grad Plato** ([`Plato`]). So wird im Brauprozess
//! auch manuell gemessen, und so erscheint es in Diagrammen und Report.
//! [`SpecificGravity`] dient nur zur Umrechnung, Zusatzanzeige und für die ABV-Formel.
//!
//! Die Umrechnungen sind gängige Näherungsformeln. Sie sind nicht exakt
//! zueinander invers (Abweichung im Hobbybereich vernachlässigbar, siehe Tests).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Extraktgehalt in Grad Plato (°P): Massenprozent gelöster Stoffe (v. a. Zucker).
///
/// Während der Gärung ist das der *scheinbare* Extrakt: Alkohol ist leichter als
/// Wasser und verfälscht die Dichtemessung. Bei sehr trockenen Bieren sind daher
/// Werte knapp unter 0 °P möglich und werden bewusst nicht abgelehnt.
///
/// ```
/// use garwerk_core::units::Plato;
///
/// let og = Plato(12.0);
/// assert_eq!(og.to_string(), "12.0 °P");
/// assert_eq!(format!("{:.2}", og), "12.00 °P");
/// assert!((og.to_sg().value() - 1.048).abs() < 0.001);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Plato(pub f64);

impl Plato {
    /// Rohwert in °P.
    pub fn value(self) -> f64 {
        self.0
    }

    /// Umrechnung nach SG: `SG = 1 + P / (258.6 − (P / 258.2) · 227.1)`
    pub fn to_sg(self) -> SpecificGravity {
        let p = self.0;
        SpecificGravity(1.0 + p / (258.6 - (p / 258.2) * 227.1))
    }
}

impl fmt::Display for Plato {
    /// Standard: eine Nachkommastelle (wie bei manueller Messung), `{:.2}` für mehr.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let precision = f.precision().unwrap_or(1);
        write!(f, "{:.*} °P", precision, self.0)
    }
}

/// Spezifisches Gewicht (SG): Dichte relativ zu Wasser, z. B. `1.048`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpecificGravity(pub f64);

impl SpecificGravity {
    /// Rohwert (dimensionslos).
    pub fn value(self) -> f64 {
        self.0
    }

    /// Umrechnung nach °P: `P = −616.868 + 1111.14·SG − 630.272·SG² + 135.997·SG³`
    pub fn to_plato(self) -> Plato {
        let sg = self.0;
        Plato(-616.868 + sg * (1111.14 + sg * (-630.272 + sg * 135.997)))
    }
}

impl fmt::Display for SpecificGravity {
    /// Standard: drei Nachkommastellen, z. B. `1.048`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let precision = f.precision().unwrap_or(3);
        write!(f, "{:.*}", precision, self.0)
    }
}

/// Einheit, in der eine Spindel `gravity` sendet.
///
/// Die iSpindel rechnet `gravity` mit dem Polynom aus ihrer eigenen Konfiguration;
/// welche Einheit das ergibt, steht nicht im Paket. Automatisch erkennen geht nicht
/// zuverlässig: ein ausgegorenes Bier hat ca. 1 °P, und 1,0 sieht aus wie SG.
///
/// ```
/// use garwerk_core::units::GravityUnit;
///
/// assert_eq!(GravityUnit::Plato.to_plato(12.5).value(), 12.5);
/// assert!((GravityUnit::Sg.to_plato(1.048).value() - 11.9).abs() < 0.1);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GravityUnit {
    /// Grad Plato (Projektstandard)
    #[default]
    Plato,
    /// Spezifische Dichte (z. B. 1.048)
    Sg,
}

impl GravityUnit {
    /// Rechnet einen gesendeten Wert in °P um.
    pub fn to_plato(self, value: f64) -> Plato {
        match self {
            Self::Plato => Plato(value),
            Self::Sg => SpecificGravity(value).to_plato(),
        }
    }
}

impl fmt::Display for GravityUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Plato => "°P",
            Self::Sg => "SG",
        })
    }
}

/// Scheinbarer Vergärungsgrad als Anteil (0.0–1.0): `(OG − aktuell) / OG`, in °P.
///
/// `None`, wenn `og` nicht positiv ist (Division durch null bzw. unsinnige Eingabe).
pub fn apparent_attenuation(og: Plato, current: Plato) -> Option<f64> {
    (og.0 > 0.0).then(|| (og.0 - current.0) / og.0)
}

/// Alkoholgehalt in Vol.-% (Näherung): `(OG − aktuell) · 131.25`, in SG gerechnet.
pub fn abv(og: Plato, current: Plato) -> f64 {
    (og.to_sg().0 - current.to_sg().0) * 131.25
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64, tol: f64) {
        assert!(
            (actual - expected).abs() <= tol,
            "erwartet {expected} ± {tol}, war {actual}"
        );
    }

    #[test]
    fn wasser_ist_null_plato_und_sg_eins() {
        assert_close(Plato(0.0).to_sg().value(), 1.0, 1e-12);
        assert_close(SpecificGravity(1.0).to_plato().value(), 0.0, 0.01);
    }

    #[test]
    fn bekannte_referenzwerte() {
        // Faustregel: 1 °P ≈ 4 "Gravity Points"
        assert_close(Plato(12.0).to_sg().value(), 1.048, 0.001);
        assert_close(Plato(16.0).to_sg().value(), 1.065, 0.001);
        assert_close(SpecificGravity(1.048).to_plato().value(), 11.9, 0.1);
    }

    #[test]
    fn hin_und_rueckrechnung_im_brau_bereich() {
        // -1 bis 25 °P in 0.5er-Schritten
        for i in -2..=50 {
            let p = f64::from(i) * 0.5;
            let back = Plato(p).to_sg().to_plato().value();
            assert_close(back, p, 0.05);
        }
    }

    #[test]
    fn vergaerungsgrad() {
        let a = apparent_attenuation(Plato(12.0), Plato(2.5)).unwrap();
        assert_close(a, 0.7917, 0.0001);
        assert_eq!(apparent_attenuation(Plato(0.0), Plato(0.0)), None);
    }

    #[test]
    fn alkoholgehalt() {
        assert_close(abv(Plato(12.0), Plato(2.5)), 5.07, 0.05);
        assert_close(abv(Plato(12.0), Plato(12.0)), 0.0, 1e-12);
    }

    #[test]
    fn anzeige() {
        assert_eq!(Plato(2.54).to_string(), "2.5 °P");
        assert_eq!(SpecificGravity(1.0484).to_string(), "1.048");
    }

    #[test]
    fn serde_als_reine_zahl() {
        assert_eq!(serde_json::to_string(&Plato(12.5)).unwrap(), "12.5");
    }
}
