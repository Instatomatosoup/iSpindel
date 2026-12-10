//! Abstimmung des Kalman-Filters am Simulator.
//!
//! ```text
//! cargo run -p garwerk --release --example filter_abstimmung
//! ```
//!
//! Lässt ein Raster aus `measurement_sd_plato` × `rate_change_sd` über alle
//! Szenarien laufen (verschiedene Hefen, Geschwindigkeiten, Rauschen, Lücken) und
//! zeigt jeweils den **schlechtesten** Wert über alle Szenarien: gesucht sind
//! Einstellwerte, die überall brauchbar sind, nicht optimal für eine Gärung.
//!
//! Achtung: Das Rauschen des Simulators ist selbst geschätzt. Die Ergebnisse
//! zeigen, ob der Filter funktioniert und wie empfindlich er ist; die endgültigen
//! Werte kommen aus der Wassermessung mit der echten Spindel (README).

#[path = "../tests/common/szenarien.rs"]
mod szenarien;

use garwerk::config::default_processing_params;

const MEASUREMENT_SD: [f64; 6] = [0.03, 0.05, 0.1, 0.15, 0.2, 0.3];
const RATE_CHANGE_SD: [f64; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];
const CANDIDATES: [(f64, f64, f64); 5] = [
    (0.1, 1.0, 4.0),
    (0.1, 1.0, 6.0),
    (0.15, 1.0, 5.0),
    (0.2, 1.0, 4.0),
    (0.3, 2.0, 4.0),
];

