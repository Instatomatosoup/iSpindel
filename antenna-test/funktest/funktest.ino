// Funktest für das Funkmodul der iSpindel (Wemos D1 mini / ESP8266).
//
// Das Modul spannt ein eigenes WLAN "Funktest" auf. Der Mac verbindet sich damit
// und misst die Signalstärke (Skript ../messen.sh). So lässt sich prüfen, ob das
// Signal aus dem geschlossenen Edelstahltank herauskommt, bevor Hardware gekauft wird.
//
// Die eingebaute LED blinkt im Sekundentakt, solange das Programm läuft.
// http://192.168.4.1/ zeigt Laufzeit und verbundene Geräte.
//
// Achtung: Das Hochladen überschreibt eine vorhandene iSpindel-Firmware. Die muss
// danach für den echten Einsatz wieder aufgespielt werden.

#include <ESP8266WiFi.h>
#include <ESP8266WebServer.h>

const char* SSID = "Funktest";
const char* PASSWORD = "funktest123";  // mindestens 8 Zeichen
const int CHANNEL = 6;                 // 2,4 GHz, wie später das WLAN des Pi

ESP8266WebServer server(80);
unsigned long requests = 0;

void handleRoot() {
  requests++;
  String text = "Funktest laeuft seit ";
  text += String(millis() / 1000);
  text += " s\nverbundene Geraete: ";
  text += String(WiFi.softAPgetStationNum());
  text += "\nAbrufe: ";
  text += String(requests);
  text += "\n";
  server.send(200, "text/plain", text);
}

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
  delay(200);

  WiFi.mode(WIFI_AP);
  // Volle Sendeleistung (20,5 dBm), wie die Spindel sie standardmäßig nutzt
  WiFi.setOutputPower(20.5);
  bool ok = WiFi.softAP(SSID, PASSWORD, CHANNEL);

  server.on("/", handleRoot);
  server.begin();

  Serial.println();
  Serial.printf("WLAN \"%s\" %s, Adresse %s\n", SSID, ok ? "gestartet" : "FEHLER",
                WiFi.softAPIP().toString().c_str());
}

void loop() {
  server.handleClient();
  // LED blinkt im Sekundentakt (beim Wemos leuchtet sie bei LOW)
  digitalWrite(LED_BUILTIN, (millis() / 500) % 2 ? HIGH : LOW);
}
