//! SVG-Liniendiagramme für Dashboard und PDF-Bericht. Dieselbe Funktion zeichnet
//! beide, nur Größe und Schrift unterscheiden sich ([`Style`]).
//!
//! Bewusst klein gehalten: eine Linie (am rechten Rand optional gestrichelt =
//! vorläufig), ein Band (Unsicherheit) und blasse Punkte (einzelne Messungen).
//! x ist immer „Tag seit Sudbeginn“.

use std::fmt::Write;

use crate::display::de;

const LINE: &str = "#1a7f37";
const GRID: &str = "#e3e3e3";
const AXIS_TEXT: &str = "#555";
const DOTS: &str = "#8c96a3";

/// Größe und Schrift eines Diagramms.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub width: f64,
    pub height: f64,
    pub font_size: f64,
    pub font_family: &'static str,
    /// Höchstens so viele Beschriftungen auf der Tag-Achse
    pub max_x_labels: usize,
}

/// Fürs Handy entworfen: schmal, große Schrift. Am Desktop zwei nebeneinander.
pub const WEB: Style = Style {
    width: 440.0,
    height: 240.0,
    font_size: 15.0,
    font_family: "system-ui, -apple-system, Segoe UI, Roboto, sans-serif",
    max_x_labels: 7,
};

/// A4-Bericht: volle Breite, so flach, dass drei Diagramme mit Kopf und Kennzahlen
/// auf eine Seite passen (Test in `report`).
/// Die Schrift muss im PDF-Bericht eingebettet sein.
pub const PDF: Style = Style {
    width: 720.0,
    height: 235.0,
    font_size: 12.0,
    font_family: "Libertinus Serif",
    max_x_labels: 15,
};

/// Wie die y-Achse gewählt wird.
#[derive(Debug, Clone, Copy)]
pub struct YAxis {
    /// Mindestspanne: kleine Schwankungen sollen nicht wie Ausschläge aussehen
    pub min_span: f64,
    /// Null immer zeigen (z. B. Abbaurate)
    pub include_zero: bool,
}

/// Ein Diagramm. Werte, die keine endlichen Zahlen sind, werden übersprungen.
#[derive(Debug, Clone)]
pub struct Chart {
    /// Rechtes Ende der Tag-Achse
    pub x_max: f64,
    /// Kalendertage als Abschnitte (von, bis, Beschriftung): Trennlinien um
    /// Mitternacht, Beschriftung in der Mitte des Tages. Leer = gleichmäßige
    /// Teilung in Tagen seit Beginn.
    pub days: Vec<(f64, f64, String)>,
    pub y: YAxis,
    /// (Tag, Wert)
    pub line: Vec<(f64, f64)>,
    /// Ab diesem Tag ist die Linie gestrichelt (vorläufig)
    pub provisional_from: Option<f64>,
    /// (Tag, untere Grenze, obere Grenze)
    pub band: Vec<(f64, f64, f64)>,
    /// (Tag, Wert): einzelne Messungen. Bestimmen die Achse nicht mit; was
    /// außerhalb liegt (Ausreißer), wird nicht gezeichnet.
    pub dots: Vec<(f64, f64)>,
}

impl Chart {
    /// Mindestens zwei Linienpunkte: sonst gibt es nichts zu zeichnen.
    pub fn is_drawable(&self) -> bool {
        self.line
            .iter()
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .count()
            >= 2
    }
}