fn main() {
    let scenarios = szenarien::all();
    let defaults = default_processing_params().gravity;

    println!("Szenarien mit den Standardwerten aus [filter]:");
    println!(
        "  measurement_sd_plato = {}, rate_change_sd = {}, outlier_sigma = {}, max_rejected_in_row = {}\n",
        defaults.measurement_sd_plato,
        defaults.rate_change_sd,
        defaults.outlier_sigma,
        defaults.max_rejected_in_row
    );
    println!(
        "  {:<26} {:>6} {:>9} {:>7} {:>8} {:>8} {:>8} {:>8} {:>9}",
        "Szenario",
        "Werte",
        "roh °P",
        "Filter",
        "max °P",
        "Rate",
        "verworf.",
        "Neustart",
        "Streuung"
    );
    for s in &scenarios {
        let r = szenarien::score(s, defaults);
        println!(
            "  {:<26} {:>6} {:>9.3} {:>7.3} {:>8.3} {:>8.3} {:>8} {:>8} {:>9.3}",
            s.name,
            s.samples.len(),
            r.raw_rmse,
            r.rmse,
            r.max_error,
            r.rate_rmse,
            r.rejected,
            r.restarts,
            r.residual_sd
        );
    }
    println!(
        "  (roh/Filter = mittlerer Fehler gegen die wahre Kurve, Rate in °P/Tag,\n   \
         Streuung = Messwerte um die gefilterte Kurve, Richtwert für measurement_sd_plato)\n"
    );

    // Rückwärtsglättung (für alle Diagramme)
    println!("Rückwärts geglättet (Diagramme), gleiche Kennzahlen:");
    for s in &scenarios {
        let f = szenarien::score(s, defaults);
        let r = szenarien::score_smoothed(s, defaults);
        println!(
            "  {:<26} Extrakt {:.3} (vorwärts {:.3})  max {:.3} ({:.3})  Rate {:.3} ({:.3})",
            s.name, r.rmse, f.rmse, r.max_error, f.max_error, r.rate_rmse, f.rate_rmse
        );
    }
    println!();
    println!("Nachbesserung des rechten Randes: Zwischenbericht gegen Endreport");
    println!("(größte / mittlere Änderung, Schnitt alle 6 h; Extrakt °P, Rate °P/Tag)");
    for h in [0, 3, 6, 12, 24] {
        let mut worst = ((0.0f64, 0.0f64), (0.0f64, 0.0f64));
        for s in &scenarios {
            let ((gm, ga), (rm, ra)) = szenarien::edge_revision(s, defaults, h);
            worst = (
                (worst.0.0.max(gm), worst.0.1.max(ga)),
                (worst.1.0.max(rm), worst.1.1.max(ra)),
            );
        }
        println!(
            "  {h:>2} h vor dem Schnitt: Extrakt {:.3} / {:.3}   Rate {:.2} / {:.2}",
            worst.0.0, worst.0.1, worst.1.0, worst.1.1
        );
    }
    println!();

    // Stimmt die ausgegebene Unsicherheit? Anteil der Punkte, bei denen die wahre
    // Rate innerhalb ±2σ liegt (Soll ca. 95 %)
    println!("Unsicherheit der Rate: wahre Rate innerhalb ±2σ (Soll ca. 95 %)");
    for s in &scenarios {
        let (fw, sm) = szenarien::rate_coverage(s, defaults);
        println!(
            "  {:<26} vorwärts {:5.1} %   geglättet {:5.1} %",
            s.name,
            fw * 100.0,
            sm * 100.0
        );
    }
    println!();

    // Rechenzeit: längstes Szenario (Pils 21 d, ca. 2300 Messungen), 1000-mal gefiltert
    let longest = scenarios.iter().max_by_key(|s| s.samples.len()).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..1000 {
        std::hint::black_box(szenarien::score(longest, defaults));
    }
    println!(
        "Rechenzeit „{}“ ({} Messungen): {:.1} µs pro Durchlauf (dieser Rechner)\n",
        longest.name,
        longest.samples.len(),
        start.elapsed().as_secs_f64() * 1e6 / 1000.0
    );

    // Einzelne Kandidaten im Detail: (Messrauschen, rate_change_sd, outlier_sigma)
    println!("Kandidaten je Szenario (Filter °P / max °P / Rate °P/Tag / Neustarts):");
    for (sd, q, sigma) in CANDIDATES {
        let mut params = defaults;
        params.measurement_sd_plato = sd;
        params.rate_change_sd = q;
        params.outlier_sigma = sigma;
        println!("  sd {sd}, rate_change_sd {q}, outlier_sigma {sigma}:");
        for s in &scenarios {
            let r = szenarien::score(s, params);
            println!(
                "    {:<26} {:>6.3} {:>7.3} {:>7.3} {:>4}",
                s.name, r.rmse, r.max_error, r.rate_rmse, r.restarts
            );
        }
    }
    println!();

    for (title, pick) in [
        ("Schlechtester mittlerer Fehler Extrakt (°P)", 0usize),
        ("Schlechtester größter Fehler Extrakt (°P)", 1),
        ("Schlechtester mittlerer Fehler Abbaurate (°P/Tag)", 2),
        ("Neustarts gesamt (sollte 0 sein)", 3),
    ] {
        println!("{title}:");
        print!("  {:>22}", "sd \\ rate_change_sd");
        for q in RATE_CHANGE_SD {
            print!("{q:>8}");
        }
        println!();
        for sd in MEASUREMENT_SD {
            print!("  {sd:>22}");
            for q in RATE_CHANGE_SD {
                let mut params = defaults;
                params.measurement_sd_plato = sd;
                params.rate_change_sd = q;
                let scores: Vec<_> = scenarios
                    .iter()
                    .map(|s| szenarien::score(s, params))
                    .collect();
                let value = match pick {
                    0 => scores.iter().map(|r| r.rmse).fold(0.0, f64::max),
                    1 => scores.iter().map(|r| r.max_error).fold(0.0, f64::max),
                    2 => scores.iter().map(|r| r.rate_rmse).fold(0.0, f64::max),
                    _ => scores.iter().map(|r| r.restarts as f64).sum(),
                };
                if pick == 3 {
                    print!("{value:>8.0}");
                } else {
                    print!("{value:>8.3}");
                }
            }
            println!();
        }
        println!();
    }
}
