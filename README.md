# 🍺 Gärwerk

> Gärüberwachung für Hobbybrauer: Eine iSpindel misst im Keller, ein Einplatinenrechner sammelt und filtert die Daten, eine Weboberfläche zeigt Live-Diagramme, und am Ende der Gärung gibt es einen Report.

**Status:** 🟡 Phase 0, Planung und digitale iSpindel
**Sprache:** Elixir / Erlang-OTP
**Lizenz:** _TBD (z. B. MIT oder Apache-2.0)_

---

## Inhalt

1. [Projektidee](#projektidee)
2. [Ziele & Lernziele](#ziele--lernziele)
3. [Architektur](#architektur)
4. [Komponenten](#komponenten)
5. [Hardware](#hardware)
6. [Software & Werkzeuge](#software--werkzeuge)
7. [Datenformat der iSpindel](#datenformat-der-ispindel)
8. [Netzwerk im Keller](#netzwerk-im-keller)
9. [Fachliches: Brau- und Messgrundlagen](#fachliches-brau--und-messgrundlagen)
10. [Komponente 1: Digitale iSpindel](#komponente-1-digitale-ispindel)
11. [Roadmap](#roadmap)
12. [Entscheidungen (Decision Log)](#entscheidungen-decision-log)
13. [Offene Fragen](#offene-fragen)
14. [Lernressourcen](#lernressourcen)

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
- [ ] Gärende automatisch erkennen und benachrichtigen
- [ ] Abschlussreport als PDF

## Architektur

```mermaid
flowchart LR
    subgraph Keller["🏚️ Gärkeller (kein WLAN)"]
        S1["iSpindel<br/>(ESP8266)"]
        S2["Digitale iSpindel<br/>(Simulator, Phase 0)"]
        subgraph Pi["Einplatinenrechner (Raspberry Pi)"]
            AP["WLAN Access Point<br/>hostapd / Nerves VintageNet"]
            ING["Ingest<br/>HTTP-Endpunkt"]
            PROC["Verarbeitung<br/>Kalibrierung · Filter · Kalman"]
            DB[("SQLite")]
            WEB["Phoenix LiveView<br/>Dashboard"]
            REP["Report<br/>Typst → PDF"]
        end
    end

    S1 -- "WLAN · HTTP POST JSON" --> AP --> ING
    S2 -. "localhost · HTTP POST JSON" .-> ING
    ING --> PROC --> DB
    DB --> WEB
    DB --> REP
    WEB -- "WebSocket" --> B["💻 Browser"]
    Pi -. "optional: Ethernet / Powerline / LoRa" .-> UP["☁️ Server oben / Tailscale"]
```

> Phase 0 läuft komplett auf dem MacBook: Die digitale iSpindel schickt ihre Daten an `localhost`, genau so, wie es später die echte Spindel über das Keller-WLAN tut. Das Hauptprogramm merkt keinen Unterschied.

## Komponenten

| Komponente | Aufgabe | Technik | Status |
|---|---|---|---|
| `spindel_sim` | Digitale iSpindel: simuliert eine Gärung und sendet Messwerte | Rust, JSON | 🟡 in Planung |
| `garwerk` (Ingest) | Messwerte per HTTP empfangen und validieren | Rust, JSON, Async | ⚪ offen |
| `garwerk` (Verarbeitung) | Kalibrierung, Filter, abgeleitete Werte, Gärende-Erkennung | Rust | ⚪ offen |
| `garwerk` (Speicher) | Messreihen und Sude speichern | SQLite | ⚪ offen |
| `garwerk` (Web) | Live-Dashboard | Webassambly? | ⚪ offen |
| `garwerk` (Report) | Abschlussreport der Gärung | ... | ⚪ offen |
| `firmware` | Image für den Pi | ... | ⚪ offen |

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

### Keller-Station
| Teil | Zweck | Notiz |
|---|---|---|
| Raspberry Pi (Modell TBD: Zero 2 W / 4 / 5) | Server + Access Point | Nerves-Unterstützung prüfen |
| microSD-Karte | Speicher | |
| Netzteil | | |
| _optional:_ Powerline / LoRa-Module | Verbindung nach oben | siehe [Offene Fragen](#offene-fragen) |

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

> ⚠️ Die echte Spindel sendet **keinen Zeitstempel**, den setzt der Empfänger. 

## Netzwerk im Keller

- Die iSpindel kann **kein** echtes Ad-hoc-Netz (IBSS). Sie ist ein normaler WLAN-Client.
- Deshalb wird der Pi zum **Access Point**: unter Raspberry Pi OS mit `hostapd` + `dnsmasq`, unter Nerves mit `VintageNet` (AP-Modus).
- Die Spindel wird im Konfigurationsmodus auf dieses WLAN und die Server-Adresse des Pi eingestellt.
- _TODO: SSID, IP-Bereich und Port festlegen._

## Fachliches: Brau- und Messgrundlagen

_Wird beim Lernen ergänzt._

- **Stammwürze (°Plato):** Massenanteil gelöster Stoffe in der Würze
- **Spezifisches Gewicht (SG):** Dichte relativ zu Wasser, z. B. 1.048
- **Original Gravity / Final Gravity (OG/FG):** Dichte vor bzw. nach der Gärung
- **Scheinbarer Vergärungsgrad:** `(OG − FG) / OG`, in °P gerechnet
- **Alkohol (Näherung):** `ABV ≈ (OG − FG) × 131,25`, in SG gerechnet
- **Gärphasen:** Anlauf (lag), stürmische Gärung, Nachgärung
- **Gärende:** Dichte bleibt über mehrere Tage stabil. Kriterium TBD, z. B. weniger als 0,001 SG Änderung in 48–72 h.
- **Kalibrierung:** Polynom Winkel → Dichte, bestimmt über Messreihen mit Zuckerlösungen bekannter Dichte

## Komponente 1: Digitale iSpindel

**Warum zuerst?** Damit kann ich das ganze System entwickeln und testen, bevor Hardware gekauft ist. Außerdem muss ich nicht zwei Wochen auf eine echte Gärung warten.

### Anforderungen

- [ ] Verhält sich nach außen **wie eine echte iSpindel**: gleiches JSON, HTTP POST, konfigurierbare Ziel-URL
- [ ] **Realistische Gärkurve**: Anlaufphase, starker Abfall, Abflachen gegen FG (z. B. als logistische Kurve)
- [ ] Physikalisch plausibel: Dichte wird über das Kalibrierpolynom in einen **Winkel** zurückgerechnet und gesendet
- [ ] **Temperatur**: Grundtemperatur plus Erwärmung durch Gäraktivität
- [ ] **Messrauschen**: stärker bei hoher Aktivität (CO₂-Bläschen bewegen die Spindel)
- [ ] **Ausreißer**: gelegentliche Fehlmessungen (Spindel angestoßen)
- [ ] **Akku** entlädt sich langsam, RSSI schwankt
- [ ] **Zeitraffer**: Eine Gärung von 10 Tagen soll in Minuten durchlaufen können
- [ ] **Mehrere Spindeln** gleichzeitig (ein Prozess pro Spindel)
- [ ] Konfigurierbar: Name, OG, FG, Dauer, Intervall, Zeitraffer, Rauschstärke
- [ ] Optional: Szenarien wie „Gärung bleibt hängen“ oder „Akku leer“ für Tests

### Geplanter Aufbau (Elixir-Konzepte)

| Baustein | Elixir-Konzept | Lerneffekt |
|---|---|---|
| Gärmodell | reine Funktionen in einem Modul | funktionale Programmierung, gut testbar |
| Eine Spindel | `GenServer` mit Timer (`Process.send_after`) | Zustand in Prozessen |
| Mehrere Spindeln | `DynamicSupervisor` | Supervision, Fehlertoleranz |
| Versand | HTTP-Client (`Req` oder Erlangs `:httpc`) | Abhängigkeiten / Erlang-Interop |
| Start | Mix-Task, z. B. `mix spindel.run` | Tooling |
| Tests | ExUnit + Doctests | Testkultur |

### Notizen

_Platz für Gedanken während der Umsetzung._

## Roadmap

- [ ] **Phase 0:** Doku, Setup, digitale iSpindel
- [ ] **Phase 1:** Empfänger (HTTP-Endpunkt) + Speicherung in SQLite
- [ ] **Phase 2:** Verarbeitung: Kalibrierung, Filter, Kalman, abgeleitete Werte
- [ ] **Phase 3:** Live-Dashboard mit Phoenix LiveView
- [ ] **Phase 4:** Gärende-Erkennung, Benachrichtigung, Report mit Typst
- [ ] **Phase 5:** Hardware: echte iSpindel, Pi als Access Point, Nerves-Firmware
- [ ] **Phase 6 (Extras):** Store-and-Forward nach oben, Temperatursteuerung, mehrere Gärbehälter

## Offene Fragen

- [ ] Welcher Raspberry Pi? (Stromverbrauch, Nerves-Support, Preis)
- [ ] Welche Rust Module für welche Aufgaben?
- [ ] Wie kommen die Daten aus dem Keller: nur lokal, Kabel/Powerline oder LoRa?
- [ ] Gravity in °P oder SG als interne Einheit?
- [ ] Monorepo (Umbrella-Projekt) oder getrennte Mix-Projekte?
- [ ] Kriterium für das Gärende?
- [ ] _…_

## Lernressourcen

- [Elixir – Getting Started](https://hexdocs.pm/elixir/introduction.html)
- [Exercism – Elixir Track](https://exercism.org/tracks/elixir)
- _Elixir in Action_ (Saša Jurić): OTP verständlich erklärt
- [Phoenix Framework](https://www.phoenixframework.org/)
- [Nerves Project](https://nerves-project.org/)
- [Livebook](https://livebook.dev/)
- [iSpindel (GitHub)](https://github.com/universam1/iSpindel)
- [Typst](https://typst.app/)

## Projektstruktur (geplant)

```
garwerk/
├── README.md
├── docs/
│   └── setup-macos.md
├── spindel_sim/        # Komponente 1: digitale iSpindel
└── garwerk/            # Hauptprogramm (später)
```