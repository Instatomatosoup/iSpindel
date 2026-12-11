# Funktest: Kommt das Signal aus dem Milchtank?

Bevor Hardware gekauft wird, prüfen wir mit dem vorhandenen Funkmodul der Spindel, ob ein
WLAN-Signal aus dem geschlossenen Edelstahltank herauskommt. Kosten: keine.

**Der Pico 2 wird dafür nicht gebraucht.** Das Funkmodul der iSpindel (Wemos D1 mini) ist selbst
ein kleiner Mikrocontroller mit WLAN und USB-Anschluss. Man spielt das Testprogramm direkt darauf.
Der Pico 2 (ohne W) hat keinen Funk. Ihn mit dem Modul zu koppeln wäre nur umständlicher, das
Modul müsste dafür eine eigene Befehls-Firmware bekommen.

Das Modul spannt ein eigenes WLAN „Funktest“ auf. Der Mac verbindet sich damit, und ein Skript
misst alle paar Sekunden Signalstärke und Verbindungsverluste.

| Datei | Inhalt |
|---|---|
| `funktest/funktest.ino` | Testprogramm für das Funkmodul (Arduino, C++) |
| `messen.sh` | Messskript für den Mac, schreibt zusätzlich `messungen.csv` |

## 0. Ist es das richtige Modul?

Ein Wemos D1 mini ist etwa 3,4 × 2,6 cm groß und hat einen USB-Anschluss (Micro-USB, bei neueren
USB-C). Drauf sitzt eine Metallabdeckung (ESP8266), daneben eine aufgedruckte Zickzack-Antenne an
der Kante. Aufdruck meist „WEMOS“, „LOLIN“ oder „D1 mini“.

Sieht dein Modul anders aus, zum Beispiel winzig mit 8 Stiften und ohne USB („ESP-01“), dann schick
mir ein Foto. Dann geht es anders, eventuell mit dem Pico als Programmiergerät.

## 1. Was du brauchst

- das Funkmodul
- ein USB-Kabel **mit Datenleitungen** (reine Ladekabel gehen nicht)
- eine Powerbank
- eine dichte Plastikdose (oder zwei Gefrierbeutel ineinander), **kein Metall**
- den Mac

## 2. Programm aufspielen (einmalig, etwa 15 Minuten)

1. Arduino IDE öffnen (ist auf dem Mac schon installiert).
2. *Arduino IDE → Einstellungen → Zusätzliche Boardverwalter-URLs* eintragen:
   `https://arduino.esp8266.com/stable/package_esp8266com_index.json`
3. *Werkzeuge → Board → Boardverwalter*, nach „esp8266“ suchen und das Paket der
   „ESP8266 Community“ installieren.
4. *Datei → Öffnen*: `antenna-test/funktest/funktest.ino`
5. *Werkzeuge → Board → esp8266 → LOLIN(WEMOS) D1 R2 & mini*
6. Modul per USB an den Mac. *Werkzeuge → Port*: den Eintrag wählen, der dabei neu erscheint
   (heißt meist `/dev/cu.usbserial-…` oder `/dev/cu.wchusbserial-…`). Erscheint keiner, zuerst ein
   anderes Kabel probieren.
7. *Hochladen* (Pfeil oben links).
8. *Werkzeuge → Serieller Monitor*, unten 115200 Baud einstellen, am Modul kurz Reset drücken. Dann
   muss dort stehen: `WLAN "Funktest" gestartet, Adresse 192.168.4.1`. Die blaue LED blinkt im
   Sekundentakt.

Das Hochladen überschreibt eine eventuell vorhandene iSpindel-Firmware. Für die echte Spindel wird sie
später wieder aufgespielt, das mache ich beim Bau.

## 3. Probelauf am Schreibtisch

1. Modul an die Powerbank, LED blinkt.
2. Mac mit dem WLAN **„Funktest“** verbinden, Passwort `funktest123`. Der Mac hat dann kein
   Internet, das ist richtig so.
3. Terminal:
   ```bash
   cd ~/code/iSpindel/antenna-test
   ./messen.sh "Schreibtisch"
   ```
   Erwartet: Signal etwa −30 bis −50 dBm, 0 % Ping-Verlust. Beenden mit Ctrl-C.

Springt der Mac von selbst in ein anderes WLAN zurück, meldet das Skript
`NICHT mit "Funktest" verbunden`. Dann wieder mit „Funktest“ verbinden. Am einfachsten ist es, das
automatische Verbinden mit anderen bekannten WLANs für die Dauer des Tests auszuschalten.

## 4. Aufbau im Tank

- **Nur im leeren Tank, nie während einer Gärung.** Danach den Tank wie gewohnt reinigen.
- Modul und Powerbank in die Dose, Dose gut verschließen. Das Modul liegt **oben** in der Dose,
  die Antenne zeigt nach oben. So sitzt es auch in der Spindel: Elektronik oben, knapp über dem
  Bier.
- **Wasser in den Tank**, so viel wie machbar. Wasser schluckt Funk. Ein trockener Test fällt zu gut
  aus. Die Dose auf dem Wasser schwimmen lassen. Kippt sie, ein Stück Styropor unterlegen.
- Deckel zu, Stopfen rein.
- Den Mac dorthin, wo später der kleine Rechner stehen soll, also möglichst nah an den Stopfen.

Je Position etwa 2 Minuten messen. Für jede Position das Skript neu starten, mit Bezeichnung:

```bash
./messen.sh "neben dem Tank, Deckel offen"        # Vergleichswert
./messen.sh "im Tank, Deckel zu, unter Stopfen"
./messen.sh "im Tank, Deckel zu, am Rand"
./messen.sh "im Tank, Deckel zu, Mac 2 m weg"
./messen.sh "im Tank, Deckel zu, Mac bei Steckdose"   # dort, wo Strom ist
```

Zum Umsetzen der Dose den Deckel kurz öffnen. Achte darauf, dass die LED bei jeder Messung noch blinkt.
Manche Powerbanks schalten sich bei so wenig Stromverbrauch nach einer Weile ab.

## 5. Auswerten

| Signal | Bedeutung |
|---|---|
| besser als −70 dBm, kein Ping-Verlust | gut |
| −70 bis −80 dBm | geht, aber knapp |
| schlechter als −80 dBm oder häufig Ping-Verlust | wird im Betrieb Lücken geben |

Schick mir danach die Datei `antenna-test/messungen.csv`, dann schätze ich ein, wo der Rechner hin
muss und ob ein Zusatzempfänger am Deckel nötig ist.

**Was der Test zeigt und was nicht:**

- Er misst die Strecke Modul → Mac. Später sendet die Spindel an den Pi, das ist dieselbe Strecke in
  der anderen Richtung. Funk verhält sich in beide Richtungen ähnlich. Die Antenne des Pi Zero 2 W
  ist aber eher schwächer als die des Macs. Deshalb Reserve einplanen: −75 dBm oder besser.
- Die Dose ist nicht die Spindel. Die Spindel liegt schräg im Bier und sitzt etwas tiefer. Ein gutes
  Ergebnis ist ein starkes Zeichen, aber keine Garantie. Ein schlechtes Ergebnis ist dagegen ziemlich
  sicher auch später schlecht.
