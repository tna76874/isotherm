# Kameras: woran Isotherm sie erkennt und wie die Temperaturen entstehen

Diese Seite hält für jede unterstützte Kamera fest, **was der Hersteller
dokumentiert** (mit Quelle und Seite), **wie Isotherm aus den Daten der Kamera
Temperaturen macht** (mit Verweis auf den Quellcode) und **was davon nicht vom
Hersteller stammt**. Sie ist als Nachweis gedacht, wenn jemand wissen will, wie
die Werte einer Messung zustande kamen.

Alle Quellen wurden am **21.12.2026** abgerufen. Die Kurzform dieser Angaben
(Datenblattwerte, Messprinzip, Quellen) wird bei jeder Messung in
`session.json` mitgespeichert (siehe [Was jede Messung festhält](#was-jede-messung-festhält)).
Wer die Werte dort ändert, muss `crates/isotherm-server/src/cameras.rs` mit
ändern und umgekehrt.

- [Was jede Messung festhält](#was-jede-messung-festhält)
- [Gemeinsam: wie Temperaturen gespeichert werden](#gemeinsam-wie-temperaturen-gespeichert-werden)
- [TOPDON TC001](#topdon-tc001)
- [FLIR ONE (3. Generation)](#flir-one-3-generation)
- [Was Isotherm nicht korrigiert](#was-isotherm-nicht-korrigiert)
- [Quellen](#quellen)

## Was jede Messung festhält

In `session.json` jeder Messung (ab der Version nach 0.2.7) steht unter `camera`:

| Feld | Inhalt | Herkunft |
|---|---|---|
| `device`, `card`, `bus` | Gerätedatei bzw. Anschluss und der Name, unter dem das Betriebssystem die Kamera führt | Betriebssystem |
| `usb.vendor_id`, `usb.product_id` | USB-Kennung, z. B. `0bda:5830` | vom Gerät selbst (USB-Gerätedeskriptor) |
| `usb.release` | `bcdDevice`: Revisionsnummer des Geräts, wie der Hersteller sie zählt (oft Firmware-Stand) | vom Gerät selbst |
| `usb.manufacturer`, `usb.product`, `usb.serial` | Hersteller-, Produkt- und Seriennummer-Text, soweit die Kamera welche hat | vom Gerät selbst (USB-String-Deskriptoren) |
| `usb.source` | `usb`: direkt beim Gerät abgefragt (Android, Linux über usbdevfs); `sysfs`: die Kopie des Linux-Kernels (Linux mit `/dev/video*`); `windows`: nur die Kennung aus dem Gerätepfad (Windows, dort ohne Texte und Seriennummer) | – |
| `model` | Modell, woran es erkannt wurde, Datenblattwerte, Messprinzip, Quellen, Verweis auf diese Seite | `cameras.rs` (Stand dieser Seite bei der Aufnahme) |
| `module` | nur TC001 und baugleiche (`0bda:5830`), Linux und Android: was das Kameramodul beim Anschließen über sich meldet – Firmware, Teile- und Seriennummer des Moduls, Verstärkung, Emissionsgrad, reflektierte und Lufttemperatur, Transmission, Entfernung, jeweils Rohwert und umgerechnet; Fehler unter `errors`. Siehe [Einstellungen der Kamera auslesen](#einstellungen-der-kamera-auslesen) | vom Gerät selbst (Steuerbefehle, nur lesend) |
| `radiometry` | nur FLIR ONE: die Umrechnungsformel mit allen Konstanten | `isotherm-core/src/flirone.rs` |

Außerdem: `raw_to_celsius` (die Umrechnung der gespeicherten Werte, immer
`raw / 64 - 273.15`), `device` (womit aufgenommen wurde: Geräte-ID, Name,
Person, Betriebssystem, Isotherm-Version) und bei Ausschnitten `excerpt`
(aus welcher Messung, welcher Zeitraum, welche Bilder).

In der Auswertung zeigt die Zeile unter dem Namen der Messung das Modell
(📷); mit der Maus darauf erscheinen USB-Kennung, Seriennummer, Genauigkeit
und Messprinzip.

**Wichtig:** `usb` stammt vom Gerät und ist belastbar. `model` ist eine
Zuordnung von Isotherm anhand von USB-Kennung und Bildformat; bei
baugleichen Kameras verschiedener Marken (siehe TC001) kann sie nicht sicher
sein. Das steht dann in `model.identification_note`.

Messungen aus älteren Versionen haben nur `device`, `card` und `bus`.

## Gemeinsam: wie Temperaturen gespeichert werden

Alle Kameras landen im selben Format: je Bildpunkt ein 16-Bit-Wert in
**1/64 Kelvin**, also

```
°C = Wert / 64 − 273,15
```

(`isotherm-core/src/lib.rs`: `RAW_PER_KELVIN = 64`, `raw_to_celsius`). Die
Bilder werden verlustfrei gespeichert (`frames.isr`, Format in
`isotherm-core/src/record.rs`); die Auswertung, der Export für Python
(`isotherm export`) und `frames.csv` rechnen alle mit dieser Formel. Eine
Auflösung von 1/64 K ≈ 0,016 K ist feiner als jede der Kameras misst.

Die [Halo-Korrektur](../README.md#halo-korrektur) ist eine eigene Korrektur
von Isotherm (nicht vom Hersteller). Sie verändert die gespeicherten Bilder
nicht, sondern wird mitgespeichert (`flatfield-<seq>.bin`, `flatfields` in
`session.json`) und in der Auswertung angewendet, abschaltbar.

## TOPDON TC001

### Erkennung

| Merkmal | Wert |
|---|---|
| USB-Kennung | `0bda:5830` |
| Bildformat | UVC, YUYV, 256 × 384 Bildpunkte bei 25 Bildern/s |
| `model.id` | `topdon-tc001` |

Isotherm ordnet **jede** UVC-Kamera mit diesem Bildformat dem TC001 zu. Die
Kennung `0bda:5830` und das Format haben aber auch Kameras anderer Marken mit
demselben Wärmebildmodul, etwa die InfiRay P2 Pro (EEVblog-Forum, Quelle [T5]).
Welches Gerät es genau war, zeigen `usb.manufacturer`, `usb.product` und
`usb.serial` (was das Gerät über sich sagt).

### Herstellerangaben

Aus dem Datenblatt **TC001 Product Profile V2** [T1] und der
**TOPDON Knowledge Base** [T2]:

| Angabe | Wert | Quelle |
|---|---|---|
| Spektralbereich | 8–14 µm | [T1] S. 4 („Spectral Range 8~14μm“) |
| Auflösung (Wärmebild) | 256 × 192 | [T1] S. 4 |
| Pixelgröße | 12 µm | [T1] S. 4 |
| NETD | < 40 mK @ 25 °C, F#1.0, 25 Hz | [T1] S. 4 |
| Bildrate | 25 Hz | [T1] S. 4 |
| Objekttemperatur | −20 … 150 °C und 150 … 550 °C | [T1] S. 4 („Object Temperature Range -20~150°C, 150°C~550°C“) |
| Genauigkeit | „Maximum Temperature Variance of 2℃“; Fußnote: Fehler „less than ±1.8°F (1ºC) when the target temperature is below 212°F (100ºC)“ | [T1] S. 4 |
| Genauigkeit | „±3.6ºF (2ºC) or 2% of max temperature“ | [T1] S. 7 |
| Genauigkeit | „temperature resolution of the TC001 is ±2%“; Einflüsse: Emissionsgrad, Umgebungs- und Lufttemperatur, Transmission, Entfernung | [T1] S. 18 (FAQ); [T2] 1.45 |
| Sichtfeld | 56,0° × 42,2° (diagonal 71,3°) | [T2] 1.15 |
| Messentfernung | „effective temperature measurement distance is within 5m“; Entfernungskorrektur bis 5 m | [T2] 1.44, 1.8; [T1] S. 16 |
| Emissionsgrad | 0 … 1,0 einstellbar (in der TOPDON-App) | [T2] 1.42 |
| Shutter | automatisch, regelmäßige interne Kalibrierung („periodic internal temperature calibration“) | [T1] S. 17; [T2] 1.20 |
| Leistungsaufnahme | 0,35 W | [T1] S. 10 |
| Größe, Gewicht | 71 × 42 × 14 mm, 30 g | [T1] S. 4 |

Die drei Genauigkeitsangaben des Herstellers unterscheiden sich in der
Formulierung. Isotherm gibt in `model.datasheet.accuracy` zusammengefasst an:
±2 °C oder ±2 %, unter 100 °C laut Datenblatt < ±1 °C.

Einen Detektortyp (z. B. VOx) nennt das Datenblatt nicht. Ein
Wärmebildmodul mit denselben Kenndaten (256 × 192, 12 µm, 8–14 µm) ist das
InfiRay Tiny1-C (VOx, NETD < 50 mK) [T6]. Das SDK-Dokument von TOPDON nennt
„Tiny1c“ als Modul [T7] S. 3, ohne den TC001 ausdrücklich zuzuordnen.

### Wie die Temperaturen entstehen

1. **In der Kamera.** Die Kamera rechnet die gemessene Strahlung selbst in
   Temperaturen um, mit ihrer Werkskalibrierung (und einer etwaigen
   Nachkalibrierung). Die Rechnung selbst ist nicht dokumentiert; welche
   Parameter es gibt und wo korrigiert wird, steht unter
   [Grenzen](#grenzen) [T8]. Isotherm sendet der Kamera **keine Befehle**
   (kein Emissionsgrad, keine Entfernung, kein Umschalten des Messbereichs);
   sie arbeitet mit dem, was in ihr gespeichert ist.
2. **Übertragung.** Die Kamera meldet sich als gewöhnliche USB-Videokamera
   (UVC) und schickt Bilder mit 256 × 384 Bildpunkten im Format YUYV, also
   2 Byte je Bildpunkt (196 608 Byte je Bild). Die **obere Hälfte** ist das
   fertige Graustufenbild zur Anzeige, die **untere Hälfte** (256 × 192)
   enthält je Bildpunkt einen 16-Bit-Wert (Little-Endian) in 1/64 Kelvin.
3. **In Isotherm.** `ThermalFrame::from_uvc` (`isotherm-core/src/lib.rs`)
   nimmt genau diese untere Hälfte unverändert als Rohwert und speichert sie.
   °C = Wert / 64 − 273,15. Isotherm rechnet nichts um, glättet nichts und
   ändert die Werte nicht.

**Vom Hersteller dokumentiert** ist Schritt 2 im *Android Development
Document* des TOPDON-SDK [T7]: „cameraWidth: 256, cameraHeight: 384, infrared
+ temperature“ (S. 5, Tabelle S. 14) und die Umrechnung
`(temperature[i*2] + (temperature[i*2+1] << 8)) / 64 - 273.15` (S. 8). Das
Dokument ist ein allgemeines SDK-Handbuch („Falcon Android SDK“, Bibliotheken
`libirxxx`), nennt den TC001 nicht beim Namen, aber das Modul („Tiny1c“, S. 3).
Das SDK selbst stammt vom Modulhersteller InfiSense (InfiRay; Java-Pakete
`com.infisense.iruvc`, Produkttypen `TINY1C`, `P2` u. a.) [T8]; das erklärt,
warum TC001 und InfiRay P2 Pro gleich arbeiten.
Dieselbe Umrechnung nutzt schon vorher die Community: PyThermalCamera
[T3] liest so die Temperatur (sinngemäß: `imdata,thdata = np.array_split(frame, 2)`;
`rawtemp = hi + lo*256`; `temp = (rawtemp/64) - 273.15`, Datei
`src/tc001v4.2.py`) und nennt als Herkunft die Arbeit von LeoDJ im
EEVblog-Forum [T4] und P2Pro-Viewer [T5]. Isotherm nutzt dieselbe Umrechnung;
Prüfen lässt sie sich mit einem Gegenstand bekannter Temperatur (z. B.
Eiswasser, ca. 0 °C).

### Grenzen

- Genauigkeit siehe Tabelle; mehr als der Hersteller angibt, kann Isotherm
  nicht liefern.
- Emissionsgrad und Entfernung lassen sich in Isotherm nicht einstellen
  (siehe oben). Für Oberflächen mit niedrigem Emissionsgrad (Metall, Glas
  schräg) sind die Werte zu niedrig bzw. zeigen Spiegelungen.
- Die beiden Messbereiche sind laut SDK hohe und niedrige Verstärkung („high
  gain“/„low gain“); die Hersteller-Software schaltet per Befehl um und
  schützt vor Überbelichtung ab 150 °C (hohe) bzw. 550 °C (niedrige
  Verstärkung) [T7] S. 11, S. 13. Isotherm schaltet nicht um, und welche
  Verstärkung aktiv ist, steht nicht im Bild. Werte über 150 °C nur mit
  Vorsicht verwenden.
- **Emissionsgrad, Umgebung, Entfernung.** Laut API-Dokumentation des SDK
  [T8] hat die Firmware des Moduls dafür Parameter (`TPD_PROP_EMS`
  Emissionsgrad in 1/128, `TPD_PROP_TU` reflektierte und `TPD_PROP_TA`
  Lufttemperatur in Kelvin, `TPD_PROP_TAU` Transmission in 1/128,
  `TPD_PROP_DISTANCE`; `CommonParams.PropTPDParams.html`). Sie gelten je
  Verstärkung getrennt, werden nur mit `saveSpiConfig(SPI_MOD_CFG_PROPERTY_PAGE)`
  dauerhaft gespeichert, und die Korrektur im Modul „kann abgeschaltet sein“.
  Für Module des Typs `USB_IR_256_384` gilt: „固件版本>=3.05中，去除了机芯中距离修正和环境修正“
  (ab Firmware 3.05 sind Entfernungs- und Umgebungskorrektur aus dem Modul
  entfernt; `IRCMD.html`, `setPropTPDParams`). Dann korrigiert nur noch die
  App in Software (`IRUtils.temperatureCorrection` mit Emissionsgrad,
  Luft- und reflektierter Temperatur, Entfernung, Luftfeuchte und einer
  Transmissionstabelle; `IRUtils.html`). Die Entfernung wirkt beim Tiny1c
  laut Doku im Modul gar nicht („tinyc发过去不起作用“).
  **Folge für Isotherm:** Welche Korrektur in den gespeicherten Werten
  steckt, hängt von Firmware-Stand und den in der Kamera gespeicherten
  Parametern ab. Isotherm ändert nichts daran, liest aber beides beim
  Anschließen aus und speichert es unter `camera.module` (siehe unten).
  Bei aktueller Firmware sind die Werte ohne Korrektur für Emissionsgrad und
  Umgebung, und Werte der TOPDON-App können davon abweichen.
- **Nachkalibrierung in der Kamera.** Das SDK erlaubt eine Ein- und
  Zweipunkt-Nachkalibrierung mit Schwarzstrahler, die in der Kamera
  gespeichert wird (`setTPDKtBtRecal1Point`, `setTPDKtBtRecal2Point`,
  `IRCMD.html`). Ob eine Kamera so verändert wurde, sieht Isotherm nicht.
- Die Kamera kalibriert sich von Zeit zu Zeit mit ihrem Shutter. Ob sie
  währenddessen gültige Werte liefert, meldet sie nicht; Isotherm speichert
  die Bilder wie geliefert.

### Einstellungen der Kamera auslesen

**Stand: vorbereitet, mit einer echten Kamera noch nicht geprüft.**

Beim Anschließen schickt Isotherm dem Modul einige **Lesebefehle**
(`crates/isotherm-server/src/infiray.rs`). Einen Befehl zum Setzen gibt es im
Code nicht; ein Test prüft das. Gelesen wird:

| Schlüssel in `camera.module` | Befehl | Bedeutung |
|---|---|---|
| `info.chip_id` … `info.serial_number` | `0x8405` (get_device_info), Typ 0–7 | Chip-ID, Firmware-Datum, Qualifikation, `ir_info` (laut SDK die Firmware-Version), Projekt, Firmware-Build, Teile- und Seriennummer des Moduls (als Text, wenn lesbar, immer auch hex) |
| `info.sensor_vtemp`, `info.shutter_vtemp` | `0x8b0d`, `0x840c` | Temperatur des Sensors (FPA) und des Shutters, nur Rohwert: Einheit nicht dokumentiert |
| `settings.shutter.*` | `0x8214` (prop_auto_shutter_params), 0, 1, 2, 6 | automatischer Shutter an/aus, kürzester, längster und fester Abstand in s |
| `settings.gain` | `0x8514` (prop_tpd_params), 5 | Verstärkung: `high` (kleiner Messbereich) oder `low` |
| `settings.emissivity` | `0x8514`, 3 | Emissionsgrad, Rohwert/128 |
| `settings.reflected_temperature` | `0x8514`, 1 | reflektierte Temperatur, Rohwert in K |
| `settings.air_temperature` | `0x8514`, 2 | Lufttemperatur, Rohwert in K |
| `settings.transmission` | `0x8514`, 4 | Transmission der Luft, Rohwert/128 |
| `settings.distance` | `0x8514`, 0 | Entfernung, Rohwert/128 m |

Woher das stammt: TOPDON und InfiSense beschreiben das USB-Protokoll nicht.
Die Befehle stehen aber in der kompilierten Bibliothek des SDK [T8]:
`jni/x86_64/libircmd.so` in `libusbirsdk_1.3.7_23051019_standard.aar`.
Sie wurde nur gelesen (disassembliert mit `objdump`), nicht ausgeführt.
Daraus, je Funktion:

| Funktion in `libircmd.so` | was dort steht |
|---|---|
| `check_access_done` | Status: Vendor-Request `0xC1/0x44`, Wert `0x78`, Register `0x200`, 1 Byte, bis zu 1000 Versuche; Bit 0 = beschäftigt, Bit 0 und 1 frei = fertig, Bit 1 mit einem der Bits 2–7 = Fehler |
| `getPropTPDParams` | `0x41/0x45` an `0x9d00`: `14 85 00 <Nr> 00 00 00 00`, dann an `0x1d08`: `00 00 00 00 00 00 00 02`; Status abwarten; 2 Byte aus `0x1d10`, Byte-Reihenfolge getauscht (big-endian) |
| `…_get_1device_1info` | an `0x1d00`: `05 84 <Typ> 00 00 00 00 <Länge>`; Antwort aus `0x1d08`; Längen aus der Tabelle bei `0x107f8`: 8, 8, 8, 26, 4, 50, 48, 16 – für Typ 8 (Sensor-ID) keine, darum nicht gelesen |
| `…_cur_1vtemp_1get`, `…_shutter_1vtemp_1get` | an `0x1d00`: `0d 8b …` bzw. `0c 84 …`, Länge 2; Antwort big-endian |
| `…_get_1prop_1auto_1shutter_1params` | wie `getPropTPDParams`, Code `0x8214` |

Die Nummern der Parameter (`TPD_PROP_DISTANCE` = 0 … `TPD_PROP_GAIN_SEL` = 5,
`DEV_INFO_*` = 0–8, Shutter-Parameter 0–12) stehen in den Enums in
`classes.jar` derselben Datei. `IRCMD.getDeviceInfo` reicht sie für
`USB_IR_256_384` unverändert an `LibIRCMD.get_device_info` weiter. Unabhängig
davon hat P2Pro-Viewer [T5] dieselben Befehle per USB-Mitschnitt der
InfiRay-App für die baugleiche P2 Pro ermittelt. Beides stimmt überein,
außer bei der Statusprüfung, wo Isotherm dem SDK folgt.

**Offene Punkte, vor einem Nachweis zu prüfen:**

- Ob der TC001 so antwortet wie die P2 Pro. Wenn nicht, steht unter
  `errors` der Grund (z. B. Zeitüberschreitung), die Aufnahme läuft trotzdem.
- Die Einheiten: Die Bibliothek gibt nur den Rohwert zurück, umgerechnet
  wird erst in der App. Die SDK-Doku [T8] nennt 1/128 für Emissionsgrad und
  Transmission und 128 = 1 m für die Entfernung, P2Pro-Viewer [T5] 1/127 und
  1/163,835 m. Isotherm rechnet nach der SDK-Doku und speichert immer auch
  den Rohwert. Für Sensor- und Shuttertemperatur ist keine Einheit
  dokumentiert.
- Die Parameter gelten je Verstärkung; gelesen werden die der aktuellen.
- Ab Firmware 3.05 sind die Parameter nur gespeichert, aber im Modul nicht
  mehr angewandt [T8]. Die Firmware-Version steht in
  `info.fw_build_version`.
- Unter Windows wird nicht gelesen (kein direkter USB-Zugriff). Unter Linux
  mit `/dev/video*` braucht es Schreibrechte auf `/dev/bus/usb/…`, also die
  udev-Regel der Installation.

**So prüfen:** Kamera anschließen, kurze Messung aufnehmen, dann
`session.json` öffnen (oder in der Auswertung mit der Maus auf 📷 zeigen).
Zum Gegenprüfen in der TOPDON-App einen auffälligen Emissionsgrad
einstellen (z. B. 0,50); zeigt Isotherm danach `settings.emissivity` ≈ 0,5,
sind Protokoll und Einheit bestätigt. Ob die TOPDON-App den Wert in der
Kamera speichert, zeigt sich dabei ebenfalls.

## FLIR ONE (3. Generation)

### Erkennung

| Merkmal | Wert |
|---|---|
| USB-Kennung | `09cb:1996` (FLIR Systems) |
| Anschluss | kein UVC: eigenes USB-Protokoll, Isotherm liest Wärmebild, Telemetrie, Statusmeldungen und das Sichtbild direkt (`isotherm-server/src/flirone.rs`) |
| `model.id` | `flir-one-gen3` |

Welche Bauform (Android USB-C, iOS) und welches Exemplar, zeigen `usb.product`
und `usb.serial`.

### Herstellerangaben

Aus dem **FLIR ONE Gen 3 Datasheet** [F1] (ohne Seitenzahlen) und dem **FLIR Lepton with Radiometry Datasheet**
500-0763-01-09 Rev 110 [F2] für den eingebauten Sensor:

| Angabe | Wert | Quelle |
|---|---|---|
| Wärmebild | 80 × 60 | [F1]; [F2] S. 10 |
| Sichtbild | 1440 × 1080 | [F1] |
| Detektor | ungekühlter VOx-Mikrobolometer, 17 µm, 8–14 µm | [F2] S. 10; [F1] |
| Objekttemperatur | −20 … 120 °C | [F1] |
| Genauigkeit | „±3°C or ±5%, typical Percent of the difference between ambient and scene temperature. Applicable 60s after start-up when the unit is within 15 °C – 35 °C and the scene is within 5 °C – 120 °C.“ | [F1] |
| Genauigkeit des Sensors | „Greater of +/-5degC or 5% (typical)“ (hohe Verstärkung) | [F2] S. 10; Bedingungen S. 36 (§ 7.5.3), S. 37 (Tabelle 7) |
| Betriebstemperatur | 0 … 35 °C | [F1] |
| Bildrate | 8,7 Hz | [F1] |
| Sichtfeld | 50° ± 1° × 38° ± 1° | [F1] |
| Fokus | fest, 15 cm … ∞ | [F1] |
| Thermische Empfindlichkeit | MRDT 150 mK; Sensor NETD < 50 mK | [F1]; [F2] S. 10 |
| Emissionsgrad (FLIR-App) | Matt 95 %, halbmatt 80 %, halbglänzend 60 %, glänzend 30 %; reflektierte Temperatur 22 °C | [F1] |
| Shutter / Abgleich (FFC) | automatisch beim Start, alle 3 min oder bei mehr als 1,5 °C Temperaturänderung; währenddessen keine gültigen Messwerte | [F2] S. 23, S. 24 |

### Wie die Temperaturen entstehen

Die FLIR ONE liefert keine Temperaturen, sondern **14-Bit-Zählwerte** der
Strahlung und dazu je Bild drei **Telemetriezeilen** des Lepton-Sensors
[F2] S. 28–32. Isotherm rechnet so um
(`isotherm-core/src/flirone.rs`, `Planck`, `Radiometry`):

1. **Planck-Kurve.** Für jeden Bildpunkt

   ```
   S = 4 · Zählwert                         (14 Bit → 16-Bit-Skala von FLIR)
   T = B / ln( R1 / (R2 · (S + O + dO)) + F )   in Kelvin
   R1 = 16495,186   R2 = 0,011747577   B = 1426,9   F = 1   O = −1835
   ```

   Das ist die Form, in der FLIR seine Kalibrierung in die radiometrischen
   JPEG-Bilder schreibt (Tags PlanckR1, PlanckB, PlanckF, PlanckO, PlanckR2,
   ExifTool [F3]; Formel wie Thermimage `raw2temp` [F5]). Die fünf Werte sind
   die einer FLIR ONE Gen 3, ausgelesen aus deren Bildern (ExifTool-Forum,
   Thema 16514 [F4]). Der Faktor 4 und die Planck-Form für die FLIR ONE
   stammen aus dem EEVblog-Forum [F6].
2. **Abgleich mit der Messung der Kamera.** Der Lepton berechnet selbst,
   mit seiner Werkskalibrierung, die Temperatur eines kleinen Messfelds
   (*Spotmeter*): Telemetrie Zeile C, Wörter 50–53 (Mittel, Maximum,
   Minimum in Kelvin × 100, Anzahl) und 54–57 (Lage des Felds) [F2] S. 28–32;
   standardmäßig 2 × 2 Bildpunkte in der Bildmitte [F2] S. 45–46. Isotherm wählt den
   Zusatz `dO` so, dass der Mittelwert der Zählwerte in diesem Feld genau
   die Spotmeter-Temperatur ergibt (`Radiometry::spot_offset`), geglättet
   über die Bilder (jedes neue Bild mit Gewicht 0,1). Die Kurve sorgt für die
   Abstände zwischen warm und kalt, der Spotmeter für den absoluten Wert.
3. **Emissionsgrad 1.** Der Spotmeter rechnet mit dem Emissionsgrad aus
   Telemetrie Zeile B, Wort 19 (8192 = 1,0) [F2] S. 28–32, S. 34; bei der FLIR
   ONE steht dort 1,0. Die Werte sind also **Strahlungstemperaturen eines
   schwarzen Körpers**, ohne Korrektur für Emissionsgrad, Reflexion oder Luft.
4. **Abgleich (FFC) ausgelassen.** Während der Shutter geschlossen ist
   (Status nicht „ON“), sind die Werte ungültig [F2] S. 24; diese Bilder
   werden weder angezeigt noch gespeichert.
5. **Speichern.** T wird in 1/64 K umgerechnet und wie bei jeder Kamera in
   `frames.isr` gespeichert.

**Zum Nachrechnen** speichert Isotherm mit:

- `flirone.isr`: die Zählwerte jedes gespeicherten Bildes, unverändert;
- `flirone.jsonl`, je Bild: `offset` (das verwendete dO), `spot_c` (was der
  Lepton gemessen hat), `spot_conv_c` (was die Umrechnung dort ergibt),
  `fpa_c` (Sensortemperatur, Zeile A Wort 24), `housing_c` (Gehäuse, Zeile A
  Wort 26), `shutter_c`, `ffc_state`;
- `camera.radiometry` in `session.json`: die Formel mit allen Konstanten.

Geprüft mit einer Aufnahme (73 Bilder): Mit diesen Konstanten trifft die Kurve
den Spotmeter über 25–36 °C auf ±0,03 K (Test
`converted_frame_agrees_with_the_spot_meter` in `flirone.rs`). Das prüft die
Form der Kurve gegen die Kamera, nicht die absolute Genauigkeit; die ist die
des Lepton (±5 °C bzw. 5 %, siehe Tabelle).

**Nicht von FLIR dokumentiert** sind das USB-Protokoll der FLIR ONE, die
Planck-Konstanten der Gen 3 (aus der Community, aus FLIRs eigenen Bildern
ausgelesen) und die Verankerung am Spotmeter (Verfahren von Isotherm). Vom
Hersteller dokumentiert sind die Telemetrie, der Spotmeter, der Emissionsgrad
im Spotmeter und das FFC-Verhalten des Lepton [F2].

### Grenzen

- Genauigkeit: die des Lepton (±5 °C oder 5 %), für die FLIR ONE ±3 °C oder
  ±5 % unter den genannten Bedingungen; nicht in den ersten 60 s nach dem
  Einschalten, Gerät 15–35 °C.
- Emissionsgrad fest 1 (siehe oben).
- Die Konstanten gelten für die Gen 3. Andere Generationen (Gen 2, Pro) haben
  andere Werte; mit denen der Gen 2 läge die Kurve fast 5 K daneben.

## Was Isotherm nicht korrigiert

Für beide Kameras gilt: Isotherm speichert, was die Kamera misst, und
korrigiert **nicht** für Emissionsgrad, reflektierte Strahlung, Luft
(Feuchte, Entfernung) oder Fenster. Werte sind damit Oberflächen- bzw.
Strahlungstemperaturen im Sinne der Kamera. Wer Messungen nach einer Norm
(z. B. EN 13187, Thermografie an Gebäuden) dokumentieren muss, braucht diese
Angaben zusätzlich, z. B. als Notiz zur Messung.

## Quellen

Abgerufen am 21.12.2026.

**TOPDON TC001**

- [T1] TOPDON: *TC001 Product Profile V2* (Datenblatt, PDF).
  <https://web-file.topdon.com/topdon-web/information_download/TC001-Product-Profile-V2.pdf>
- [T2] TOPDON Knowledge Base: *Portable Thermal Imager* (FAQ zum TC001, Abschnitte 1.8, 1.15, 1.16, 1.20, 1.42, 1.44, 1.45).
  <https://service.topdon.com/portal/en/kb/articles/portable-thermal-imager>
- [T3] Les Wright: *PyThermalCamera*, Datei `src/tc001v4.2.py` (Community).
  <https://github.com/leswright1977/PyThermalCamera>
- [T4] EEVblog-Forum: *InfiRay and their P2 Pro discussion* (Beiträge von LeoDJ; Community).
  <https://www.eevblog.com/forum/thermal-imaging/infiray-and-their-p2-pro-discussion/200/>
- [T5] LeoDJ: *P2Pro-Viewer* (Community; MIT-Lizenz). Für das Auslesen der Kamera: `P2Pro/P2Pro_cmd.py`, Commit `2388728` (28.07.2023), USB-Steuerbefehle des InfiRay-Moduls aus einem USB-Mitschnitt.
  <https://github.com/LeoDJ/P2Pro-Viewer>
- [T7] TOPDON Technology: *Android Development Document (English Version 20231110)*, im Repository *Thermal* („Thermal SDK Document“, MIT-Lizenz) – S. 3 (Modul Tiny1c), S. 5 und S. 14 (Bildformate), S. 6 und S. 10 (LibIRTemp, Nachkorrektur), S. 8 (Umrechnung), S. 11 und S. 13 (Verstärkung, Überbelichtung).
  <https://github.com/TopdonTechnology/Thermal/blob/main/Android%20Development%20Document%20(English%20Version%2020231110).pdf>, <https://github.com/TopdonTechnology/Thermal>
- [T8] TOPDON Technology / InfiSense: *ANDROID_SDK_USB_IR_1.3.7.zip* im selben Repository (Commit `13e25f9`, 12.12.2023): API-Dokumentation `doc/com/infisense/iruvc/ircmd/IRCMD.html` (`setPropTPDParams`, `getPropTPDParams`, `setTPDKtBtRecal1Point`), `doc/com/infisense/iruvc/ircmd/IRUtils.html` (`temperatureCorrection`), `doc/com/infisense/iruvc/utils/CommonParams.PropTPDParams.html`, Beispiel `libir_sample/usbir/README.md` und `.../view/PopupOthers.java`; Bibliothek `libir_sdk_release/libusbirsdk_1.3.7_23051019_standard.aar` (darin `jni/x86_64/libircmd.so` und `classes.jar`, nur gelesen). Die Kalibrieranleitungen unter `User calibration instructions/` sind verschlüsselt und nicht lesbar.
  <https://github.com/TopdonTechnology/Thermal/blob/main/ANDROID_SDK_USB_IR_1.3.7.zip>
- [T6] InfiRay: Produktseite *Tiny1-C* (Wärmebildmodul; Zuordnung zum TC001 nicht bestätigt).
  <https://www.infiray.com/>

**FLIR ONE (3. Generation)**

- [F1] FLIR: *FLIR ONE Gen 3 Datasheet* (PDF, erzeugt 13.02.2026).
  <https://flir.netx.net/file/asset/5654/original/attachment>; Produktseite <http://www.flir.com/products/FLIR-ONE-Gen-3>
- [F2] FLIR: *FLIR Lepton® with Radiometry Engineering Datasheet*, Dokument 500-0763-01-09, Rev. 110.
  <https://cdn.sparkfun.com/assets/8/b/a/2/d/lepton-engineering-datasheet---with-radiometry.pdf>
- [F3] Phil Harvey: *ExifTool – FLIR Tags* (Planck-Tags).
  <https://exiftool.org/TagNames/FLIR.html>
- [F4] ExifTool-Forum, Thema 16514 (Planck-Werte einer FLIR ONE Gen 3; Community; am Abrufdatum nicht erreichbar, zuvor in der README zitiert).
  <https://exiftool.org/forum/index.php?topic=16514.0>
- [F5] Glenn J. Tattersall: *Thermimage* (R-Paket), Funktion `raw2temp`.
  <https://rdrr.io/cran/Thermimage/man/raw2temp.html>
- [F6] EEVblog-Forum: *Question about FLIR One for Android* (USB-Protokoll, Planck-Form, Faktor 4; Community); USB-Protokoll außerdem nach fnoop/flirone-v4l2.
  <http://www.eevblog.com/forum/thermal-imaging/question-about-flir-one-for-android/>,
  <https://github.com/fnoop/flirone-v4l2>