/// Zeichnet das Diagramm als eigenständiges `<svg>`.
pub fn render(chart: &Chart, style: &Style) -> String {
    let Style {
        width: w,
        height: h,
        font_size: fs,
        ..
    } = *style;
    let mut s = String::new();
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" font-family="{}" font-size="{fs}" role="img">"#,
        style.font_family
    );
    let finite = |p: &&(f64, f64)| p.0.is_finite() && p.1.is_finite();
    let line: Vec<(f64, f64)> = chart.line.iter().filter(finite).copied().collect();
    if line.len() < 2 {
        let _ = write!(
            s,
            r#"<text x="{}" y="{}" text-anchor="middle" fill="{AXIS_TEXT}">noch zu wenige Messungen</text></svg>"#,
            w / 2.0,
            h / 2.0
        );
        return s;
    }
    let band: Vec<(f64, f64, f64)> = chart
        .band
        .iter()
        .filter(|b| b.0.is_finite() && b.1.is_finite() && b.2.is_finite())
        .copied()
        .collect();

    // y-Bereich aus Linie und Band, dann Mindestspanne, dann runde Teilung
    let values = line
        .iter()
        .map(|p| p.1)
        .chain(band.iter().flat_map(|b| [b.1, b.2]));
    let (mut lo, mut hi) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    });
    if chart.y.include_zero {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    if hi - lo < chart.y.min_span {
        let mid = (hi + lo) / 2.0;
        lo = mid - chart.y.min_span / 2.0;
        hi = mid + chart.y.min_span / 2.0;
        if chart.y.include_zero && lo > 0.0 {
            (lo, hi) = (0.0, chart.y.min_span);
        }
    }
    let step = nice_step((hi - lo) / 4.0);
    let lo = (lo / step).floor() * step;
    let hi = (hi / step).ceil() * step;
    let decimals = if step < 1.0 { 1 } else { 0 };

    // Ränder: links Platz für die Zahlen, unten für die Tage
    let left = fs * 3.2;
    let right = fs * 0.8;
    let top = fs * 0.8;
    let bottom = fs * 2.1;
    let x_max = chart.x_max.max(f64::EPSILON);
    let x = |d: f64| left + d.clamp(0.0, x_max) / x_max * (w - left - right);
    let y = |v: f64| top + (hi - v) / (hi - lo) * (h - top - bottom);

    // Gitter und Beschriftung
    let mut v = lo;
    while v <= hi + step / 2.0 {
        let yy = y(v);
        let _ = write!(
            s,
            r#"<line x1="{left:.1}" x2="{:.1}" y1="{yy:.1}" y2="{yy:.1}" stroke="{}" stroke-width="1"/><text x="{:.1}" y="{:.1}" text-anchor="end" fill="{AXIS_TEXT}">{}</text>"#,
            w - right,
            if v.abs() < step / 2.0 && lo < 0.0 {
                "#b5b5b5"
            } else {
                GRID
            },
            left - fs * 0.4,
            yy + fs * 0.35,
            de(v, decimals)
        );
        v += step;
    }
    if chart.days.is_empty() {
        let x_step = x_step(x_max, style.max_x_labels);
        let mut d = 0.0;
        while d <= x_max + x_step / 1000.0 {
            let _ = write!(
                s,
                r#"<text x="{:.1}" y="{:.1}" text-anchor="middle" fill="{AXIS_TEXT}">{}</text>"#,
                x(d),
                h - fs * 0.55,
                de(d, if d.fract() == 0.0 { 0 } else { 1 })
            );
            d += x_step;
        }
    } else {
        // Jeden k-ten Tag beschriften (1, 1+k, …), sehr kurze Tage nicht
        let every = label_every(chart.days.len(), style.max_x_labels);
        for (i, (from, to, label)) in chart.days.iter().enumerate() {
            if *from > 0.0 {
                let xx = x(*from);
                let _ = write!(
                    s,
                    r#"<line x1="{xx:.1}" x2="{xx:.1}" y1="{top:.1}" y2="{:.1}" stroke="{GRID}" stroke-width="1"/>"#,
                    h - bottom
                );
            }
            if i % every == 0 && x(*to) - x(*from) >= fs * 1.2 {
                let _ = write!(
                    s,
                    r#"<text x="{:.1}" y="{:.1}" text-anchor="middle" fill="{AXIS_TEXT}">{label}</text>"#,
                    x((from + to) / 2.0),
                    h - fs * 0.55
                );
            }
        }
    }
    let _ = write!(
        s,
        r#"<text x="{:.1}" y="{:.1}" text-anchor="end" fill="{AXIS_TEXT}" opacity="0.8">Tag</text>"#,
        left - fs * 1.1,
        h - fs * 0.55
    );

    // Band, Punkte, Linie (in dieser Reihenfolge, die Linie liegt oben)
    if band.len() >= 2 {
        let upper = band
            .iter()
            .map(|b| point(x(b.0), y(b.2.min(hi))))
            .collect::<Vec<_>>();
        let lower = band
            .iter()
            .rev()
            .map(|b| point(x(b.0), y(b.1.max(lo))))
            .collect::<Vec<_>>();
        let _ = write!(
            s,
            r#"<polygon points="{} {}" fill="{LINE}" fill-opacity="0.10"/>"#,
            upper.join(" "),
            lower.join(" ")
        );
    }
    let r = fs * 0.09;
    for &(d, v) in chart.dots.iter().filter(finite) {
        if (lo..=hi).contains(&v) {
            let _ = write!(
                s,
                r#"<circle cx="{:.1}" cy="{:.1}" r="{r:.1}" fill="{DOTS}" fill-opacity="0.55"/>"#,
                x(d),
                y(v)
            );
        }
    }
    let line = thin(&line, (w * 1.5) as usize);
    let (solid, dashed): (Vec<_>, Vec<_>) = match chart.provisional_from {
        Some(from) => {
            // Der Übergangspunkt gehört zu beiden Teilen, sonst entsteht eine Lücke
            let cut = line.partition_point(|p| p.0 < from);
            let split = cut.min(line.len() - 1);
            (line[..=split].to_vec(), line[split..].to_vec())
        }
        None => (line.clone(), Vec::new()),
    };
    let stroke = fs * 0.17;
    for (part, dash) in [(&solid, ""), (&dashed, r#" stroke-dasharray="6 5""#)] {
        if part.len() >= 2 {
            let pts: Vec<_> = part.iter().map(|p| point(x(p.0), y(p.1))).collect();
            let _ = write!(
                s,
                r#"<polyline points="{}" fill="none" stroke="{LINE}" stroke-width="{stroke:.1}" stroke-linejoin="round" stroke-linecap="round"{dash}/>"#,
                pts.join(" ")
            );
        }
    }
    s.push_str("</svg>");
    s
}

fn point(x: f64, y: f64) -> String {
    format!("{x:.1},{y:.1}")
}

/// Höchstens `max` Punkte: jeder k-te, der letzte immer. Die Linien sind geglättet,
/// mehr Punkte als Pixel bringen nichts außer Dateigröße.
fn thin(points: &[(f64, f64)], max: usize) -> Vec<(f64, f64)> {
    if points.len() <= max || max < 2 {
        return points.to_vec();
    }
    let k = points.len().div_ceil(max - 1);
    let mut out: Vec<_> = points.iter().step_by(k).copied().collect();
    if out.last() != points.last() {
        out.push(*points.last().unwrap());
    }
    out
}

/// Jeden wievielten Tag beschriften, damit es höchstens `max_labels` werden.
fn label_every(days: usize, max_labels: usize) -> usize {
    [1, 2, 3, 5, 7, 14]
        .into_iter()
        .find(|k| days.div_ceil(*k) <= max_labels.max(1))
        .unwrap_or(28)
}

/// Runde Schrittweite: 1, 2 oder 5 mal eine Zehnerpotenz.
fn nice_step(raw: f64) -> f64 {
    if !(raw.is_finite() && raw > 0.0) {
        return 1.0;
    }
    let mag = 10f64.powf(raw.log10().floor());
    let n = raw / mag;
    mag * if n <= 1.0 {
        1.0
    } else if n <= 2.0 {
        2.0
    } else if n <= 5.0 {
        5.0
    } else {
        10.0
    }
}

/// Schrittweite der Tag-Achse: kleinster „runder“ Abstand mit höchstens
/// `max_labels` Beschriftungen.
fn x_step(x_max: f64, max_labels: usize) -> f64 {
    const STEPS: [f64; 10] = [0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 7.0, 14.0, 28.0, 56.0];
    STEPS
        .into_iter()
        .find(|s| ((x_max / s).floor() as usize) < max_labels.max(2))
        .unwrap_or(STEPS[STEPS.len() - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(line: Vec<(f64, f64)>) -> Chart {
        Chart {
            x_max: 4.0,
            days: Vec::new(),
            y: YAxis {
                min_span: 1.0,
                include_zero: false,
            },
            line,
            provisional_from: None,
            band: Vec::new(),
            dots: Vec::new(),
        }
    }

    fn ramp() -> Vec<(f64, f64)> {
        (0..=40)
            .map(|i| (i as f64 / 10.0, 12.0 - i as f64 / 5.0))
            .collect()
    }

    #[test]
    fn zeichnet_linie_mit_deutschen_zahlen() {
        let svg = render(&chart(ramp()), &WEB);
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        assert_eq!(svg.matches("<polyline").count(), 1);
        assert!(svg.contains(">Tag<"));
        // y-Achse von 4 bis 12 in Zweierschritten, ohne Kommastelle
        assert!(svg.contains(">12<") && svg.contains(">4<"), "{svg}");
    }

    #[test]
    fn zu_wenige_punkte() {
        let svg = render(&chart(vec![(0.0, 1.0), (1.0, f64::NAN)]), &WEB);
        assert!(svg.contains("noch zu wenige Messungen"));
        assert!(!chart(vec![(0.0, 1.0)]).is_drawable());
        assert!(chart(ramp()).is_drawable());
    }

    #[test]
    fn vorlaeufiger_rand_gestrichelt_ohne_luecke() {
        let mut c = chart(ramp());
        c.provisional_from = Some(3.5);
        let svg = render(&c, &PDF);
        assert_eq!(svg.matches("<polyline").count(), 2);
        assert_eq!(svg.matches("stroke-dasharray").count(), 1);
        // Der Übergangspunkt steht in beiden Linien
        let polylines: Vec<&str> = svg.split("<polyline points=\"").skip(1).collect();
        let last_solid = polylines[0]
            .split('"')
            .next()
            .unwrap()
            .split(' ')
            .next_back()
            .unwrap();
        let first_dashed = polylines[1]
            .split('"')
            .next()
            .unwrap()
            .split(' ')
            .next()
            .unwrap();
        assert_eq!(last_solid, first_dashed);
    }

    #[test]
    fn mindestspanne_gegen_scheinbare_ausschlaege() {
        // Temperatur schwankt um ±0,2 °C: mit 4 °C Mindestspanne bleibt sie flach
        let mut c = chart(
            (0..40)
                .map(|i| (i as f64 / 10.0, 14.2 + 0.2 * (i as f64).sin()))
                .collect(),
        );
        c.y.min_span = 4.0;
        let svg = render(&c, &WEB);
        assert!(svg.contains(">12<") && svg.contains(">16<"), "{svg}");
    }

    #[test]
    fn null_wird_gezeigt_und_ausreisser_punkte_nicht() {
        let mut c = chart(vec![(0.0, 1.0), (1.0, 2.0), (2.0, 1.5)]);
        c.y.include_zero = true;
        c.dots = vec![(1.0, 1.8), (1.5, 40.0)];
        let svg = render(&c, &WEB);
        assert!(svg.contains(">0<"));
        assert_eq!(svg.matches("<circle").count(), 1);
    }

    #[test]
    fn ausduennen_behaelt_den_letzten_punkt() {
        let pts: Vec<_> = (0..1000).map(|i| (i as f64, 0.0)).collect();
        let t = thin(&pts, 100);
        assert!(t.len() <= 101);
        assert_eq!(t.last(), pts.last());
        assert_eq!(t[0], pts[0]);
    }

    #[test]
    fn tag_achse_bleibt_lesbar() {
        assert_eq!(x_step(1.0, 7), 0.25);
        assert_eq!(x_step(5.0, 7), 1.0);
        assert_eq!(x_step(12.0, 7), 2.0);
        assert_eq!(x_step(21.0, 7), 5.0);
        assert_eq!(x_step(12.0, 15), 1.0);
    }

    #[test]
    fn kalendertage_mit_trennlinien_und_beschriftung() {
        let mut c = chart(ramp());
        // Angestellt um 18 Uhr: Tag 1 ist 0,25 Tage lang, dann volle Tage
        c.days = vec![
            (0.0, 0.25, "1".into()),
            (0.25, 1.25, "2".into()),
            (1.25, 2.25, "3".into()),
            (2.25, 3.25, "4".into()),
        ];
        c.x_max = 3.25;
        let svg = render(&c, &WEB);
        assert_eq!(
            svg.matches(r#"y1="12.0" y2="208.5""#).count(),
            3,
            "drei Mitternachtslinien: {svg}"
        );
        for label in [">1<", ">2<", ">3<", ">4<"] {
            assert!(svg.contains(label), "{label}");
        }
        assert_eq!(label_every(4, 7), 1);
        assert_eq!(label_every(21, 7), 3);
        assert_eq!(label_every(60, 7), 14);
    }
}
