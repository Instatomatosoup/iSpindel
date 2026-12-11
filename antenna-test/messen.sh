#!/bin/bash
# Misst alle paar Sekunden die Signalstärke des WLANs "Funktest" und die
# Ping-Verluste zum Funkmodul. Schreibt alles zusätzlich in messungen.csv.
#
# Aufruf: ./messen.sh "im Tank, unter dem Stopfen"
# Beenden mit Ctrl-C. Für jede Position neu starten, mit passender Bezeichnung.

LABEL="${1:-ohne Bezeichnung}"
CSV="$(cd "$(dirname "$0")" && pwd)/messungen.csv"
MODUL="192.168.4.1"

[ -f "$CSV" ] || echo "zeit;ort;signal_dbm;rauschen_dbm;ping_verlust_prozent" > "$CSV"
echo "Messe: $LABEL  (Beenden mit Ctrl-C)"
echo "Ergebnisse auch in: $CSV"

while true; do
  zeit=$(date +%H:%M:%S)
  # Nur messen, wenn der Mac wirklich im WLAN des Funkmoduls ist (Adresse 192.168.4.x).
  # Sonst würde die Signalstärke eines anderen WLANs gemessen.
  ip=$(ipconfig getifaddr en0)
  if [[ "$ip" != 192.168.4.* ]]; then
    echo "$zeit  NICHT mit \"Funktest\" verbunden (Adresse: ${ip:-keine})"
    echo "$zeit;$LABEL;;;100" >> "$CSV"
    sleep 5
    continue
  fi
  zeile=$(system_profiler SPAirPortDataType 2>/dev/null | grep -m1 "Signal / Noise")
  signal=$(echo "$zeile" | sed -E 's/.*: (-?[0-9]+) dBm \/ (-?[0-9]+) dBm.*/\1/')
  rauschen=$(echo "$zeile" | sed -E 's/.*: (-?[0-9]+) dBm \/ (-?[0-9]+) dBm.*/\2/')
  verlust=$(ping -c 3 -t 5 "$MODUL" 2>/dev/null | grep -Eo '[0-9.]+% packet loss' | cut -d% -f1)
  verlust=${verlust:-100}
  echo "$zeit  Signal ${signal} dBm  (Rauschen ${rauschen} dBm)  Ping-Verlust ${verlust} %"
  echo "$zeit;$LABEL;$signal;$rauschen;$verlust" >> "$CSV"
  sleep 2
done
