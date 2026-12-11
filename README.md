# 🍺 Gärwerk

> Gärüberwachung für Hobbybrauer: Eine iSpindel misst im Keller, ein Einplatinenrechner sammelt und filtert die Daten, eine Weboberfläche zeigt Live-Diagramme, und am Ende der Gärung gibt es einen Report.

**Status:** 🟡 Phase 0: Projekt-Setup erledigt, digitale iSpindel in Arbeit
**Sprache:** Rust (Edition 2024)
**Lizenz:** _TBD (z. B. MIT oder Apache-2.0)_

---

## Inhalt

1. [Projektidee](#projektidee)
2. [Ziele & Lernziele](#ziele--lernziele)
3. [Schnellstart](#schnellstart)
4. [Architektur](#architektur)
5. [Komponenten](#komponenten)
6. [Hardware](#hardware)
7. [Software & Werkzeuge](#software--werkzeuge)
8. [Datenformat der iSpindel](#datenformat-der-ispindel)
9. [Netzwerk im Keller](#netzwerk-im-keller)
10. [Fachliches: Brau- und Messgrundlagen](#fachliches-brau--und-messgrundlagen)
11. [Komponente 1: Digitale iSpindel](#komponente-1-digitale-ispindel)
    - [Filter einstellen](#filter-einstellen)
12. [Roadmap](#roadmap)
13. [Entscheidungen (Decision Log)](#entscheidungen-decision-log)
14. [Offene Fragen](#offene-fragen)
15. [Lernressourcen](#lernressourcen)
16. [Projektstruktur](#projektstruktur)

---

## Projektidee

Beim Bierbrauen ist die Gärung die längste und am wenigsten sichtbare Phase. Die Hefe wandelt Zucker in Alkohol und CO₂ um. Dadurch sinkt die Dichte der Würze, und genau das will ich messen.

Die **iSpindel** ist ein schwimmender digitaler Aräometer (Bierspindel) auf ESP8266-Basis. Sie misst ihren Neigungswinkel im Bier: je dichter die Flüssigkeit, desto schräger schwimmt sie. Aus dem Winkel lässt sich die Dichte berechnen. Zusätzlich misst sie die Temperatur und die Akkuspannung.

**Problem:** Der Gärkeller hat kein WLAN.
**Lösung:** Ein Einplatinenrechner im Keller spannt ein eigenes WLAN auf, empfängt die Daten der Spindel, bereitet sie auf und stellt sie über eine Weboberfläche bereit.

## Ziele & Lernziele

**Funktionale Ziele**
- [ ] Messdaten der iSpindel empfangen und dauerhaft speichern
- [ ] Rohdaten filtern (Ausreißer, Rauschen) und abgeleitete Werte berechnen
- [ ] Live-Dashboard mit Diagrammen (Dichte, Temperatur, Gärgeschwindigkeit, Akku)
- [ ] Mehrere Sude / Spindeln parallel verwalten
- [x] Abfüllen eintragen; sachlicher Hinweis im Bericht, wenn der Extrakt vorher wirklich stabil war (keine Benachrichtigungen, keine automatische Entscheidung)
- [ ] Abschlussreport als PDF

## Schnellstart

Voraussetzung: Rust-Toolchain über [rustup](https://rustup.rs/) installiert.

Server und Simulator sind zwei getrennte Programme im selben Workspace. Sie laufen parallel, jeweils in einem eigenen Terminal:

```bash
# Terminal 1: Server (Keller-Station), übernimmt die simulierte Zeit des Simulators
# und speichert in eine eigene Test-Datenbank
cargo server --accept-sim-time --db sim.db

# Terminal 2: digitale iSpindel (einmalig eigene Konfiguration anlegen)
cp crates/spindel-sim/sim.example.toml sim.toml
cargo sim
```

**Dashboard:** Im Browser [http://localhost:8080](http://localhost:8080) öffnen (auf dem Pi später die feste Adresse aus dem QR-Code). Dort Sude anlegen und das Abfüllen eintragen, Kennzahlen und Diagramme ansehen, Gärbericht als PDF herunterladen. Die Seite holt sich jede Minute neue Werte.

**Am eigenen Handy testen:** Mac und Handy im selben WLAN. Der Server lauscht standardmäßig auf allen Adressen (`0.0.0.0:8080`). IP-Adresse des Macs herausfinden mit `ipconfig getifaddr en0`, dann auf dem Handy `http://<IP>:8080` öffnen. Klappt das nicht, sperrt das WLAN Geräte gegeneinander (Gäste-, Uni- oder Firmennetze). Dann den Mac mit dem persönlichen Hotspot des iPhones verbinden und die Adresse nehmen, die der Mac dort bekommt. Das ähnelt sogar dem späteren Keller: ein kleines Netz ohne Router dazwischen. Mit dem Simulator liegen die Messzeiten im Zeitraffer in der Zukunft, „zuletzt gesehen“ zeigt dann „gerade eben“.

### Simulationszeit senden und empfangen

Der Simulator schickt in jedem Paket automatisch `sim_time` mit: die simulierte Uhrzeit der Messung (Start + Simulationszeit, im Zeitraffer also z. B. 10 Tage in 10 Minuten). Dafür ist nichts einzustellen. Ob der Server sie verwendet, entscheidet **er**:

| Befehl | Zeitstempel der Messung | Wofür |
|---|---|---|
| `cargo server --accept-sim-time` | `sim_time` aus dem Paket (falls vorhanden, sonst Empfangszeit) | Testen mit dem Simulator im Zeitraffer |
| `cargo server` | immer die Empfangszeit; `sim_time` wird ignoriert (einmalige Warnung im Log) | Normalbetrieb mit echter Spindel |

Die echte iSpindel sendet kein `sim_time`; für sie ist es egal, ob der Schalter gesetzt ist. Die Terminal-Zeile des Servers zeigt, welcher Zeitstempel gilt:

```text
2027-01-20 15:36:00 UTC (sim_time) „Pils“ (ID 1002): 2.44 °P, …
2026-12-08 17:49:31 UTC (Empfang) „Pils“ (ID 1002): 2.44 °P, …, sim_time ignoriert
```

Zeitraffer und Startwert lassen sich beim Simulator auch ohne Änderung der Datei setzen, z. B. `cargo sim --time-lapse 86400` (ein Tag pro Sekunde). Der Server lauscht standardmäßig auf `0.0.0.0:8080`; nur lokal: `cargo server --listen 127.0.0.1:8080 --accept-sim-time`.

### Server-Konfiguration

Der Server läuft ohne Konfigurationsdatei mit Standardwerten. Für feste Einstellungen (vor allem auf dem Pi) gibt es eine TOML-Datei, Vorlage [`crates/garwerk/garwerk.example.toml`](crates/garwerk/garwerk.example.toml):

```bash
cp crates/garwerk/garwerk.example.toml garwerk.toml   # wird dann automatisch gelesen
cargo server -c /pfad/zu/garwerk.toml                 # oder ausdrücklich angeben
```

| Abschnitt / Schlüssel | Standard | Kommandozeile | Bedeutung |
|---|---|---|---|
| `[server] listen` | `0.0.0.0:8080` | `--listen` | Adresse und Port; `0.0.0.0` = aus dem WLAN erreichbar |
| `[server] accept_sim_time` | `false` | `--accept-sim-time` | `sim_time` des Simulators als Zeitstempel übernehmen |
| `[database] path` | `garwerk.db` | `--db` | SQLite-Datei |
| `[log] level` | `info` | (`RUST_LOG`) | `error` … `trace` oder Direktiven wie `info,sqlx=warn` |
| `[filter] …` | am Simulator abgestimmt | – | Einstellwerte des Kalman-Filters, siehe [Filter einstellen](#filter-einstellen) |
| `[[spindle]] id`, `gravity_unit`, `measurement_sd_plato` | – | – | nur nötig, wenn eine Spindel nicht in °P sendet oder ein eigenes Messrauschen bekommt |

- **Vorrang:** Kommandozeile > Datei > Standardwert. `RUST_LOG` hat Vorrang vor `[log] level`.
- **Welche Datei:** ohne `-c` die Datei `garwerk.toml` im aktuellen Verzeichnis, falls vorhanden; sonst Standardwerte (steht beim Start im Log). Eine mit `-c` angegebene Datei muss existieren.
- **Relative Pfade in der Datei** gelten relativ zum Verzeichnis der Datei, nicht zum Startverzeichnis (als systemd-Dienst wäre das `/`). Auf der Kommandozeile gelten sie wie üblich relativ zum Startverzeichnis.
- **Tippfehler** (unbekannte Schlüssel, falsche Werte, unbekannte Log-Stufe) brechen den Start mit Fehlermeldung ab.
- `garwerk.toml` steht in `.gitignore`, ins Repo kommt nur die Vorlage.

Beim Start prüft der Server außerdem die **Systemuhr** (siehe [Keller-Station](#keller-station)).

### Datenbank

Der Server speichert jede gültige Messung in einer SQLite-Datei, standardmäßig `garwerk.db` im aktuellen Verzeichnis, mit `--db pfad` oder `[database] path` änderbar. Die Datei wird beim ersten Start angelegt, das Schema (Migrationen in [`crates/garwerk/migrations/`](crates/garwerk/migrations/)) automatisch eingespielt. Beim Start meldet der Server, wie viele Messungen schon drin sind.

Simulator-Daten am besten in eine **eigene Datei** schreiben (`--db sim.db`), damit sie sich nicht mit echten Messungen mischen. Zum Neuanfangen die Datei einfach löschen (Server vorher beenden): `rm sim.db*`. Alle `*.db`-Dateien sind in `.gitignore`.

Reinschauen geht mit dem `sqlite3`-Kommandozeilenwerkzeug (auf macOS vorinstalliert):

```bash
sqlite3 sim.db "SELECT timestamp, spindle_name, gravity, temperature_c FROM measurements ORDER BY id DESC LIMIT 10"
```

### Sude und Auswertung

Ein **Sud** ist eine Spindel in einem Zeitraum. Alle Messungen der Spindel ab dem Start (bis zum Ende) gehören dazu. Normal geht alles über das Dashboard („Neuen Sud anlegen“, „Abgefüllt, Messung beenden“, Zeitpunkt optional, leer = jetzt). Dieselben Funktionen gibt es als JSON-API, z. B. mit `curl`:

```bash
# Sud starten (Beginn = jetzt; optional "started_at": "2026-12-10T08:00:00Z")
curl -X POST localhost:8080/api/batches -H 'content-type: application/json' \
     -d '{"spindle_id": 1001, "name": "Altbier 1", "og_plato": 11.5}'

# Alle Sude
curl localhost:8080/api/batches

# Auswertung: Zusammenfassung + alle Messpunkte (roh und gefiltert)
curl localhost:8080/api/batches/1

# Sud beenden (Ende = jetzt; optional '{"ended_at": "…"}')
curl -X POST localhost:8080/api/batches/1/end
```

- `og_plato` ist die Stammwürze per Handmessung (Refraktometer, Aräometer). Ohne sie gilt die erste Messung der Spindel als Stammwürze (ungenauer).
- Pro Spindel läuft höchstens ein Sud, Sude derselben Spindel überschneiden sich nicht.
- Die Zusammenfassung enthält: aktuellen Extrakt (gefiltert), Abbaurate in °P/Tag mit Unsicherheit, scheinbaren Vergärungsgrad, Alkohol, geglättete Temperatur, Akku, Anzahl verworfener Ausreißer und `residual_sd_plato` (zum [Filter einstellen](#filter-einstellen)).
- Jeder Punkt in `points` hat zwei Sichten: `gravity_plato`/`rate_plato_per_day` (vorwärts gefiltert, so wie damals live) und `gravity_smoothed_plato`/`rate_smoothed_plato_per_day` (rückwärts geglättet, **für Diagramme**). Am letzten Punkt sind beide gleich.
- **Mit dem Simulator:** Sud starten, bevor `cargo sim` läuft, und offen lassen. Die Messzeiten liegen im Zeitraffer in der Zukunft, „jetzt beenden“ würde sie abschneiden.

`cargo server` und `cargo sim` sind Aliase aus [`.cargo/config.toml`](.cargo/config.toml) für `cargo run -p garwerk` bzw. `cargo run -p spindel-sim`. Argumente hinter dem Befehl werden an das Programm durchgereicht, z. B. `cargo sim --help` oder `cargo sim -c andere.toml --time-lapse 60 --seed 7`.

Weitere nützliche Befehle:

```bash
cargo build --workspace          # alles bauen
cargo test --workspace           # alle Tests
cargo clippy --workspace         # Linter
cargo fmt --all                  # formatieren
RUST_LOG=debug cargo server      # ausführlicheres Logging
```

## Architektur

```mermaid
flowchart LR
    subgraph Keller["🏚️ Gärkeller: eigenes WLAN des Pi, ohne Internet"]
        S1["iSpindel<br/>(ESP8266)"]
        S2["spindel-sim<br/>(digitale iSpindel, Phase 0)"]
        subgraph Pi["Einplatinenrechner (Raspberry Pi)"]
            AP["WLAN Access Point<br/>2,4 GHz"]
            ING["ingest<br/>HTTP-Endpunkt (axum)"]
            DB[("SQLite<br/>Rohmessungen (sqlx)")]
            PROC["processing<br/>Kalman · Rückwärtsglättung<br/>(bei jeder Abfrage)"]
            WEB["web<br/>Dashboard (maud, SVG-Diagramme)"]
            REP["report<br/>PDF (Typst)"]
        end
        B["📱 Handy im Pi-WLAN"]
    end

    S1 -- "WLAN · HTTP POST JSON" --> AP --> ING
    S2 -. "localhost · HTTP POST JSON" .-> ING
    ING --> DB --> PROC
    PROC --> WEB
    PROC --> REP
    WEB -- "HTTP" --> B
    REP -- "PDF-Download" --> B
```

> Phase 0 läuft komplett auf dem MacBook: Die digitale iSpindel schickt ihre Daten an `localhost`, genau so, wie es später die echte Spindel über das Keller-WLAN tut. Das Hauptprogramm merkt keinen Unterschied.

Alles, was Simulator und Server identisch rechnen müssen (Payload-Format, Einheiten, Kalibrierpolynom), liegt in der gemeinsamen Library `garwerk-core`. So können beide Seiten nicht auseinanderlaufen.

## Komponenten

| Komponente | Crate / Modul | Aufgabe | Technik | Status |
|---|---|---|---|---|
| Gemeinsame Logik | `garwerk-core` (lib) | iSpindel-Payload, Einheiten (°P/SG), Kalibrierpolynom | Rust, serde | 🟢 Einheiten, Payload, Kalibrierung fertig |
| Digitale iSpindel | `spindel-sim` (lib + bin) | Simuliert eine Gärung und sendet Messwerte | tokio, reqwest, rand | 🟢 fertig (Phase 0) |
| Ingest | `garwerk::ingest` (lib + bin) | Messwerte per HTTP empfangen, validieren, Zeitstempel setzen | axum, tokio | 🟢 Empfang, Zeitstempel, Speichern |
| Verarbeitung | `garwerk::processing` | Kalman-Filter, Ausreißer, abgeleitete Werte | Rust | 🟢 fertig (Gärende wird nicht erkannt, nur der Hinweis „vor dem Abfüllen stabil“ in `display.rs`) |
| Speicher | `garwerk::storage` | Messreihen und Sude speichern | sqlx + SQLite | 🟢 Rohmessungen und Sude |
| Web | `garwerk::web` | Dashboard fürs Handy (Sude anlegen/beenden, Kennzahlen, Diagramme), JSON-API | axum, maud, eigene SVG-Diagramme (`garwerk::charts`) | 🟢 Dashboard mit Rückblick auf Tag n, JSON-API |
| Report | `garwerk::report` | Gärbericht als PDF (Zwischen- und Endbericht) | Typst als Bibliothek | 🟢 eine Seite A4 |
| Deployment | – | Pi einrichten, Binary cross-compilen und ausrollen | _offen_ | ⚪ offen |

## Hardware

### iSpindel (später, Selbstbau oder Kauf)
| Teil | Zweck | Notiz |
|---|---|---|
| Wemos D1 mini (ESP8266) | Mikrocontroller + WLAN | |
| GY-521 (MPU-6050) | Beschleunigungssensor / Gyroskop, misst den Neigungswinkel | |
| DS18B20 | Temperatursensor | |
| 18650-Akku + Lademodul | Stromversorgung | |
| PETling (Röhrchen) | Schwimmkörper / Gehäuse | |
| _…_ | | |

### Gäranlage
| Teil | Zweck | Notiz |
|---|---|---|
| Gärtank | 190 L Sud | doppelwandiger Edelstahl-Milchtank, gedämmt |
| Eintauchkühler | hält die Gärtemperatur (Kühlen) | Milchkühlung Alfa-Laval Typ MK 403 L mit Aggregat; Kühlleistung: _TBD_ (Typenschild) |
| Heizdecke | unter dem Tank (Heizen), heizt durch die Dämmung | Leistung: unbekannt |
| Temperaturregler (Hobby-Niveau) | schaltet Kühler und Heizdecke | Modell, Schaltdifferenz und Fühlergenauigkeit: _TBD_ |

Gärtemperaturen: untergärig 14 °C, obergärig 21 °C (Solltemperatur; die Abfülltemperatur kann abweichen).
Aufstellort: abgeschlossene Garage im Erdgeschoss, als Feierraum ausgebaut und halbwegs gedämmt, im Schnitt ca. 18 °C.

### Keller-Station
| Teil | Zweck | Notiz |
|---|---|---|
| Raspberry Pi (Modell TBD: Zero 2 W / 4 / 5) oder Orange Pi | Server + Access Point | Raspberry Pi OS bzw. Armbian, Rust-Binary per Cross-Compile |
| microSD-Karte | Speicher | |
| Netzteil | | |
| **RTC-Modul DS3231** (I²C) + Knopfzelle | Uhrzeit ohne Internet | **nötig**, siehe unten; entfällt beim Raspberry Pi 5 (Uhr eingebaut, nur Pufferbatterie nötig) |

**Warum ein RTC-Modul:** Raspberry Pi (außer Pi 5) und die meisten Orange Pi haben keine batteriegepufferte Uhr. Mit Internet stellt das System die Uhr per NTP; im Keller ist der Pi aber sein eigener Access Point, ohne Internet. Nach jedem Stromausfall oder Neustart stimmt die Uhr dann nicht, und weil die iSpindel keinen Zeitstempel sendet, wären **alle Empfangszeiten falsch**: Diagramme, Gärdauer und Report kaputt.

- **DS3231-Modul** (ein paar Euro): an die I²C-Pins (3,3 V, GND, SDA, SCL). Unter Raspberry Pi OS in `/boot/firmware/config.txt` `dtoverlay=i2c-rtc,ds3231` eintragen, dann liest das System die Zeit beim Booten aus dem Modul. Einmal mit Internet die Uhr stellen, danach hält die Knopfzelle sie. Bei Orange Pi/Armbian hängt die Einrichtung vom Board ab (_noch zu prüfen_).
- **Achtung, Knopfzelle:** Viele günstige DS3231-Module (Platine „ZS-042“) haben eine Ladeschaltung für **wiederaufladbare** LIR2032. Mit einer normalen CR2032 dort entweder die Ladeschaltung (Widerstand/Diode) entfernen oder eine LIR2032 einsetzen. Vor dem Kauf prüfen.
- **Raspberry Pi 5:** hat die Uhr eingebaut; für den Betrieb ohne Strom fehlt nur die Pufferbatterie am Anschluss „BAT“ (offizielle „RTC Battery“).
- **Software-Seite:** Der Server warnt beim Start und beim Empfang, wenn die Systemuhr **vor dem Build-Zeitpunkt** des Programms steht; die Uhr ist dann sicher falsch (Messungen werden trotzdem gespeichert). Eine Uhr, die nur „etwas“ falsch geht, erkennt er nicht: Raspberry Pi OS stellt beim Booten ohne RTC die zuletzt gespeicherte Zeit wieder her (`fake-hwclock`), die liegt meist nach dem Build-Zeitpunkt. Darum ersetzt die Warnung das RTC-Modul nicht.

## Software & Werkzeuge

### Rust-Crates

Alle Versionen werden zentral in `[workspace.dependencies]` im Wurzel-[`Cargo.toml`](Cargo.toml) gepflegt.

| Crate | Wofür | Genutzt in |
|---|---|---|
| `tokio` | Async-Runtime (ein Task pro simulierter Spindel, Server) | sim, server |
| `axum` | HTTP-Server / Routing | server |
| `sqlx` (SQLite, gebündelt) | Datenbankzugriff und Migrationen | server |
| `chrono` | Zeitstempel (die Spindel sendet keinen, der Server setzt ihn) | server |
| `reqwest` (nur HTTP, ohne TLS) | HTTP-Client, sendet das iSpindel-JSON | sim |
| `serde`, `serde_json` | (De-)Serialisierung des Payloads | alle |
| `toml` | Konfigurationsdateien | sim, server |
| `clap` | Kommandozeilen-Argumente | sim, server |
| `humantime` | Dauern wie `10d` oder `15m` in Config und CLI | sim |
| `rand`, `rand_distr` | Messrauschen, Ausreißer | sim |
| `thiserror` | Fehlertypen in Libraries | core, server |
| `anyhow` | Fehlerbehandlung in den Binaries | sim, server |
| `tracing`, `tracing-subscriber` | Logging | sim, server |
| `maud` | HTML des Dashboards, direkt in Rust geschrieben (Escaping automatisch) | server |
| `typst`, `typst-pdf`, `typst-layout`, `typst-as-lib` | Gärbericht als PDF, ohne Browser und ohne Installation | server |
| `typst-assets` (Schriften) | im Programm eingebettete Schriften für den Bericht (der Pi hat kein Internet) | server |

> Solange ein Crate noch nicht im Code verwendet wird, meldet Cargo `unused dependency`. Diese Warnungen verschwinden, sobald die Module implementiert sind.

### Werkzeuge
- `rustup`, `cargo`, `clippy`, `rustfmt`
- _später:_ Cross-Compile für den Pi (z. B. `cross` oder `cargo-zigbuild`, noch offen)

## Datenformat der iSpindel

Die iSpindel kann per HTTP ein JSON-Objekt an einen frei konfigurierbaren Server schicken. Ein typischer Payload:

```json
{
  "name": "iSpindel001",
  "ID": 1234567,
  "angle": 54.3,
  "temperature": 19.8,
  "battery": 4.05,
  "gravity": 11.2,
  "RSSI": -62
}
```

| Feld | Bedeutung |
|---|---|
| `angle` | Neigungswinkel in Grad, der eigentliche Messwert |
| `gravity` | von der Spindel per Kalibrierpolynom berechnete Dichte (°P oder SG, je nach Einstellung) |
| `temperature` | Temperatur der Würze |
| `battery` | Akkuspannung in Volt |
| `interval` | Sendeintervall in Sekunden (dazwischen Deep Sleep) |
| `RSSI` | WLAN-Signalstärke |

> ⚠️ Die echte Spindel sendet **keinen Zeitstempel**, den setzt der Empfänger. Nur der Simulator schickt zusätzlich `sim_time` (siehe Decision Log).

Endpunkt im Server: `POST /api/ispindel`, Port 8080. In der echten iSpindel als HTTP-Ziel eintragen: Server = IP des Pi, Port 8080, Pfad `/api/ispindel`.

## Netzwerk im Keller

- Die iSpindel kann **kein** echtes Ad-hoc-Netz (IBSS). Sie ist ein normaler WLAN-Client.
- Deshalb wird der Pi zum **Access Point**, unter Raspberry Pi OS z. B. mit `hostapd` + `dnsmasq` oder über NetworkManager.
- Die Spindel wird im Konfigurationsmodus auf dieses WLAN und die Server-Adresse des Pi eingestellt.
- **Insel-Betrieb (entschieden):** Das WLAN des Pi ist ein eigener, abgeschotteter Kosmos, ohne Verbindung zum Hausnetz, zum Router oder ins Internet. Dashboard und PDF gibt es nur in der Nähe des Pi: Handy mit dem Pi-WLAN verbinden, Seite öffnen, PDF herunterladen. Kein Fernzugriff, daher auch keine Anmeldung.
- **2,4 GHz:** Die iSpindel (ESP8266) kann nur 2,4 GHz, der Access Point muss dort funken.
- **Ohne Fummelei für die Nutzer:**
  - Feste Adresse des Pi im eigenen Netz und Server auf **Port 80**, damit die Adresse ohne `:8080` auskommt.
  - **Zwei QR-Codes** zum Ausdrucken und an den Pi kleben: einer für das WLAN (Name + Passwort, Handy verbindet sich per Scan), einer für die Adresse der Seite. Danach „Zum Home-Bildschirm“, dann sieht es aus wie eine App.
  - Der Pi braucht kein Internet; alles für die Seite (CSS, Schriften, Diagramme) steckt im Programm.
  - _Auf echten Handys prüfen:_ Ein WLAN ohne Internet melden iPhone und Android als „Kein Internet“; Android fragt evtl., ob es verbunden bleiben soll, oder nutzt nebenbei mobile Daten. Die feste IP-Adresse des Pi sollte trotzdem erreichbar sein, ein Name wie `garwerk.local` auf manchen Android-Handys nicht. Darum steht im QR-Code die IP-Adresse.
  - Kein „Captive Portal“ (Seite, die sich beim Verbinden von selbst öffnet): verlockend, aber das Mini-Fenster, das iPhones dafür öffnen, kann nach meinem Kenntnisstand keine Dateien herunterladen, also kein PDF. _Prüfen, falls wir es doch wollen._
- _TODO: SSID, IP-Bereich, Passwort-Verwaltung und Einrichtung (NetworkManager-Hotspot oder hostapd + dnsmasq) festlegen, sobald der Pi da ist._

## Fachliches: Brau- und Messgrundlagen

_Wird beim Lernen ergänzt._

- **Stammwürze (°Plato):** Massenanteil gelöster Stoffe in der Würze
- **Spezifisches Gewicht (SG):** Dichte relativ zu Wasser, z. B. 1.048
- **Umrechnung (Näherung):** `SG = 1 + P / (258.6 − (P / 258.2) · 227.1)` und `P = −616.868 + 1111.14·SG − 630.272·SG² + 135.997·SG³`. Faustregel: 1 °P ≈ 4 SG-Punkte (12 °P ≈ 1.048)
- **Interne Einheit im Projekt:** °P (siehe Decision Log)
- **Original Gravity / Final Gravity (OG/FG):** Dichte vor bzw. nach der Gärung
- **Scheinbarer Vergärungsgrad:** `(OG − FG) / OG`, in °P gerechnet
- **Alkohol (Näherung):** `ABV ≈ (OG − FG) × 131,25`, in SG gerechnet
- **Gärphasen:** Anlauf (lag), stürmische Gärung, Nachgärung
- **Gärende:** Dichte bleibt über mehrere Tage stabil. Wird nicht automatisch entschieden (die Brauer füllen nach Erfahrung ab, meist vor dem Gärende). Nur beim abgefüllten Sud steht ein Hinweis im Bericht, wenn der geglättete Extrakt vor dem Abfüllen mindestens 48 h um höchstens 0,2 °P (≈ 0,001 SG) schwankte, ohne Lücke über 6 h.
- **Kalibrierung:** Polynom Winkel → Dichte, bestimmt über Messreihen mit Zuckerlösungen bekannter Dichte. Die Spindel rechnet damit selbst und sendet `gravity`; der Server übernimmt diesen Wert (siehe Decision Log)
- **Messrauschen:** Bei starker Gärung rauscht die Spindel deutlich mehr als in Ruhe, weil CO₂-Bläschen sie bewegen. Das ist für die Filtereinstellung wichtig, siehe [Filter einstellen](#filter-einstellen)

## Komponente 1: Digitale iSpindel

**Warum zuerst?** Damit kann ich das ganze System entwickeln und testen, bevor Hardware gekauft ist. Außerdem muss ich nicht zwei Wochen auf eine echte Gärung warten.

### Anforderungen

- [ ] Verhält sich nach außen **wie eine echte iSpindel**: gleiches JSON, HTTP POST, konfigurierbare Ziel-URL
- [x] **Realistische Gärkurve**: Anlaufphase, starker Abfall, Abflachen gegen FG (modifizierte Gompertz-Funktion)
- [x] Physikalisch plausibel: Dichte wird über das Kalibrierpolynom in einen **Winkel** zurückgerechnet und gesendet
- [x] **Temperatur**: Sudtemperatur aus Gärungswärme, Raum, Eintauchkühler und Heizdecke
- [x] **Messrauschen**: stärker bei hoher Aktivität (CO₂-Bläschen bewegen die Spindel)
- [x] **Ausreißer**: gelegentliche Fehlmessungen (Spindel angestoßen)
- [x] **Akku** entlädt sich langsam, RSSI schwankt
- [x] **Zeitraffer**: Eine Gärung von 10 Tagen soll in Minuten durchlaufen können
- [x] **Mehrere Spindeln** gleichzeitig (ein tokio-Task pro Spindel)
- [x] Konfigurierbar: Name, OG, FG, Dauer, Hefetyp, Tank, Regler, Intervall, Zeitraffer, Rauschstärke, Kalibrierung (siehe [`sim.example.toml`](crates/spindel-sim/sim.example.toml))
- [ ] Optional: Szenarien wie „Gärung bleibt hängen“ oder „Akku leer“ für Tests

### Aufbau

| Baustein | Datei | Rust-Konzept |
|---|---|---|
| Payload, Einheiten, Kalibrierung | `garwerk-core/src/{payload,units,calibration}.rs` | serde-Structs, Newtypes, reine Funktionen |
| Gärmodell | `spindel-sim/src/model/fermentation.rs` | reine Funktionen (Gompertz), gut testbar |
| Sudtemperatur | `spindel-sim/src/model/temperature.rs` | Zustand (Temperatur, Regler) + `step`-Funktion |
| Rauschen, Ausreißer, Akku, RSSI | `spindel-sim/src/model/noise.rs` | `rand` / `rand_distr` |
| Zeitraffer | `spindel-sim/src/clock.rs` | Abbildung Simulationszeit ↔ echte Zeit, `tokio::time` (in Tests angehalten) |
| Eine Spindel | `spindel-sim/src/spindle.rs` | reine Messfunktion + tokio-Task, wartet über `SimClock::sleep_until` |
| Mehrere Spindeln | `spindel-sim/src/main.rs` | ein Task pro Spindel, Beenden mit Ctrl-C |
| Versand | `spindel-sim/src/sender.rs` | `reqwest` (async HTTP POST, 10 s Zeitlimit) |
| Konfiguration | `spindel-sim/src/config.rs` | TOML-Datei + `clap`-Overrides |
| Tests | jeweils `#[cfg(test)]` und Doctests | `cargo test` |

### Notizen

**Gärkurve** (`model/fermentation.rs`): modifizierte Gompertz-Funktion nach Zwietering et al. (1990), `y(t) = A · exp(−exp(μm·e/A · (λ − t) + 1))`. Sie ist so normiert, dass sie bei t = 0 exakt bei OG startet und sich FG asymptotisch nähert. Parameter: OG, FG, `lag` = λ (Schnittpunkt der Wendetangente mit der Startlinie) und `duration` (bis ca. 95 % vergoren). Der Wendepunkt (stärkste Gärung) liegt bei ca. 37 % Vergärung, danach folgt ein langer Auslauf. Daraus folgen die Abbaurate in °P/Tag und die normierte Gäraktivität (0–1). Die Aktivität treibt später Temperaturanstieg und Rauschen. Das Modell bekommt nur die Simulationszeit seit dem Anstellen und kennt keine echte Uhr.

**Sudtemperatur** (`model/temperature.rs`): simuliert wird die Temperatur im Sud, also das, was die Spindel misst. Wärmebilanz `C · dT/dt = P_gärung − (C/τ)·(T − T_raum) − P_kühlen·kühlt + P_heizen·heizt`. Die Gärungswärme ist proportional zur Abbaurate (°P/Tag) und zum Volumen, bei 190 L im Gärpeak ca. 17 W. Der Regler arbeitet wie die üblichen Hobby-Regler (STC-1000, Inkbird): Kühlen ab Soll + d, Heizen ab Soll − d, beides aus beim Erreichen des Sollwerts, nie direkt Kühlen ↔ Heizen; optional mit Fühler-Offset. Kühl- oder Heizleistung 0 bedeutet: Gerät nicht vorhanden. Sollwert standardmäßig nach Hefetyp (untergärig 14 °C, obergärig 21 °C), die Abfülltemperatur ist separat einstellbar. Gerechnet wird in internen Teilschritten von höchstens 60 s mit exakter Exponential-Lösung, stabil im Zeitraffer. **Schätzwerte, noch nicht gemessen:** Kühlleistung (400 W), effektive Heizleistung im Sud (30 W: die Decke heizt durch die Dämmung, ein Großteil geht in Boden und Raum), Schaltdifferenz (0,5 K), passive Zeitkonstante des gedämmten Tanks (96 h; Schaumdämmung ergibt grob 2–3 W/K Wärmeverlust, Deckel und Kühlerdurchführung eingerechnet), Gärungswärme (ca. 590 kJ je kg wirklich vergorenem Extrakt, Quelle noch zu prüfen). Raumtemperatur 18 °C ist ein grober Mittelwert.

Kurven ansehen: `cargo run -p spindel-sim --example kurve > kurve.csv` (untergärig) bzw. `cargo run -p spindel-sim --example kurve -- --obergaerig > kurve_og.csv`. Die CSV enthält Extrakt, Rate, Aktivität, Fortschritt, Sudtemperatur geregelt und ungeregelt, Kühlen/Heizen an/aus und Gärungswärme in W. Auf stderr steht eine Zusammenfassung (Gärpeak, ungeregelter Peak, Regelbereich, Laufzeiten von Kühler und Heizdecke). Dazu die Spalten der digitalen Spindel: wahrer und gemessener Winkel, gemessener Extrakt und gemessene Temperatur, Akku und RSSI. Profil, Rauschstärke (`NOISE_SCALE`, 0 = aus) und Startwert des Zufalls über die Konstanten in `examples/kurve.rs` anpassen.

**Payload** (`garwerk-core/src/payload.rs`): Felder und Reihenfolge wie die Original-Firmware (`name`, `ID`, `token` nur wenn gesetzt, `angle`, `temperature`, `temp_units`, `battery`, `gravity`, `interval`, `RSSI`). Beim Einlesen wird auch GravityMon akzeptiert (`rssi` klein, ID als Hex-Text, Zusatzfelder werden ignoriert). `gravity` ist das Ergebnis der Kalibrierformel in der Spindel, die Einheit steht nicht im Paket. Bei uns ist die Formel auf °P kalibriert.

**Kalibrierung** (`garwerk-core/src/calibration.rs`): Polynom `°P = c0 + c1·tilt + c2·tilt² + …` in einem gültigen Winkelbereich, in dem es streng steigen muss (wird geprüft). Die Umkehrung °P → Winkel rechnet eine Bisektion. Die Beispielformel `-0.00031·tilt² + 0.557·tilt − 14.054` stammt aus dem Eingabehinweis im Konfigurationsportal der iSpindel, sie ist **keine echte Kalibrierung** (ca. 26° in Wasser, ca. 49° bei 12 °P).

**Rauschen** (`model/noise.rs`): gerauscht wird der Winkel, nicht der Extrakt, genau wie in der echten Spindel: °P → Winkel → Rauschen → Kalibrierung → °P. Winkel: Normalverteilung, 0,1° in Ruhe plus bis zu 0,4° bei voller Gäraktivität (CO₂-Bläschen), 1 % Ausreißer zwischen 1,5° und 3°. Temperatur: kleines Rauschen und optionaler fester Fühlerfehler, gerundet auf die DS18B20-Auflösung von 0,0625 °C (Datenblatt). Akku: 4,1 V, sinkt 0,02 V pro Tag. RSSI: −70 ± 2 dBm. Alles außer der DS18B20-Auflösung sind **Schätzwerte**. `scale` (Konfiguration `noise`) skaliert alle Streuungen; ein fester Startwert (`seed`) macht die Folge reproduzierbar.

**Konfiguration** (`config.rs`, Vorlage `sim.example.toml`): je Spindel ein `[[spindle]]` mit Name, ID, Intervall und den Unterabschnitten `fermentation` (Hefetyp, OG, FG, Anlaufphase, Dauer bis 95 %), `tank`, `controller` (fehlt = ungeregelt) und `sensor` (Rauschen, Kalibrierung, Fühlerfehler, Akku, RSSI). Fehlende Abschnitte nehmen die Werte der eigenen Anlage. Die Kommandozeile überschreibt Ziel-URL, Zeitraffer und Seed. Gärtemperaturen außerhalb des typischen Bereichs des Hefetyps (obergärig 18–22 °C, untergärig 4–14 °C) sind erlaubt, erzeugen aber eine Warnung.

**Bierstile in der Simulation**: obergärig gärt schnell und warm (4 Tage bis 2 Wochen, Hefe steigt auf; z. B. Altbier, Kölsch, Weizen), untergärig kühl und langsamer (2–6 Wochen inkl. Nachgärung, Hefe sinkt ab; z. B. Pils, Helles, Märzen, Bock). Simuliert wird nur der Extraktabbau der Hauptgärung. Beispielspindeln: **Altbier** 11,5 → 2,8 °P, 12 h Anlauf, 95 % nach 5 Tagen, 21 °C; **Pils** 12,5 → 2,3 °P, 1 Tag Anlauf, 95 % nach 10 Tagen, 14 °C. FG und Dauern sind typische Werte, keine Messungen aus eigenen Suden.

**Zeitraffer** (`clock.rs`): Simulationszeit = echte Zeit seit Start · `time_lapse`. Bei ×1440 dauert ein simulierter Tag eine echte Minute, das 15-min-Intervall also 0,625 s, eine 10-Tage-Gärung 10 min. Gewartet wird auf **absolute** Zeitpunkte, Verzögerungen (langsamer Server) summieren sich nicht auf. Zusätzlich liefert die Uhr eine **simulierte Uhrzeit** (Start + Simulationszeit), weil die iSpindel selbst keinen Zeitstempel sendet und der Server sonst im Zeitraffer die Empfangszeit sähe. Tests laufen mit angehaltener tokio-Zeit (`test-util`), ohne echt zu warten.

**Spindel und Versand** (`spindle.rs`, `sender.rs`): jede Spindel läuft als eigener tokio-Task: auf den nächsten Messzeitpunkt warten, messen, als JSON per HTTP POST senden. Die Messung selbst (`DigitalSpindle::measure`) ist eine reine Funktion ohne Uhr und Netz. Die Sudtemperatur wird zwischen zwei Messungen in Schritten von höchstens 15 min weitergerechnet, unabhängig vom Messintervall. Jedes Paket trägt `sim_time`. Schlägt das Senden fehl (Server aus, Fehlerantwort, 10 s Zeitlimit), ist die Messung verloren wie bei der echten Spindel; gewarnt wird nur beim Wechsel erreichbar ↔ nicht erreichbar. Einmal pro simuliertem Tag loggt jede Spindel ihren Stand. Optional hört eine Spindel nach `stop_after` (Simulationszeit) auf, sonst läuft sie bis Ctrl-C. Ende-zu-Ende-Test: `tests/ende_zu_ende.rs` mit kleinem axum-Testserver.

**Server-Empfang** (`garwerk/src/ingest/`): axum-Endpunkt `POST /api/ispindel`, lauscht standardmäßig auf `0.0.0.0:8080` (alle Netzwerkschnittstellen, nötig für die echte Spindel im WLAN; `cargo server --listen 127.0.0.1:8080` nur lokal). Aus jedem Paket wird eine Messung mit Zeitstempel: Empfangszeit, oder mit `--accept-sim-time` das `sim_time` des Simulators (siehe [Schnellstart](#simulationszeit-senden-und-empfangen)); das Paket selbst bleibt unverändert. Der Body wird unabhängig vom `Content-Type` als JSON gelesen, damit ein fehlender oder falscher Header keine Messung kostet. Gültige Pakete werden gespeichert, dann `200` und eine Zeile im Terminal (mit der neuen Datenbank-ID); ungültige: `400` mit Fehlertext, im Log eine Warnung mit den ersten 200 Zeichen, nichts gespeichert. Schlägt das Speichern fehl: `500` und ein Fehler im Log; die Spindel bekommt also nie `200` für eine verlorene Messung. Ende-zu-Ende-Test: `garwerk/tests/simulator_an_server.rs` (echter Simulator-Versand gegen den Router, prüft danach die Datenbank).

**Speicherung** (`garwerk/src/storage/`, `garwerk/migrations/`): eine Tabelle `measurements`, eine Zeile pro Paket, **Rohdaten** wie gesendet: Zeitstempel und dessen Quelle (`received`/`sim_time`), Spindel-ID (als Text, wegen GravityMon-Hex-IDs) und Name, Winkel, Temperatur in °C, `gravity`, Akku, RSSI, Intervall und das **Original-JSON**. Kein Filter, nichts verworfen: Ausreißer behandelt erst die Verarbeitung (Phase 2), und mit dem Original-JSON lässt sich später alles neu berechnen (z. B. mit korrigierter Kalibrierung). Zeitstempel als UTC-Text fester Breite (`2026-12-08T17:32:11.000Z`), damit sortierbar und mit `sqlite3` lesbar; Index auf (Spindel, Zeit). Ein Sud wird später nur Spindel + Zeitraum sein, die Messtabelle braucht dafür keinen Verweis. SQLite läuft im WAL-Modus (Lesen fürs Dashboard blockiert das Schreiben nicht). Abfragen ohne `query!`-Makros, getestet gegen eine In-Memory-Datenbank.

**Server-Konfiguration** (`garwerk/src/config.rs`, `garwerk/garwerk.example.toml`): Abschnitte `[server]`, `[database]`, `[log]`, siehe [Schnellstart](#server-konfiguration). Spindeln mit Kalibrierpolynom kommen in Phase 2 dazu, wenn der Server `gravity` aus dem Winkel neu berechnet. Farbcodes im Log nur, wenn ein Terminal angeschlossen ist (sonst landen sie als Steuerzeichen im systemd-Journal).

**Sude** (`garwerk/src/storage/batches.rs`, Migration `0002_batches.sql`): Tabelle `batches` mit Spindel, Name, Beginn, Ende (leer = läuft) und optionaler Stammwürze per Handmessung. Höchstens ein laufender Sud pro Spindel (eindeutiger Teilindex), keine Überschneidungen. Die Messtabelle bleibt unverändert, die Zuordnung läuft über Spindel + Zeitraum. API: `garwerk/src/web/mod.rs`.

**Verarbeitung** (`garwerk/src/processing/`): pro Abfrage aus den Rohdaten gerechnet, nichts gespeichert.
- `gravity` aus dem Paket, mit `gravity_unit` der Spindel in °P umgerechnet (keine eigene Kalibrierung im Server).
- **Kalman-Filter** (`kalman.rs`): Zustand [Extrakt, Änderungsrate], Modell „konstante Geschwindigkeit“, Prozessrauschen auf der Rate. Rechnet mit dem tatsächlichen Zeitabstand, Lücken und unregelmäßige Intervalle sind kein Sonderfall (nach einer Lücke ist der Filter unsicherer). Liefert geglätteten Extrakt, dessen Unsicherheit und die Abbaurate in °P/Tag.
- **Ausreißer:** Messung weiter als `outlier_sigma` Standardabweichungen von der Vorhersage entfernt → verworfen. Nach `max_rejected_in_row` Ausreißern in Folge Neustart bei der aktuellen Messung (echte Änderung).
- **Rückwärtsglättung (RTS)** (`kalman::filter_and_smooth`): nach dem Vorwärtslauf ein Durchlauf rückwärts; jeder vergangene Punkt nutzt auch die späteren Messungen. Ergebnis: ruhige Kurve **ohne Verzögerung**, für **alle Diagramme** (live, Zwischenberichte, Endreport), damit Zwischen- und Endbericht gleich aussehen. Am Simulator gegenüber vorwärts: Extrakt-Fehler halbiert (0,02–0,05 °P), Rate-Fehler 0,09–0,17 °P/Tag statt 0,20–0,58. Über einen Neustart hinweg wird nicht geglättet.
- **Rechter Rand ist vorläufig:** Am letzten Punkt gibt es keine späteren Messungen, dort ist die geglättete Kurve gleich dem Live-Wert und wird mit neuen Messungen nachgebessert. Gemessen (Zwischenbericht gegen Endreport, schlechtester Fall über alle Szenarien): Rate am letzten Punkt bis 1,5 °P/Tag (im Mittel 0,27), 6 h davor bis 0,4, **12 h davor höchstens 0,08 °P/Tag**, Extrakt dort 0,02 °P. Daher: die letzten ca. 12 h im Diagramm als vorläufig kennzeichnen und die Rate mit Unsicherheit anzeigen (`rate_sd_plato_per_day`; am Simulator liegt die wahre Rate in 87–100 % der Punkte innerhalb ±2σ, also eher vorsichtig).
- **Zwischenstand jederzeit:** Ein laufender Sud hat kein Ende; ausgewertet wird bis zur letzten Messung. Die **Vorwärts-Werte** (Zahlen „jetzt“, Stand an Tag n) ändern sich nachträglich nicht: Was man an Tag 1 abfragt, steht später genauso in der Gesamtauswertung. Ein Zwischenbericht an Tag n ist die Auswertung aller Messungen bis Tag n; seine geglättete Kurve endet beim Live-Wert. Kein Wert hängt vom Sudende oder von der Gesamtdauer ab; dass die Daten aufhören, heißt nicht, dass der Sud fertig ist. Abgesichert durch Tests in `processing/mod.rs` und `tests/filter_gegen_simulator.rs`.
- **Temperatur:** exponentielle Glättung mit Zeitkonstante (DS18B20 ist genau, braucht keinen Kalman).
- **Abgeleitet:** scheinbarer Vergärungsgrad und Alkohol aus Stammwürze (Handmessung oder erste Messung) und gefiltertem Extrakt; Formeln aus `garwerk-core`.
- **Alle Einstellwerte** kommen aus `[filter]` der Server-Konfiguration, im Filtercode steht keiner.
- **Abstimmung am Simulator:** `cargo run -p garwerk --release --example filter_abstimmung` lässt ein Raster der Einstellwerte über 6 Szenarien laufen (Altbier, Pils, schnell, langsam, doppeltes Rauschen, Lücken) und zeigt den schlechtesten Wert über alle. Ergebnis mit den Standardwerten: mittlerer Fehler 0,05 °P statt 0,18–0,23 °P roh (doppeltes Rauschen: 0,09 statt 0,37), keine Neustarts. Der Test `garwerk/tests/filter_gegen_simulator.rs` sichert das ab; `simulator_an_server.rs` prüft die ganze Kette Simulator → HTTP → Datenbank → Sud → Filter.

#### Filter einstellen

Die Standardwerte in `[filter]` sind am Simulator abgestimmt, dessen Rauschen **selbst geschätzt** ist. Sie sind robust gewählt (funktionieren in allen Szenarien), aber nicht auf die echte Spindel abgestimmt. Weil gefilterte Werte nicht gespeichert werden, gelten geänderte Werte sofort auch für alle alten Sude.

Was die Abstimmung gezeigt hat:
- **`measurement_sd_plato` ist der wichtigste Wert.** Er muss zum Rauschen **während der Hauptgärung** passen, nicht zum Rauschen in Ruhe. Im Simulator rauscht die Spindel in Ruhe mit ca. 0,05 °P, bei voller Gärung mit ca. 0,26 °P; am besten funktioniert 0,2.
- **Zu klein ist viel schlimmer als zu groß.** Zu klein: die Ausreißer-Erkennung verwirft bei starker Gärung echte Messungen, der Filter verliert den Anschluss (Neustarts, Abbaurate um mehrere °P/Tag falsch). Zu groß (1,5-fach): nur etwas glatter und träger.
- `rate_change_sd` ist unkritischer (0,5–2 sind ähnlich gut).

> **TODO, sobald die echte Spindel da ist: Datenerhebung im Wasser, um die Filtereinstellungen an die genutzte Spindel anzupassen.**
> 1. Spindel mindestens einen Tag in Wasser (oder ausgegorenes Bier) bei konstanter Temperatur, im normalen Messintervall. Daraus: Ruherauschen der Spindel (Streuung von Winkel und `gravity`), Nullpunkt (Wasser = 0 °P?), Ausreißer ohne Gärung.
> 2. **Achtung:** Das Ruherauschen ist nur die **Untergrenze**. Nicht direkt als `measurement_sd_plato` eintragen, sonst ist der Wert zu klein (siehe oben).
> 3. Nach dem ersten echten Sud: `residual_sd_plato` aus `GET /api/batches/{id}` ablesen (Streuung der Messwerte um die gefilterte Kurve über den ganzen Sud). **`measurement_sd_plato` ≈ `residual_sd_plato` × 1,3**, im Zweifel größer. Am Simulator passt diese Faustregel (Streuung 0,12–0,17 → beste Einstellung 0,2; bei doppeltem Rauschen 0,27 → 0,2–0,3).
> 4. Eintragen in `[filter]` oder, bei mehreren Spindeln, als `measurement_sd_plato` in deren `[[spindle]]`. Danach prüfen: wenige verworfene Messungen, keine Neustarts (`rejected_count`, `restart_count` in der Zusammenfassung), Endwert passt zur Handmessung.
> 5. Rauschwerte des Simulators (`spindel-sim/src/model/noise.rs`) an die echten Werte anpassen und die Abstimmung neu laufen lassen.

**Uhrzeit-Prüfung** (`garwerk/src/clock.rs`, `garwerk/build.rs`): Das Build-Skript speichert den Build-Zeitpunkt im Programm. Steht die Systemuhr davor, warnt der Server beim Start und beim ersten betroffenen Paket, und meldet, sobald die Uhr wieder stimmt. Hintergrund: [Keller-Station](#keller-station).

## Roadmap

- [x] **Phase 0:** Doku, Setup, digitale iSpindel
  - [x] Cargo-Workspace mit `garwerk-core`, `spindel-sim`, `garwerk` angelegt
  - [x] Abhängigkeiten festgelegt und eingetragen
  - [x] README auf Rust umgestellt
  - [x] `garwerk-core`: Einheiten (°P, SG, Vergärungsgrad, ABV)
  - [x] `garwerk-core`: Kalibrierung (Polynom + Umkehrung), Payload (Original-Firmware + GravityMon)
  - [x] `spindel-sim`: Gärkurve (modifizierte Gompertz-Funktion, Abbaurate, Aktivität)
  - [x] `spindel-sim`: Sudtemperatur (Gärungswärme, Raum, Regler mit Eintauchkühler und Heizdecke)
  - [x] `spindel-sim`: Rauschen (Winkel, Ausreißer, Temperatur-Auflösung, Akku, RSSI)
  - [x] `spindel-sim`: Konfiguration (TOML + Kommandozeile, Beispielspindeln Altbier und Pils)
  - [x] `spindel-sim`: Zeitraffer (`clock.rs`)
  - [x] `spindel-sim`: Spindel-Tasks, Versand (inkl. `sim_time`), Ende-zu-Ende-Test mit Testserver
- [x] **Phase 1:** Empfänger (HTTP-Endpunkt mit axum) + Speicherung in SQLite (sqlx); `sim_time` nur bei eingeschalteter Option übernehmen
  - [x] `garwerk`: Endpunkt `POST /api/ispindel` nimmt Pakete an und gibt sie im Terminal aus (Ende-zu-Ende-Test mit dem Simulator)
  - [x] `garwerk`: Speicherung der Rohmessungen in SQLite (`--db`), Migrationen beim Start
  - [x] `garwerk`: Server-Konfiguration (TOML + Kommandozeile), Uhrzeit-Prüfung gegen Build-Zeitpunkt
- [x] **Phase 2:** Verarbeitung: Filter, Kalman, abgeleitete Werte
  - [x] `garwerk`: Sude (Tabelle, Regeln, HTTP-API zum Starten, Beenden, Auswerten)
  - [x] `garwerk`: Spindeln in der Server-Konfiguration (`gravity_unit`, eigenes Messrauschen)
  - [x] `garwerk`: Kalman-Filter mit Ausreißer-Erkennung, Einstellwerte aus der Konfiguration
  - [x] `garwerk`: Abstimmung am Simulator (Beispielprogramm + Test über 6 Szenarien)
  - [x] `garwerk`: abgeleitete Werte (Abbaurate, scheinbarer Vergärungsgrad, Alkohol, Temperaturglättung)
  - [x] Zwischenstand mitten in der Gärung: Vorwärts-Werte unabhängig von Sudende und Dauer (Tests)
  - [x] Rückwärtsglättung (RTS) für alle Diagramme, Unsicherheit der Rate; am Simulator geprüft (Genauigkeit, Nachbesserung am Rand, Unsicherheit)
- [x] **Phase 3:** Live-Dashboard, serverseitig gerendert, PDF mit Typst (siehe [Decision Log](#entscheidungen-decision-log))
  - Aufbau: axum + `maud` (HTML in Rust) + eine kleine eigene CSS-Datei (handytauglich, im Programm eingebaut) + eigenes SVG-Diagramm-Modul (dieselben Diagramme für Seite und PDF); ca. 20 Zeilen eigenes JavaScript zum Aktualisieren, keine Build-Kette fürs Frontend.
  - [x] Seiten: Übersicht (laufende Sude als Karten, Spindeln mit Akku und „zuletzt gesehen“, fertige Sude), Sud-Seite (8 Kennzahlen, Diagramme Extrakt/Rate/Temperatur, Knopf „PDF-Bericht herunterladen“), **Sud anlegen und beenden per Formular** (Stammwürze mit Komma, Beginn optional, Fehler bleiben mit den Eingaben auf der Seite)
  - [x] Gemeinsame Anzeige (`display.rs`): Seite und PDF zeigen dieselben Kennzahlen, Texte und Diagramme; Warnung „Spindel meldet sich nicht“ ab 3 Sendeintervallen Stille (nie „fertig“); Diagramme erst, wenn genug Messungen da sind; Rate „noch unsicher“ statt riesiger Spanne
  - [x] PDF-Bericht (`report/`): eine Seite A4 (Test für 1, 4 und 21 Tage, mit langem Namen und Warnhinweis), Dateiname `Gaerbericht_<Name>_Tag<n>.pdf`, wird `inline` ausgeliefert (Handy zeigt es an, von dort teilen, drucken, speichern)
  - [x] Einstellungen `[dashboard]`: Dauer des vorläufigen Randes, Aktualisierungsabstand
  - [x] Am Simulator angesehen: Sud-Seite in Handybreite und PDF (gerendert und geprüft)
  - [x] Auf echtem iPhone geprüft (Firefox, über den Hotspot des iPhones; in eduroam sperrt das Uni-Netz Geräte gegeneinander ab): Seite und PDF lesbar. Android und WLAN ohne Internet → Phase 5
  - [x] Schrift des Berichts: Libertinus Serif, wie sie Typst mitbringt (entschieden, reicht)
  - [x] Typst-Test (außerhalb des Repos, simuliertes Pils, 12 Tage, 1153 Punkte, 3 Diagramme): PDF in ca. 13–25 ms auf dem M3, 129 kB, Speicherbedarf ca. 29 MB. Programm mit Typst und 3 eingebetteten Schriften gestrippt ca. 37 MB (Server heute ca. 8 MB); Typst-Kompilierung einmalig ca. 2 min auf dem M3 (ca. 14 min CPU-Zeit), danach nur noch unser Code. Pi nicht gemessen: dort eher **auf dem Mac cross-kompilieren** als auf dem Pi bauen.
  - Erkenntnisse aus dem Test, umgesetzt: Temperatur-Achse mit Mindestspanne (sonst sehen ±0,2 °C wie wilde Ausschläge aus), „vorläufig“ gestrichelt nur bei Extrakt und Rate (die Temperatur wird nicht nachgebessert), Unsicherheitsband der Rate dezent, Kennzahl-Kacheln ohne Zeilenumbruch.
  - Anforderung Diagramme: immer die **geglättete** Kurve (`*_smoothed_*`), Rohwerte höchstens als blasse Punkte; die letzten ca. 12 h als „vorläufig“ kennzeichnen (z. B. gestrichelt), Dauer einstellbar statt fest im Code; Abbaurate mit Unsicherheitsband. Ziel: Leser ohne Filter-Hintergrund (z. B. die Brauer, die die Berichte bekommen) sehen von Anfang an eine ruhige Kurve, die zum Endreport passt.
  - [x] **Gärtage = Kalendertage** (entschieden): Tag 1 ist der Tag des Anstellens bis Mitternacht, um 00:00 beginnt Tag 2. Stand am Ende eines Tages = letzte Messung vor Mitternacht. Gärtag-Kachel, Tag-Achse der Diagramme (Trennlinie um Mitternacht, Beschriftung in der Tagesmitte), Dateiname und Rückblick zählen alle so. Folge: Tag 1 ist oft kurz (abends angestellt = wenige Messungen), das ist so gewollt. **Die Zeitzone des Pi muss stimmen** (`timedatectl set-timezone Europe/Berlin`).
  - [x] **Rückblick auf vergangene Tage:** Der Nutzer wählt einen Tag des Suds (z. B. „Stand an Tag 2“, auch wenn heute Tag 5 ist) und bekommt die Zusammenfassung zu diesem Zeitpunkt: Extrakt, Abbaurate, Vergärungsgrad, Alkohol, Temperatur, so wie sie damals live zu sehen waren. Zusätzlich eine **Tagesübersicht Tag 1 bis n** (eine Zeile pro Tag), aus der man einzelne Tage oder einen Bereich „von Tag 1 bis …“ abruft.
    - Grundlage ist schon da: Der Filter rechnet nur vorwärts, der Stand an Tag n ändert sich später nicht (Tests in `processing/mod.rs`); jeder Punkt in `points` enthält den damaligen Stand.
    - Diagramm des Rückblicks: geglättete Auswertung aller Messungen bis zu diesem Tag (wie ein Zwischenbericht damals).
    - Umgesetzt: Tabelle „Tag für Tag“ auf der Sud-Seite (Extrakt, Vergärungsgrad, Abbau an dem Tag, mittlere Temperatur; Tage ohne Messung stehen mit „keine Messung“ drin). Antippen öffnet `/sud/{id}/tag/{n}`: Kennzahlen und Diagramme aus allen Messungen bis Mitternacht, wie ein Zwischenbericht damals, mit Blättern zum Vortag/Folgetag und eigenem PDF (`/sud/{id}/tag/{n}/bericht.pdf`, `Gaerbericht_<Name>_Tag<n>.pdf`). Der laufende Tag führt zum aktuellen Stand.
    - Noch nicht: dieselbe Abfrage als JSON-API (bisher nicht gebraucht).
- [x] **Phase 4:** Abfüllen und Gärende im Bericht (keine Benachrichtigungen, entschieden 2026-12-11)
  - Praxis: Entschieden wird nach Gefühl und Erfahrung, nicht nach den Daten. Meist wird vor dem Gärende mit etwas Zucker in Flaschen gefüllt (Nachgärung in der Flasche für natürliche Kohlensäure). Ein echtes Gärende im Gärbehälter ist also die Ausnahme.
  - [x] Knopf „Abgefüllt, Messung beenden“ mit optionalem Zeitpunkt (leer = jetzt; für den Fall, dass die Spindel schon früher aus dem Bier kam). Zeitpunkt in der Zukunft oder vor dem Anstellen wird abgelehnt.
  - [x] Endbericht zeigt das Abfüllen: Kopfzeile „angestellt … · abgefüllt …“, Kachel „Beim Abfüllen“ (Extrakt), Gärdauer „bis zum Abfüllen“; Übersicht hat den Abschnitt „Abgefüllt“.
  - [x] Hinweis „Der Extrakt war vor dem Abfüllen x Tage lang stabil“ nur, wenn es stimmt (Kriterium siehe [Gärende](#fachliches-brau--und-messgrundlagen)); sonst steht nichts da, keine Wertung. Mit dem Simulator geprüft (Altbier, 9 Tage: 3,3 Tage stabil, Bericht weiter eine Seite).
  - Bewusst nicht: CO₂-/Zuckerrechner fürs Abfüllen. Die Brauer rechnen und entscheiden selbst, das Programm zeigt nur unterstützende Infos.
  - Anforderung Gärende: nur aus **Messungen** schließen (Extrakt über z. B. 48–72 h stabil, Rate ≈ 0), nie daraus, dass keine Daten mehr kommen. Lücken zählen nicht als „stabil“. Ist die letzte Messung zu alt, heißt der Zustand „Spindel meldet sich nicht“ (Akku, WLAN), nicht „fertig“. Keine Annahme über die Mindest- oder Gesamtdauer eines Suds.
  - Anforderung Report: Zwischenberichte (Tag 1, Tag 2, …) müssen jederzeit möglich sein, auch rückblickend (nutzt den Rückblick aus Phase 3). Zwischen- und Endbericht nutzen dieselbe geglättete Darstellung; der Zwischenbericht kennzeichnet seinen vorläufigen rechten Rand.
- [ ] **Phase 5:** Hardware: echte iSpindel, Pi als Access Point mit RTC-Modul, Cross-Compile und Deployment (systemd-Dienst, Konfiguration in `/etc/garwerk/`)
  - [ ] Auf dem Pi prüfen: Seite und PDF im Insel-WLAN ohne Internet (iPhone und Android), Zeit für ein PDF auf dem Pi messen
  - [ ] **Sobald die Spindel da ist: Datenerhebung im Wasser, Filtereinstellungen an die genutzte Spindel anpassen** (Ablauf: [Filter einstellen](#filter-einstellen))
  - [ ] Nach den ersten echten Suden prüfen: Hängt das Messrauschen stark von der Gäraktivität ab? Falls ja, Messrauschen im Filter abhängig von der Abbaurate machen (bisher fester Wert)
  - [ ] SD-Karte schonen: „High Endurance“-Karte, journald im RAM bzw. begrenzt, kein Swap, regelmäßige Sicherung der Datenbank
- [ ] **Phase 6 (Extras):** Store-and-Forward nach oben, Temperatursteuerung, mehrere Gärbehälter

## Entscheidungen (Decision Log)

| Datum | Entscheidung | Begründung |
|---|---|---|
| 2026-12-04 | **Rust** statt Elixir | persönliche Wahl |
| 2026-12-04 | **Cargo-Workspace** mit drei Crates: `garwerk-core` (lib), `spindel-sim` (bin), `garwerk` (bin) | Simulator und Server teilen Payload und Kalibrierung, lassen sich aber getrennt starten |
| 2026-12-04 | **tokio** als Async-Runtime, **axum** als Web-Framework | Standard-Ökosystem, beide aus demselben Haus |
| 2026-12-04 | **sqlx** mit SQLite (`sqlite-bundled`) | async, Migrationen eingebaut; gebündeltes SQLite erspart eine System-Bibliothek auf dem Pi |
| 2026-12-04 | **reqwest ohne TLS** im Simulator | die iSpindel spricht reines HTTP; weniger Abhängigkeiten, einfacheres Cross-Compile |
| 2026-12-04 | **chrono** für Zeitstempel | wird direkt von sqlx unterstützt |
| 2026-12-04 | Web-Frontend und PDF-Generierung **vertagt** | wird vor Phase 3 bzw. 4 entschieden (entschieden am 2026-12-10, s. u.) |
| 2026-12-06 | **°Plato** als interne Recheneinheit und primäre Anzeige (Diagramme, Report); SG nur ergänzend | manuell wird in °P gemessen; Vergärungsgrad wird in °P gerechnet |
| 2026-12-06 | `spindel-sim` und `garwerk` als **lib + bin** | Logik testbar, `main.rs` bleibt schlanker Einstiegspunkt |
| 2026-12-06 | Sudtemperatur über **Wärmebilanz**: Gärungswärme ∝ Abbaurate und Volumen, Wärmeaustausch mit dem Keller, **Regler mit Kühlen und Heizen** (Eintauchkühler + Heizdecke, Schaltlogik wie STC-1000/Inkbird); Raumtemperatur konstant, keine Rückkopplung auf die Gärung | bildet die echte Anlage (190 L Milchtank, Milchkühler, Heizdecke, Hobby-Regler) ab; schnellere Gärung erzeugt automatisch mehr Wärme |
| 2026-12-08 | **Rauschen auf den Neigungswinkel**, nicht auf °P; Kalibrierpolynom und Umkehrung in `garwerk-core` | die echte Spindel misst nur den Winkel; so testet der Simulator auch Kalibrierung und Neuberechnung im Server realistisch |
| 2026-12-08 | Zeitraffer-Zeitstempel als **Zusatzfeld `sim_time`** (RFC 3339, UTC) im Payload; der Server übernimmt es nur, wenn in seiner Konfiguration erlaubt, sonst Empfangszeit | Diagramme, Gärende-Erkennung und Report im Zeitraffer realistisch testbar; echte Spindeln senden das Feld nie und sind nicht betroffen |
| 2026-12-08 | Simulator-Konfiguration als **TOML mit Unterabschnitten** je Spindel (`fermentation`, `tank`, `controller`, `sensor`); unbekannte Felder werden abgelehnt; alles wird beim Start durch die Modelle geprüft | Tippfehler und unmögliche Werte fallen sofort auf; Standardwerte = eigene Anlage, daher bleiben die Einträge kurz |
| 2026-12-08 | Payload liest **Original-Firmware und GravityMon** | beide Firmwares sind verbreitet und unterscheiden sich nur in Details (`RSSI`/`rssi`, ID als Zahl/Text) |
| 2026-12-06 | Gärkurve als **modifizierte Gompertz-Funktion** (Zwietering et al., 1990) statt logistisch | Standard in der Gärungskinetik; asymmetrisch: früher Höhepunkt, langer Auslauf wie in echten Gärungen |
| 2026-12-09 | Datenbank speichert **Rohdaten inkl. Original-JSON**, kein Filter beim Empfang; Sude später als Spindel + Zeitraum, ohne Verweis in der Messtabelle | verworfene Messungen wären für immer weg; Kalibrierung und Filter lassen sich jederzeit neu rechnen; falsche Sud-Zuordnung ist einfach korrigierbar |
| 2026-12-09 | sqlx **ohne `query!`-Makros**, Abfragen durch Tests abgesichert | die Makros brauchen beim Bauen eine Datenbank oder vorbereitete Dateien, das verkompliziert das Cross-Compile für den Pi |
| 2026-12-09 | Antwort `200` erst **nach** erfolgreichem Speichern, sonst `500` | die Spindel soll nie eine Bestätigung für eine verlorene Messung bekommen |
| 2026-12-09 | Server-Konfiguration als **TOML mit `[server]`, `[database]`, `[log]`**; Kommandozeile > Datei > Standard; ohne Datei Standardwerte; relative Pfade relativ zur Datei | `cargo server` läuft ohne Vorbereitung; auf dem Pi (systemd, Startverzeichnis `/`) landet die Datenbank trotzdem am richtigen Ort; nur Einstellungen, die der Server auch nutzt |
| 2026-12-09 | **RTC-Modul** (DS3231, beim Pi 5 eingebaut) ist Pflicht-Hardware; Server warnt, wenn die Uhr vor dem Build-Zeitpunkt steht | ohne Internet und ohne RTC sind nach einem Stromausfall alle Empfangszeiten falsch; die Software kann das nur grob erkennen |
| 2026-12-10 | **Keine Kalibrierung im Server**: `gravity` der Spindel wird übernommen, nur die Einheit (`gravity_unit` pro Spindel, Standard °P) wird umgerechnet | die Spindel rechnet mit ihrem Polynom schon selbst; der Winkel bleibt gespeichert, eine Neuberechnung lässt sich nachrüsten, wenn nötig. Die Einheit steht nicht im Paket und lässt sich nicht sicher erkennen (1,0 °P vs. SG 1,0) |
| 2026-12-10 | **Sude als Spindel + Zeitraum** in eigener Tabelle; höchstens ein laufender Sud pro Spindel, keine Überschneidungen | Filter muss pro Sud neu starten (sonst wäre der Sprung von 1 °P auf 12 °P beim neuen Sud ein „Ausreißer“); Messtabelle bleibt unverändert |
| 2026-12-10 | **Kalman-Filter** [Extrakt, Rate] mit Ausreißer-Grenze und Neustart nach mehreren Ausreißern in Folge; Temperatur nur exponentiell geglättet | liefert neben dem geglätteten Extrakt die Abbaurate (für die Gärende-Erkennung), kommt mit Lücken und unregelmäßigen Abständen zurecht |
| 2026-12-10 | Gefilterte Werte **nicht speichern**, bei jeder Abfrage neu rechnen | Rechenzeit ist reichlich da (Sud mit 2300 Messungen: ca. 70 µs auf einem Apple M3, auf dem Pi grob geschätzt wenige Millisekunden, noch nicht gemessen); spart Schreibzugriffe auf die SD-Karte und hält die Datenbank einfach (nur Rohdaten, keine zweite Tabelle, die dazu passen muss); geänderte Einstellwerte gelten sofort für alle Sude |
| 2026-12-10 | **Filter-Einstellwerte nur in der Konfiguration** (`[filter]`, pro Spindel überschreibbar), nie im Code; Standardwerte robust über viele Simulator-Szenarien gewählt, nicht optimal für eines | die Werte müssen mit der echten Spindel ohnehin angepasst werden (Wassermessung, erster Sud) |
| 2026-12-10 | **Rückwärtsglättung (RTS) für alle Diagramme**, auch live und in Zwischenberichten; Zahlen „jetzt“ und Stand an Tag n bleiben vorwärts gefiltert | die Leser der Berichte (Brauer ohne Filter-Hintergrund) sollen von Anfang an eine ruhige Kurve sehen, die zum Endreport passt, statt einer zappeligen Rate. Regression auf den Kalman-Werten und kleineres `rate_change_sd` gemessen und verworfen: glätten auch, hinken aber hinterher (Höhepunkt bis ca. 14 h zu spät bzw. träge bei schnellen Gärungen). Preis: der rechte Rand (ca. 12 h) ist vorläufig |
| 2026-12-10 | **Insel-Betrieb:** Pi spannt ein eigenes, abgeschottetes WLAN auf; kein Hausnetz, kein Internet, kein Fernzugriff | im Keller ist kein brauchbares WLAN; Dashboard und PDF werden vor Ort per Handy abgerufen; ohne Verbindung nach außen keine Anmeldung und keine Angriffsfläche |
| 2026-12-10 | **Dashboard serverseitig gerendert** (axum + `maud` + eigene kleine CSS-Datei statt des zuerst geplanten Pico CSS + eigenes SVG-Diagramm-Modul), kein WebAssembly-Framework, keine Diagramm-Bibliothek in JavaScript | wenig Webtechnik, keine Frontend-Build-Kette; Nutzer vorwiegend am Handy; dieselben SVG-Diagramme für Seite und PDF statt zweier Implementierungen |
| 2026-12-10 | **PDF mit Typst als Bibliothek** (`typst-as-lib`), erzeugt auf dem Server, Knopf „PDF herunterladen“ | „Drucken als PDF“ im Handy-Browser ist für Nicht-Techniker zu umständlich und sieht je nach Browser anders aus; Typst ist reines Rust, bindet SVG direkt ein, Schriften im Programm. Chromium auf dem Pi verworfen (groß, langsam). Preis: größeres Programm (ca. 37 MB) und längere erste Kompilierung, im Test gemessen |
| 2026-12-10 | Sud- und Auswertungs-**API als JSON** unter `/api/batches` | für `curl` und eigene Auswertungen; das Dashboard liest dieselben Daten direkt im Server (gemeinsame Anzeige in `display.rs`) |
| 2026-12-11 | **„Sud beenden“ heißt „Abgefüllt“**; Hinweis auf stabilen Extrakt nur im abgefüllten Sud, kein CO₂-Rechner | so wird in der Praxis gearbeitet (Abfüllen vor dem Gärende, Nachgärung in der Flasche); die Brauer wollen selbst entscheiden und rechnen |
| 2026-12-11 | **Keine Benachrichtigungen**, keine automatische Entscheidung über das Gärende | die Brauer entscheiden nach Gefühl und Erfahrung, meist wird vor dem Gärende abgefüllt; im Insel-WLAN ohne Internet gingen Push oder Mail ohnehin nicht |
| 2026-12-11 | **Gärtage sind Kalendertage** (Wechsel um Mitternacht, Ortszeit), nicht 24-Stunden-Abschnitte ab Anstellen | für Menschen intuitiver („Tag 2 ist Samstag“); dass Tag 1 dann oft kurz ist, wird in Kauf genommen. Gilt überall gleich: Kachel, Diagramm-Achse, Tagesübersicht, Rückblick, Dateiname |
| 2026-12-11 | Bericht-Schrift: **Libertinus Serif aus Typst** | reicht, keine zusätzliche Schriftdatei im Repo |
| 2026-12-10 | **Eigene CSS-Datei statt Pico CSS** | es werden nur Kacheln, Karten, Knöpfe und ein Formular gebraucht (ca. 100 Zeilen); Pico hätte eine zusätzliche Datei zum Herunterladen und Pflegen bedeutet |
| 2026-12-10 | **PDF wird `inline` ausgeliefert**, nicht als Download erzwungen | iPhone zeigt es an (von dort teilen, drucken, in Dateien sichern), Android lädt es herunter; beides ohne Umwege |

## Offene Fragen

- [ ] Welcher Einplatinenrechner? Raspberry Pi (Zero 2 W / 4 / 5) oder Orange Pi (Stromverbrauch, Preis, RTC eingebaut?)
  - Stand 2026-12-11, noch nicht entschieden (Hardware erst nach Zusage der Brauer): Empfehlung **Pi Zero 2 W + RTC-Modul (DS3231)**. Rechenleistung reicht voraussichtlich (PDF am M3 13–25 ms, auf dem Zero 2 W geschätzt unter 1 s; ca. 30 MB RAM von 512 MB), muss auf dem Gerät gemessen werden. Bauen nur per Cross-Compile auf dem Mac (Typst auf dem Zero 2 W zu bauen ist mit 512 MB RAM nicht realistisch). Preis: Zero 2 W ist von den Preiserhöhungen 2026 (Speicherknappheit) ausgenommen; Pi 4/5 mit 2 GB kosten seit Oktober 2026 67,50 bzw. 77,50 US-Dollar. Der Pi 5 hätte die Uhr eingebaut (braucht nur den Pufferakku), ist aber deutlich teurer. Ohne Internet gibt es keine Zeit aus dem Netz, eine Uhr mit Pufferbatterie ist daher Pflicht.
- [x] ~~Welche Rust-Module für welche Aufgaben?~~ → siehe [Decision Log](#entscheidungen-decision-log)
- [x] ~~Monorepo oder getrennte Projekte?~~ → Cargo-Workspace
- [x] ~~Wie kommen die Daten aus dem Keller?~~ → nur lokal, eigenes WLAN des Pi, siehe [Netzwerk im Keller](#netzwerk-im-keller)
- [x] ~~Gravity in °P oder SG als interne Einheit?~~ → °P, siehe [Decision Log](#entscheidungen-decision-log)
- [x] ~~Kriterium für das Gärende?~~ → keine automatische Entscheidung, nur Hinweis im Endbericht, siehe [Gärende](#fachliches-brau--und-messgrundlagen)
- [ ] Reale Werte für die Temperatursimulation: Kühlleistung Alfa-Laval MK 403 L (Typenschild), Leistung der Heizdecke, Reglermodell/Schaltdifferenz; Raumtemperatur im Sommer/Winter (nicht kritisch, Kurve reicht vorerst)
- [x] ~~Zeitstempel im Zeitraffer~~ → Zusatzfeld `sim_time`, siehe [Decision Log](#entscheidungen-decision-log)
- [ ] Echte Kalibrierformel der eigenen Spindel (sobald gebaut); bis dahin Beispielformel aus dem iSpindel-Portal
- [ ] Echte Rauschwerte: Streuung des Winkels in Ruhe und bei starker Gärung (Wassermessung + erster Sud, siehe [Filter einstellen](#filter-einstellen))
- [x] ~~Web-Frontend~~ → serverseitig gerendert mit `maud`, Diagramme als SVG vom Server, siehe [Decision Log](#entscheidungen-decision-log)
- [x] ~~PDF-Report: womit?~~ → Typst als Bibliothek, siehe [Decision Log](#entscheidungen-decision-log)
- [ ] Cross-Compile-Werkzeug für den Pi (`cross`, `cargo-zigbuild`, …)?
- [ ] _…_

## Projektstruktur

```
iSpindel/
├── Cargo.toml                    # Workspace: Mitglieder, gemeinsame Versionen und Lints
├── Cargo.lock
├── .cargo/config.toml            # Aliase: `cargo server`, `cargo sim`
├── README.md
├── docs/                         # lokale Referenzmaterialien (nicht versioniert)
└── crates/
    ├── garwerk-core/             # lib: gemeinsame Domänenlogik
    │   └── src/
    │       ├── lib.rs
    │       ├── payload.rs        # iSpindel-JSON
    │       ├── units.rs          # SG <-> °P, ABV, Vergärungsgrad
    │       └── calibration.rs    # Polynom Winkel <-> Dichte
    ├── spindel-sim/              # lib + bin: digitale iSpindel  →  cargo sim
    │   ├── sim.example.toml
    │   └── src/
    │       ├── lib.rs
    │       ├── main.rs           # nur Einstiegspunkt
    │       ├── config.rs
    │       ├── clock.rs          # Zeitraffer
    │       ├── spindle.rs        # ein Task pro Spindel
    │       ├── sender.rs         # HTTP POST
    │       └── model/
    │           ├── mod.rs
    │           ├── fermentation.rs
    │           ├── temperature.rs
    │           └── noise.rs
    └── garwerk/                  # lib + bin: Server  →  cargo server
        ├── garwerk.example.toml  # Vorlage Server-Konfiguration
        ├── build.rs              # Build-Zeitpunkt für die Uhrzeit-Prüfung
        ├── migrations/           # sqlx-Migrationen (Messungen, Sude)
        ├── examples/
        │   └── filter_abstimmung.rs  # Raster der Filterwerte über Simulator-Szenarien
        ├── tests/
        │   ├── common/szenarien.rs   # simulierte Gärungen mit wahrer Kurve
        │   ├── filter_gegen_simulator.rs
        │   └── simulator_an_server.rs
        └── src/
            ├── lib.rs
            ├── main.rs           # nur Einstiegspunkt
            ├── config.rs         # TOML + Kommandozeile
            ├── clock.rs          # Plausibilität der Systemuhr
            ├── ingest/           # HTTP-Endpunkt (axum)
            ├── processing/       # Auswertung; kalman.rs: Filter mit Ausreißer-Erkennung
            ├── storage/          # SQLite (sqlx); batches.rs: Sude
            ├── display.rs        # Kennzahlen, Texte, Diagramm-Daten für Seite und PDF
            ├── charts.rs         # SVG-Liniendiagramme (Seite und PDF)
            ├── web/              # dashboard.rs: Seiten (maud), api.rs: JSON-API, assets/: CSS, JS
            └── report/           # Gärbericht als PDF (Typst); bericht.typ: Vorlage
```
