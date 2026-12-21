# Isotherm

Wärmebild für 256×192-UVC-Wärmebildkameras (USB-ID `0bda:5830`) und die
FLIR ONE Gen 3 (`09cb:1996`, [siehe unten](#flir-one)): live ansehen,
Messungen aufnehmen und auswerten – im Browser, als Desktop-App, als
Android-App. Dazu ein **Wärmespiel**: Bewegungsspiele für Kinder und
Erwachsene vor der Kamera, bedient nur mit der warmen Hand.

| | |
|---|---|
| **Mess-App** | Live-Bild mit Paletten, Min/Max, Messpunkten und Vollbild · verlustfreie Aufnahme aller Rohdaten mit Markierungen · Auswertung mit Zeitverlauf, Messpunkten/-feldern, Objektverfolgung, CSV · Abgleich mit der eigenen Nextcloud · Halo-Korrektur |
| **Wärmespiel** | 5 Minispiele, 1 oder 2 Spieler, Bedienung über „Wärme-Knöpfe“ – Kamera aufstellen, fertig |
| **Plattformen** | Linux x86_64 (auch als Flatpak), Raspberry Pi mit 64-Bit-System (arm64), Windows 10/11, Android 8+ |

<p>
  <img src="docs/bilder/handy-live.png" height="360" alt="Aufnehmen am Handy">
  <img src="docs/bilder/pc-auswertung.png" height="360" alt="Auswertung am PC">
</p>

Mehr Bilder: [docs/](docs/README.md) (künstliche Beispieldaten).

## Installieren

### Android (mit Obtainium)

Die App wird bei jedem Release automatisch gebaut und auf GitHub veröffentlicht.
[Obtainium](https://github.com/ImranR98/Obtainium) installiert sie von dort und
hält sie aktuell.

1. **Obtainium** installieren (von [F-Droid](https://f-droid.org/packages/dev.imranr.obtainium.fdroid/)
   oder den [Obtainium-Releases](https://github.com/ImranR98/Obtainium/releases)).
2. In Obtainium **„App hinzufügen“** antippen und als URL
   `https://github.com/tna76874/isotherm` eintragen
   (oder auf dem Handy diesen Link öffnen: `obtainium://add/https://github.com/tna76874/isotherm`).
3. **„Hinzufügen“**, dann **„Installieren“**. Beim ersten Mal fragt Android, ob
   Obtainium Apps installieren darf – erlauben.
4. Updates: Obtainium prüft regelmäßig auf neue Releases und meldet sie; ein
   Tipp auf „Aktualisieren“ genügt.

Beim ersten Start zeigt die App die **Freigaben**: USB-Wärmebildkamera, Kamera
des Handys (Kamerabild unter dem Wärmebild), Standort (GPS-Ort für Messungen),
Dateien und Benachrichtigungen – jeweils mit Zustand und Knopf „Freigeben“. Hat
man eine Frage zweimal abgelehnt, zeigt Android keinen Dialog mehr; der Knopf
öffnet dann die App-Einstellungen. Später erreichbar über „Freigaben“ im Hinweis
„Keine Kamera“.

Kamera anschließen: mit einem **USB-C-OTG-Adapter** einstecken. Android fragt
„Isotherm öffnen, wenn die Kamera angeschlossen ist?“ – **„Immer“** ankreuzen,
dann entfällt die Frage künftig. Die App startet einen kleinen Server auf dem
Handy und zeigt dieselbe Oberfläche wie am PC. Aufnahmen laufen auch bei
ausgeschaltetem Bildschirm weiter (Hinweis in der Benachrichtigungsleiste,
dort auch „Beenden“). Messungen liegen mit der Freigabe „Dateien“ unter
`Dokumente/Isotherm` (bisherige Messungen werden beim nächsten Start dorthin
verschoben), sonst unter `Android/data/io.github.tna76874.isotherm/files/data`;
Rohdaten, CSV und Fotos
landen über die Download-Knöpfe in `Download/Isotherm`.

> Optional: In Obtainium unter *Einstellungen* ein GitHub-Token eintragen, falls
> viele Apps von GitHub geprüft werden (GitHub begrenzt anonyme Abfragen).

### Linux als Flatpak (PC, Laptop) – mit automatischen Updates

Einmal einrichten, danach kommen neue Versionen von selbst. Ein Terminal
öffnen und die drei Befehle der Reihe nach hineinkopieren (jeweils Enter):

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists --no-gpg-verify isotherm https://tna76874.github.io/isotherm/repo
flatpak install --user -y isotherm io.github.tna76874.isotherm
```

Der erste Befehl ist nötig, weil Isotherm die GNOME-Laufzeit von Flathub
braucht; ist Flathub schon eingerichtet, passiert dabei nichts. Die
Installation lädt beim ersten Mal einige Hundert MB (diese Laufzeit) und
dauert entsprechend.

**Starten:** im Startmenü **Isotherm** (Messen) oder **Wärmespiel**. Im
Terminal geht auch:

```sh
flatpak run io.github.tna76874.isotherm          # Mess-App
flatpak run io.github.tna76874.isotherm game     # Wärmespiel
```

**Kamera freigeben** (einmal, braucht das Admin-Passwort), danach die Kamera
aus- und wieder einstecken:

```sh
sudo curl -fsSL -o /etc/udev/rules.d/60-isotherm.rules https://raw.githubusercontent.com/tna76874/isotherm/main/packaging/linux/60-isotherm.rules
sudo udevadm control --reload && sudo udevadm trigger
```

**Updates:** Sobald auf GitHub ein neues Release erscheint (siehe
[Releases und GitHub einrichten](#releases-und-github-einrichten)), liegt die
neue Version im Isotherm-Repository. Die Software-Verwaltung (GNOME Software,
KDE Discover) zeigt und installiert sie wie jedes andere Update. Von Hand im
Terminal:

```sh
flatpak update
```

Erst wenn das Release-Build auf GitHub durchgelaufen ist (Haken unter
*Actions*), findet `flatpak update` die neue Version.

**Fenster leer?** Im Terminal starten (`flatpak run io.github.tna76874.isotherm`)
und auf die Zeile `Seite: geladen: …` achten: Sie nennt Fenstergröße,
Pixelverhältnis und Stylesheets. Fehler der Seite erscheinen dort ebenfalls als
`Seite: …`. Rechtsklick → *Element untersuchen* öffnet die Entwicklerwerkzeuge.
(Bis 0.2.1 blieb das Fenster auf manchen Rechnern leer: WebKit hing mit den
Schriften des Rechners in der Schriftsuche fest, und mit NVIDIA-Karten schlug
das Zeichnen fehl. Seitdem benutzt das Flatpak nur die Schriften seiner Laufzeit
und zeichnet ohne GBM/DMABUF.)

**Entfernen:** `flatpak uninstall --user io.github.tna76874.isotherm` (Messungen
bleiben liegen; mit `--delete-data` werden sie mit gelöscht).

Die App hat ihr eigenes Fenster. Messungen liegen unter
`~/.var/app/io.github.tna76874.isotherm/data/isotherm`, Downloads in
`~/Downloads/Isotherm`.

<details><summary>Ohne automatische Updates: einzelne Datei</summary>

Jedes Release enthält auch `isotherm-…-linux-x86_64.flatpak` zum Herunterladen:
`flatpak install --user isotherm-*-linux-x86_64.flatpak`. So installiert,
aktualisiert sich die App nicht. Zum Umstieg auf automatische Updates erst
`flatpak uninstall --user io.github.tna76874.isotherm` (Messungen bleiben),
dann die drei Befehle oben.

</details>

### Windows 10/11

`isotherm-…-windows-x86_64.exe` aus den Releases laden und doppelklicken: Die
Mess-App öffnet sich in ihrem eigenen Fenster (WebView2, bei Windows dabei). Die
Kamera wird als normale USB-Kamera über Windows gelesen, ein extra Treiber ist
nicht nötig. Messungen liegen unter `%LOCALAPPDATA%\Isotherm`, Downloads in
`Downloads\Isotherm`.

**Wärmespiel:** `waermespiel-…-windows-x86_64.exe` laden und doppelklicken, das
Spiel startet sofort im Vollbild. Beenden mit `Alt`+`F4`. Es ist ein eigenes
Programm und braucht die Mess-App nicht; beide gleichzeitig geht nicht, die
Kamera kann nur eines benutzen.

Die Dateien sind nicht signiert; Windows SmartScreen fragt beim ersten Start
nach („Weitere Informationen“ → „Trotzdem ausführen“).

### Linux ohne Installation: ein Befehl, ein Ordner

Holt Isotherm in den **aktuellen Ordner** und startet es. Es wird nichts
installiert, kein Startmenü-Eintrag, kein Admin-Passwort:

```sh
mkdir -p isotherm-mobil && cd isotherm-mobil && curl -fsSL https://raw.githubusercontent.com/tna76874/isotherm/main/packaging/portable.sh | sh
```

Im Ordner liegen danach nur das Programm (`isotherm`) und die Messungen
(`isotherm-daten`). Derselbe Befehl noch einmal holt eine neue Version, falls es
eine gibt, und startet. Ohne Internet: `./isotherm app --data isotherm-daten`.
Wärmespiel: am Ende `| sh -s -- game`. **Entfernen:** Ordner löschen. Angezeigt
wird die App in Chromium/Chrome, Firefox oder dem Standardbrowser.

### Linux (PC, Laptop, Raspberry Pi)

Aus den [Releases](https://github.com/tna76874/isotherm/releases) das passende Paket laden:

| Rechner | Paket |
|---|---|
| PC/Laptop (Intel/AMD) | `isotherm-…-linux-x86_64.tar.gz` |
| Raspberry Pi 4/5, 64-bit-System | `isotherm-…-linux-arm64.tar.gz` |

```sh
tar xzf isotherm-*-linux-*.tar.gz && cd isotherm-*/
./install.sh            # für den eigenen Benutzer (~/.local)
./install.sh --system   # alternativ für alle, inkl. Kamera-Zugriffsregel (sudo)
```

Danach im Startmenü: **Isotherm** (Messen, eigenes Fenster) und **Wärmespiel**
(Vollbild). Das Programm ist eine einzige Datei ohne Abhängigkeiten; als
Fenster wird Chromium/Chrome (bevorzugt) oder Firefox benutzt, sonst der
Standardbrowser. Ohne Installation geht auch:

```sh
./isotherm app      # Mess-App im eigenen Fenster
./isotherm game     # Wärmespiel im Vollbild
./isotherm          # nur Server (Port 8080), z. B. auf dem Pi; Zugriff vom Handy/Tablet im WLAN
```

Kein Zugriff auf die Kamera? Benutzer zur Gruppe `video` hinzufügen oder
`./install.sh --system` (installiert `60-isotherm.rules`). Daten der Desktop-App:
`~/.local/share/isotherm`.

macOS: noch nicht unterstützt.

## Mess-App

**Aufnehmen (einfache Ansicht, Standard):** Wärmebildkamera anstecken, auf
**● Messung starten** tippen, losgehen. Kamerabild, Ton (Diktiergerät) und
Sensoren laufen von selbst mit, gespeichert werden 5 Bilder pro Sekunde.
Während der Messung gibt es nur drei große Knöpfe: **📍 Markieren**,
**📷 Foto**, **■ Beenden**. Danach führt **Ansehen und auswerten** direkt
zur Messung. Alles andere (Messpunkte, Beschriftung, Transkription,
Texterkennung, Bericht) geht hinterher in der Auswertung.

Steht das Wärmebild quer oder auf dem Kopf: **↻ Bild drehen** über dem Bild dreht
es je Tipp um 90°, auch während der Messung. Die App merkt sich die Lage, und
jede Drehung wird mit der Messung gespeichert.

**Mehr Optionen** öffnet am Handy Reiter am unteren Rand (Messung, Punkte,
Anzeige, Kamera, Mehr); das Bild bleibt dabei sichtbar. Zurück: **← Einfach**.

Direkt im Bild: **rechts hoch oder runter wischen** blendet zwischen Kamerabild
und Wärmebild über, **zwei Finger** rücken das Kamerabild zurecht. Mit **✥
Kamerabild ausrichten** reicht auch ein Finger oder die Maus: Dann ist das ganze
Kamerabild um das Wärmebild herum zu sehen; **✓ Passt so** beendet es. Von Hand
ausgerichtet bleibt es so, bis man **Automatisch** drückt.

**Mehr Optionen …** zeigt die vollständige Ansicht (Bezeichnung, Aufnahmerate,
Messpunkte, Feinjustage, Halo-Korrektur); die App merkt sich die Wahl.

**Kamera-Zoom:** Beim Ausrichten (und unter Kamera) lässt sich der Zoom der
Handykamera einstellen, sofern das Handy ihn für Apps freigibt. **Passend** zoomt
genau auf den Ausschnitt des Wärmebilds: Das Kamerabild deckt es ganz ab und
zeigt mehr Einzelheiten. Die Überlagerung rechnet den Zoom mit; während einer
Messung bleibt er fest.

**Live:** Palette, Auto-/fester Bereich, Min/Max, Temperatur unter dem Zeiger.
**⤢ Vollbild** (Taste `F` oder Doppelklick ins Bild): Bild füllt den
Bildschirm, Werte schweben darüber.

**Messpunkte:** Mit **⊙ Punkt** ins Bild klicken oder mit **▭ Feld** ein
Rechteck aufziehen. Die Temperatur (Punkt: Mittel über 1–9 px, Feld: Min/
Mittel/Max) läuft als Kurve unter dem Bild mit (letzte 1–30 Minuten, CSV-Export).
Beim Start einer Messung werden die Punkte in die Auswertung übernommen.

**Messung:** zeichnet *alle* Rohbilder verlustfrei auf (25, 5 oder 1 Bild/s),
dazu Orte, Markierungen (`M`) und Fotos (`P`). Wird der Speicher knapp, zeigt die
App die verbleibende Zeit und beendet die Messung sauber, bevor er voll ist.

**Auswertung** (Reiter oben):
- Liste aller Messungen mit Suche, Größe, freiem Speicher; umbenennen, Notizen,
  löschen, Rohdaten als `.tar` herunterladen, auf Wunsch
  [in mehreren Teilen](#messungen-auf-ein-anderes-gerät-bringen).
- Abspielen mit Zeitleiste (Min/Mittel/Max des ganzen Bildes, Markierungen),
  Einzelbild vor/zurück (`←`/`→`, mit Umschalt 1 s), Geschwindigkeit 0,25–30×.
- Messpunkte und -felder setzen, **Auswerten**: Temperaturverlauf über die ganze
  Messung (oder einen Ausschnitt: „Anfang/Ende = aktuelles Bild“) mit Min,
  Mittel, Max, Anfang → Ende und Trend in K/min; Klick ins Diagramm springt
  zum Bild; CSV für Tabellenkalkulationen.
- **Folgen:** Bewegt sich das Objekt im Bild (Kamera in der Hand, bewegtes
  Teil), verfolgt der Punkt es anhand seines Wärmemusters. Feste Punkte bleiben
  an derselben Bildstelle. Gesetzt wird im Anfangsbild der Auswertung.
- Punkte, Felder und Bereich werden mit der Messung gespeichert (`analysis.json`).
- **Kamerabild ausrichten** (unter dem Bild, „Ausrichten“): das Kamerabild im
  Bild **ziehen**; Größe mit Mausrad oder zwei Fingern, drehen mit Umschalt +
  ziehen oder zwei Fingern. Es ist dabei ganz zu sehen, der weiße Rahmen ist das
  Wärmebild. Fein geht es mit den Pfeilen, oder **Automatisch** am aktuellen
  Bild. Dann **Für alle Bilder speichern** (alle gleich gehaltenen Bilder
  bekommen genau diese Lage) oder **Ab diesem Bild** (z. B. nachdem die Kamera
  verrutscht ist). Gespeichert wird in `camera.jsonl`; die Ausrichtung wie
  aufgenommen bleibt in `camera.orig.jsonl`, **Wie aufgenommen** stellt sie
  wieder her.
- **Farben:** eine feste Skala für die ganze Messung (gleiche Farbe = gleiche
  Temperatur, auch im Bericht). Der übliche Temperaturbereich ist gleichmäßig
  verteilt und bekommt die meisten Farben; sehr Heißes und Kaltes (Herd, Lampe,
  Fenster) wird darüber und darunter logarithmisch gestaucht. So bleibt ein
  Zimmer farbig, auch wenn einmal der heiße Herd im Bild war. Weiße Striche an
  der Skala zeigen, wo die Stauchung beginnt. „Farben fest, gleichmäßig“
  schaltet sie ab, „Farben je Bild“ zeigt mehr Kontrast. Live: „Heißes/Kaltes
  stauchen“ unter Anzeige.
- **Handy-Sensoren:** alles, was das Handy aufgezeichnet hat. Oben die Werte im
  Moment des angezeigten Bildes (Blickrichtung, Neigung, Bewegung, Schritte,
  Höhe und Stockwerk, Luftdruck, Helligkeit, GPS, …), darunter Kurven, der Weg
  nach GPS, jeder Sensor einzeln mit allen Achsen und die Liste der
  Sensorbausteine. Klick in eine Kurve springt zum Bild; umschaltbar auf
  1 Minute oder 10 Sekunden um das Bild.
- **Dokumentation** (Karte unter dem Bild), siehe
  [Transkription, Texterkennung, Bericht](#transkription-texterkennung-bericht).

**Kamerabild** (am Handy): In der Android-App startet die Handykamera von
selbst und liegt unter dem Wärmebild, wahlweise **Überblenden** oder nur die
**Kanten**, Stärke einstellbar („Kamera aus“ merkt sich die App). Die
Ausrichtung läuft automatisch: Beim ersten Mal erkennt sie, wie die
Wärmebildkamera am Handy steckt (um 90°/180°/270° gedreht), und dreht das
Wärmebild passend; dann sucht sie Maßstab und Versatz, bei denen die Kanten
beider Bilder am besten übereinstimmen (am besten ein Motiv mit klaren
Umrissen anvisieren: Fenster, Türrahmen, Personen). **Nachführen** korrigiert
laufend nach, denn der Versatz zwischen den beiden Kameras hängt vom Abstand
zum Objekt ab. **↻ Wärmebild drehen** (über dem Bild und unter „Anzeige“)
dreht das Wärmebild von Hand um 90°; mit den Pfeilen, ＋/－ und ↺/↻ lässt
sich die Überlagerung fein nachjustieren. Mit **Folgt Handylage** dreht sich
das Wärmebild mit, wenn das Handy gedreht wird. Hochkant steht das Bild groß
oben, die Bedienung darunter. Fotos enthalten die Überlagerung.

Prüfen ohne Handy: `make e2e` spielt eine Wärmebildaufnahme und ein
passendes, 90° verdrehtes Kamerabild in Chromium im Handyformat ab und prüft,
dass Kamera, Drehung und Ausrichtung ohne einen Klick stimmen.

**Lage und GPS:** Blickrichtung (Kompass), Neigung und mit „GPS“ der Ort.
Während einer Messung jede Sekunde in `sensors.jsonl`, außerdem an jeder
Markierung und als Zeile unter jedem Foto.

**Fehlermeldungen** haben einen Knopf **Kopieren**: Er legt die Meldung mit
Diagnosedaten (Versionen, Gerät, Freigaben, Status, letzte Server-Logzeilen)
in die Zwischenablage, zum Weiterschicken.

**Halo-Korrektur:** siehe unten.

### Nextcloud: Messungen auf allen Geräten

Einmal verbinden, danach hält Isotherm den Ordner in der Nextcloud und die
Messungen auf dem Gerät von selbst gleich.

1. **Messungen → ☁ Mit Nextcloud verbinden**, dann eines von beiden:
   - **QR-Code scannen:** in der Nextcloud unter *Einstellungen → Sicherheit*
     ganz unten **Neues App-Passwort erstellen**, dann **QR-Code für mobile Apps
     anzeigen**. Ein Bild des Codes geht auch.
   - **Im Browser anmelden:** Adresse der Nextcloud eingeben, anmelden, **Zugriff
     gewähren**.
2. **Ordner wählen** (oder anlegen). Fertig. Messungen, die dort schon liegen,
   kommen auch auf dieses Gerät.

**Mehrere Nextclouds, Ordner und Projekte.** Im Dialog ☁ Nextcloud:

- **Nextcloud-Konten:** beliebig viele, auf verschiedenen Servern oder mit
  verschiedenen Benutzern (**+ Konto**).
- **Speicherorte:** ein Konto plus ein Ordner darin, zusammengeklickt aus den
  eingerichteten Konten (**+ Speicherort**). Mehrere Speicherorte im selben
  Konto sind möglich. Einer ist der **Standard (★)**.
- **Projekte:** jedes Projekt hat genau einen Speicherort. Eine Messung kann zu
  einem oder mehreren Projekten gehören und kommt dann in den Speicherort jedes
  ihrer Projekte; ohne Projekt in den Standard-Speicherort. Projekte für neue
  Messungen wählt man im Live-Bild unter dem Start-Knopf (▣), für eine
  gespeicherte Messung in der Auswertung („Projekt zuordnen“).
- Eine Messung, die ein anderes Gerät in einen Speicherort gelegt hat, wird mit
  diesem Speicherort abgeglichen; ihre Projekte übernimmt dieses Gerät mit
  diesem Speicherort, falls es sie noch nicht kennt.
- Wird ein Speicherort oder Konto entfernt, gehen seine Projekte in den
  Standard-Speicherort; in der Nextcloud wird nichts gelöscht.

**Wer hat gemessen?** Jede neue Messung vermerkt in `session.json` unter
`device` das Gerät (feste Geräte-ID, Gerätename, System, Handymodell,
Isotherm-Version) und, falls angegeben, wer misst. Gerätename und Name stellt
man im Dialog ☁ Nextcloud unter **Dieses Gerät** ein; die Auswertung zeigt beides
(📱), und die Suche findet Messungen auch danach und nach Projektnamen.

| | |
|---|---|
| **Wann** | von selbst, sobald eine Messung beendet ist (nicht schon während der Aufnahme), und nach jeder Änderung, auf dem Handy **nur über WLAN** (abschaltbar). Abgebrochene Übertragungen gehen dort weiter, wo sie waren. |
| **Was** | je Messung ein Ordner mit denselben Dateien wie auf dem Gerät, kein Archiv. Die große Aufnahme geht einmal durchs Netz, danach nur noch geänderte kleine Dateien. Auf dem Gerät entsteht keine zweite Kopie. |
| **Vom Gerät löschen** | schafft Platz; die Messung bleibt in der Nextcloud, steht mit ☁ in der Liste und lässt sich mit **Auf dieses Gerät laden** zurückholen. |
| **In der Nextcloud gelöscht** | bleibt auf dem Gerät und wird nicht wieder hochgeladen. |
| **Auf zwei Geräten geändert** | die neuere Fassung gilt; die ältere bleibt als `.name.bak` auf dem Gerät oder als Version in der Nextcloud. |
| **Tonspur gelöscht** | (nach dem Transkribieren) verschwindet auch in der Nextcloud. |

**Prüfsummen:** Zu jeder Datei gibt es eine SHA-256-Prüfsumme, gesammelt in
`checksums.sha256` im Ordner der Messung. Nach dem Hochladen rechnet die
Nextcloud die Summe der gespeicherten Datei nach, nach dem Herunterladen das
Gerät. Stimmt etwas nicht, wird noch einmal übertragen und nichts Beschädigtes
übernommen. Bevor eine Messung vom Gerät gelöscht wird, muss feststehen, dass
die Kopie in der Nextcloud dieselbe ist; kann der Server nicht selbst rechnen,
wird sie dafür einmal gelesen. Von Hand prüfen: `sha256sum -c checksums.sha256`.

**Zugang:** Gespeichert wird nur ein App-Passwort, nicht das eigene, und zwar auf
dem Gerät (`nextcloud.json`, nur für den eigenen Benutzer lesbar). Es lässt sich
in der Nextcloud unter *Geräte & Sitzungen* jederzeit widerrufen. Über die
Fernsteuerung ist die Nextcloud-Einstellung nicht erreichbar. Läuft Isotherm
dagegen als offener Server im Netz (`./isotherm`, Port 8080), kann jeder, der ihn
erreicht, auch den Abgleich bedienen. Die Nextcloud braucht `https` mit einem
öffentlich gültigen Zertifikat (z. B. Let’s Encrypt), selbst signierte gehen nicht.

### Fernsteuerung (vom PC, Tablet oder zweiten Handy)

Wie bei phyphox: Das Handy misst, bedient wird es im Browser eines anderen
Geräts. Praktisch, wenn das Handy auf einem Stativ steht.

1. Beide Geräte ins **selbe WLAN** oder VPN bringen (ohne WLAN: Hotspot am Handy
   einschalten, das andere Gerät damit verbinden).
2. In der App **Fernsteuerung …** → **Fernsteuerung einschalten**. Es erscheinen
   alle Adressen des Handys (WLAN, Hotspot, Kabel, VPN); nur die im Mobilfunknetz fehlt.
3. **Adresse antippen** und den **QR-Code** mit dem anderen Gerät scannen: fertig.
   Oder die Adresse, z. B. `http://192.168.1.23:8081`, dort im Browser eintippen und
   den sechsstelligen Code eingeben, der unter den Adressen steht.

Am anderen Gerät erscheinen Wärmebild und Kamerabild wie am Handy; **Messung
starten**, markieren, drehen, ausrichten und beenden gehen von dort. Die grüne
Leiste oben am Handy zeigt, dass die Fernsteuerung an ist; antippen zeigt Adressen und
QR-Code wieder.

Kamera, Ton und Sensoren kommen immer vom Handy, gespeichert wird auch dort.
Deshalb die App am Handy **offen lassen**. Farben und Überblendung stellt jedes
Gerät für sich ein. Auch gespeicherte Messungen lassen sich ansehen und
herunterladen, aber nicht löschen.

**Zugang:** Ohne Code kommt niemand hinein; bei jedem Einschalten gibt es einen
neuen, und der QR-Code enthält ihn. Wer ihn hat, kann steuern und gespeicherte
Messungen samt Ton öffnen. **Nur mit Code verbinden** lässt sich abschalten, dann steht
alles jedem im selben Netz offen. Die Übertragung ist unverschlüsselt (http): in
fremden Netzen besser den eigenen Hotspot oder ein VPN benutzen. Nach jedem Neustart der App
ist die Fernsteuerung wieder aus; **Aus** in der grünen Leiste beendet sie sofort.
Geht die Seite nicht auf, trennt das WLAN die Geräte voneinander (oft bei
Gast- und Firmennetzen): auch dann hilft der Hotspot.

## Wärmespiel

**Aufbau:** Kamera auf Brust- bis Kopfhöhe, 3–4 m vor einer freien Fläche,
Bildschirm oder Beamer daneben. Spieler stehen vor der Kamera und sehen sich
gespiegelt. Am besten ein Hintergrund ohne Heizkörper und ohne Sonne.

Beim Start bittet das Spiel kurz alle aus dem Bild, um den leeren Raum zu
lernen. Ist die Kamera hochkant oder auf dem Kopf montiert: **↻ 90°** unten rechts
(oder Taste `R`) dreht das Bild schrittweise, das Spielfeld wird dann hochkant.
Das Spiel merkt sich die Lage. Danach: **Hand in einen bunten Knopf halten, bis er voll ist** – so
wird alles bedient, ganz ohne Tastatur. Die Knöpfe liegen alle in einer Reihe am
oberen Bildrand (hochkant in zwei Reihen), also mit erhobener Hand erreichbar und
nicht dort, wo man ohnehin steht. Ist mehr als ein Knopf verdeckt, lädt keiner:
Das Spiel wartet, bis nur noch einer gehalten wird („Nur einen Knopf halten“),
so startet nie versehentlich etwas. Stehen zwei Personen links und rechts,
wird es ein Duell mit geteiltem Bild.

| Spiel | |
|---|---|
| ❄️ Schneeflocken | Flocken mit dem warmen Körper schmelzen, goldene Sterne geben extra Punkte, Pinguine verschonen |
| 🤸 Figuren | Eine Figur erscheint – mit dem Körper ausfüllen (Stern, Flamingo, Teekanne …) |
| 💃 Stopptanz | Tanzen, solange Musik läuft; bei STOPP zur Statue erstarren |
| 🦒 Riesig & Winzig | So groß wie eine Giraffe, so klein wie eine Maus – aber im Bild bleiben |
| 🔥 Heiße Hände | Hände reiben, dann in den Kasten halten: die wärmste Hand gewinnt |

„Große Show“ spielt alle fünf hintereinander (rund 4 Minuten) mit
Siegerehrung und Bestenliste. Punkte gehen nie unter null.

**Betreiber-Tasten** (für Aufbau und Notfälle, `H` zeigt sie):
`Leertaste` Start/Weiter · `Esc` Menü · `F` Vollbild · `B` Hintergrund neu
lernen · `D` Körpererkennung einblenden · `+`/`−` Empfindlichkeit · `S`
Spiegeln · `R` Bild um 90° drehen · `1`/`2` Spielerzahl erzwingen · `M` Ton ·
`V` Sprachansage.

Erkennt das Spiel Personen schlecht: `D` drücken. Grüne Flächen = erkannter
Körper. Zu viel Grün im leeren Raum → `+` oder `B`; Personen kaum grün → `−`.

## Halo-Korrektur

Die Kamera zeigt einen ringförmigen bzw. zu den Rändern hin wärmeren Halo. Er
ist an den Sensor gebunden, nicht an die Szene. Kalibrierung:

1. Kamera ca. 10 Minuten warmlaufen lassen.
2. Auf eine große, gleichmäßig temperierte Fläche richten (Innenwand, Tür,
   Karton), ohne Heizkörper, Fenster oder Lampen.
3. „Auf Fläche kalibrieren“ und die Kamera dabei **langsam über die Fläche
   schwenken**. Strukturen der Fläche mitteln sich dabei heraus, der Halo bleibt.

Aus 100 Bildern wird pro Pixel die Abweichung vom Median gebildet, geglättet
(Glättungsradius, Standard 6 px) und von jedem folgenden Bild abgezogen. Der
Bericht zeigt die Halo-Spanne und warnt bei ungleichmäßiger Fläche oder
unplausibel starker Korrektur (> 5 K, meist ein warmes Objekt im Bild).

Grenzen: Es ist eine Offset-Korrektur (Ein-Punkt). Sie wirkt am besten nahe
der Kalibriertemperatur; der Halo driftet mit der Eigentemperatur der Kamera,
deshalb bei größeren Änderungen neu kalibrieren. Sie verschiebt das Bild relativ
zum Median, nicht die absolute Temperatur. Aufnahmen bleiben roh; die
Kalibrierung wird mitgespeichert und in der Auswertung angewendet (abschaltbar).

## Entwickeln und selbst bauen

```
crates/isotherm-core     Dekodierung, Temperaturen, Flat-Field, Aufnahmeformat, Messregionen/Tracking
crates/isotherm-server   Programm `isotherm`: V4L2- und USB-Erfassung, HTTP/WebSocket, Auswertung, Export
crates/isotherm-android  JNI-Brücke: derselbe Server in der Android-App
web/                     Svelte + WebGL: Mess-App (src/lib) und Wärmespiel (src/game)
android/                 Android-Hülle (Kotlin): USB-Zugriff, Dienst, WebView
packaging/               Startmenü-Einträge, udev-Regel, Installationsskript, Android-Schlüssel
.github/workflows/       CI und Release (APK + Linux-Pakete)
```

`make` zeigt alle Befehle. Die wichtigsten:

```sh
make run         # Server mit Kamera, http://localhost:8080
make demo        # ohne Kamera
make app         # Desktop-Fenster        make game / make game-demo   # Wärmespiel
make usb         # Kamera direkt per USB lesen – derselbe Weg wie in der Android-App
make test        # alle Tests
make install     # in ~/.local installieren
make static      # statisches Paket x86_64      make pi   # Raspberry Pi (arm64)
make android     # APK lokal (braucht Android-SDK/NDK, cargo-ndk, gradle)
```

Die Oberfläche wird beim Bauen ins Programm eingebettet (Feature `embed`).
Mit `--web <ordner>` wird stattdessen ein Ordner ausgeliefert, mit `--ui game`
das Spiel. Oberfläche mit Hot-Reload: Server starten, dann
`npm --prefix web run dev` (bzw. `dev:game`).

Einen Rohmitschnitt der Kamera zum Testen erzeugen: `make clip`, abspielen mit
`make replay CLIP=clip.yuyv`.

### Bauen mit Docker oder Podman (feste Umgebung)

Auf dem Rechner braucht es dafür nur Docker oder Podman, kein Rust, Node oder
Android-SDK. `./dmake` nimmt dieselben Ziele wie `make`, führt sie aber in einem
Container mit festgelegten Versionen aus (`docker/build.Dockerfile`):

```sh
./dmake test        # alle Tests
./dmake static      # Linux-Paket x86_64        → dist/
./dmake pi          # Paket für Raspberry Pi    → dist/
./dmake android     # APK                       → android/app/build/outputs/apk/release/
./dmake viewer      # Web-Viewer bauen und auf http://localhost:8090 zeigen
./dmake shell       # Shell im Container
```

Beim ersten Aufruf wird das Image gebaut (mehrere GB, dauert einige Minuten),
danach nur wieder, wenn sich das Dockerfile ändert. Die erzeugten Dateien
gehören dir. Rust baut nach `target/docker/`, getrennt von Builds ohne
Container; die Download-Caches liegen in `~/.cache/isotherm-docker`. Sind beide
installiert, wird Docker genommen; `CONTAINER_ENGINE=podman ./dmake …` wählt
Podman. Für eine signierte APK `ISOTHERM_KEYSTORE` usw. wie bei `make android`
setzen.

Nicht im Container: Programme mit Kamera oder Fenster starten (`make run`,
`make app`), `make install`, das Flatpak und die Windows-`.exe`. Die letzten
beiden baut GitHub; `./dmake windows-check` prüft, ob der Windows-Code
kompiliert.

## Releases und GitHub einrichten

Ein Release entsteht durch einen Versions-Tag:

```sh
make bump                  # 0.1.1 → 0.1.2: Version in Cargo.toml/package.json, Commit, Tag
make bump BUMP=minor       # 0.1.1 → 0.2.0 (BUMP=major → 1.0.0)
make release               # Branch und Tag nach origin pushen
make retag                 # letzten Tag auf den aktuellen Commit verschieben, neu pushen (z. B. nach einem Build-Fehler)
```

Die Pipeline (`.github/workflows/release.yml`) baut dann die Linux-Pakete für
zwei Architekturen (x86_64, arm64), das Flatpak, die beiden Windows-Programme
(Mess-App und Wärmespiel) und die signierte APK und hängt alles an ein GitHub-Release an – dort holt Obtainium die
App. Außerdem veröffentlicht sie auf GitHub Pages (Branch `gh-pages`) den
Web-Viewer und das Flatpak-Repository, aus dem installierte Flatpaks ihre
Updates holen. Alternativ von Hand unter *Actions → Release
→ Run workflow* mit einer Versionsnummer.

**Einmalig auf GitHub einzurichten:**

1. **Signierschlüssel für Android** erzeugen – nur ein einziges Mal, dann gut
   aufbewahren. Mit einem anderen Schlüssel lassen sich installierte Apps
   nicht mehr aktualisieren:
   ```sh
   make keystore     # legt ~/.config/isotherm/isotherm-release.jks an und zeigt die Werte
   ```
2. Unter *Settings → Secrets and variables → Actions → New repository secret*
   vier Secrets anlegen (die Werte gibt `make keystore` aus, inklusive fertiger
   `gh secret set`-Befehle):
   `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`,
   `ANDROID_KEY_PASSWORD`.
3. **GitHub Pages für Web-Viewer und Flatpak-Updates:** Das erste Release legt den Branch
   `gh-pages` an (dauert bis nach dem Release-Build). Danach einmal unter
   *Settings → Pages* bei *Source* „Deploy from a branch“ wählen, Branch
   `gh-pages`, Ordner `/ (root)`, *Save*. Nach ein, zwei Minuten ist
   `https://tna76874.github.io/isotherm/` erreichbar, der Web-Viewer unter
   `…/isotherm/viewer/`, und die Flatpak-Befehle oben funktionieren. Jedes weitere Release aktualisiert das von selbst.
4. Actions müssen erlaubt sein (*Settings → Actions → General*; bei eigenen
   Repos Standard). Die Schreibrechte für Releases holt sich der Workflow
   selbst (`permissions: contents: write`).
5. Das Repo muss öffentlich sein, damit Obtainium und Flatpak ohne
   Zugangsdaten an die Releases kommen.

Die CI (`ci.yml`) prüft jeden Push auf `main`: Web-Oberfläche, Rust-Tests und
dass die Android-Bibliothek kompiliert.

## Daten

```
data/
  flatfield.bin                       aktuelle Kalibrierung
  sessions/2026-12-18_153012_<name>/
    session.json                      Metadaten: Name, Notizen, Kamera, Zeiten, Zähler
    frames.isr                        alle Rohbilder, verlustfrei komprimiert
    markers.jsonl                     eine Markierung pro Zeile (time_ms, seq, kind, label, note, sensors)
    sensors.jsonl                     Handy-Sensoren etwa jede Sekunde (nur aus der App/am Handy):
                                      seq, time_ms, screen_angle, view_turn, pose {alpha, beta,
                                      gamma, heading}, gps {lat, lon, accuracy, altitude},
                                      camera {scale, rotation, cx, cy, score} (Ausrichtung Kamerabild)
    flatfield-<seq>.bin               Kalibrierung, gültig ab Bild <seq>
    analysis.json                     Messpunkte/-felder und Bereich der Auswertung
    index.bin                         Bildindex für die Auswertung (Cache, wird neu erzeugt)
```

Temperatur: `°C = raw / 64 − 273.15`. Welche Kamera eine Messung aufgenommen
hat (USB-Kennung, Seriennummer, Modell mit Datenblattwerten) steht in
`session.json` unter `camera`; wie jede Kamera ihre Temperaturen misst, mit
Quellen: [docs/kameras.md](docs/kameras.md). Speicherbedarf mit echten Daten etwa
53 kB pro Bild, bei 25 fps rund 4,8 GB pro Stunde (Aufnahmerate 5 fps oder 1 fps
in der Oberfläche wählbar). Wird die Platte zu langsam, werden Bilder verworfen
und in `dropped` gezählt; das Livebild läuft weiter.

Formatdetails: `crates/isotherm-core/src/record.rs` (Aufnahme),
`flatfield.rs` (Kalibrierung), `lib.rs` (`wire`, WebSocket-Paket).

## Kamerabild zur Messung

Läuft die Handykamera bzw. Webcam während einer Messung (und ist **„Kamerabild
mitspeichern“** an), bekommt **jedes gespeicherte Wärmebild ein Kamerabild**,
zugeordnet über die Bildnummer:

- so oft das Gerät es schafft in voller Auflösung der Kamera,
- für alle Bilder dazwischen verkleinert (640 Pixel, wenn es eng wird 320),
- hat ein Wärmebild gar keine eigene Aufnahme, verweist es auf die zeitlich
  nächste (höchstens 2 s entfernt). Das steht dann dabei.

Ohne Kamerabild bleiben nur Zeiten, in denen die Kamera aus war (z. B. bei
ausgeschaltetem Bildschirm). Zu jedem Bild wird gespeichert, wie es unter dem
Wärmebild lag (Lage, Maßstab, Drehung). Der Zähler *Kamerabilder* zeigt während
der Messung, wie viele es sind und wie viele davon in voller Auflösung.

In der Auswertung blendet der Regler unter dem Bild von **Wärme** (nur
Wärmebild) zu **Kamera** (nur das Kamerabild: was dort zu sehen war) über;
daneben steht die Auflösung des Bildes. **Kanten** legt stattdessen die Umrisse
aus dem Kamerabild auf das Wärmebild.

**Ausrichtung:** Die Messung speichert, wie herum das Bild live zu sehen war, und
jede Änderung (Handy gedreht, ↻ gedrückt). Auswertung und Web-Viewer zeigen es
dadurch auf jedem Gerät genauso. Bei älteren Messungen wird die Ausrichtung aus
der Lage des Kamerabilds bestimmt. Mit **↻ 90°** lässt sich das Bild in der
Auswertung von Hand drehen; das wird mit der Auswertung gespeichert.

Gespeichert wird in `camera.mjpg` (JPEG-Bilder hintereinander) und
`camera.jsonl` (je Zeile ein Wärmebild: `seq` = Bildnummer, Byte-Bereich
`off`/`len`, Größe und die Abbildung `a`/`b` mit cam_uv = A·sensor_uv + b in
Bildkoordinaten 0…1, A spaltenweise; `dt_ms`, wenn es die Aufnahme eines
Nachbarbilds ist). Die Ausrichtung steht in `session.json` unter `orientation`
(ab Bildnummer `from_seq`: erst spiegeln, wenn `flip`, dann `turn` mal 90° im
Uhrzeigersinn). Beides ist im Rohdaten-Export und beim Import dabei.

## FLIR ONE

Die **FLIR ONE Gen 3** (USB-C/Micro-USB, USB-ID `09cb:1996`) geht als zweite
Kamera, unter Linux (auch Raspberry Pi) und in der Android-App. Unter Windows
nicht: dort braucht sie einen eigenen USB-Treiber (WinUSB), den Isotherm nicht
mitbringt. Anstecken genügt: Isotherm erkennt, welche Kamera es ist. Linux
braucht dafür die udev-Regel aus der Installation (enthält beide Kameras).

- **Wärmebild:** 80×60 Bildpunkte (Lepton 2.5), etwa 8,7 Bilder/s. Der
  Wärmebild-Sensor macht von Zeit zu Zeit einen Abgleich mit dem Verschluss
  (klickt hörbar); Bilder währenddessen werden nicht gespeichert. Das
  Wärmespiel rechnet das Bild auf die übliche Spielfeld-Größe hoch.
- **Eigenes Kamerabild:** Die FLIR ONE hat eine eigene Kamera (1440×1080),
  die zu *jedem* Wärmebild ein Foto liefert, aus demselben Gehäuse und fest
  ausgerichtet. Dieses Bild liegt in der App unter dem Wärmebild (Überblenden
  wie gewohnt; **Kamerabild ausrichten** gilt dafür getrennt) und wird zu jedem
  Wärmebild in voller Größe in `camera.mjpg` gespeichert. Das macht der Server
  selbst, auch ohne offene Seite.
- **Handykamera zusätzlich in HD:** Läuft die Handykamera (bzw. Webcam), nimmt
  die App von ihr etwa alle 0,3 s ein Foto in voller Auflösung auf, für
  Details, die die kleine FLIR-Kamera nicht zeigt (`phone.mjpg`,
  `phone.jsonl`, gleiches Format wie `camera.*`). In der Auswertung öffnet
  **📱 Handyfoto (HD)** das Foto zum aktuellen Bild in voller Größe.
- **Rohdaten:** `flirone.isr` enthält die unveränderten Sensorwerte (14 Bit)
  jedes gespeicherten Bildes, `flirone.jsonl` je Bild die Werte, mit denen sie
  umgerechnet wurden (siehe unten). Damit lässt sich die Umrechnung jederzeit
  anders wiederholen.

### Wie aus den Rohwerten Temperaturen werden

Der Sensor misst Strahlung, nicht Temperatur. Umgerechnet wird so, wie FLIR es
in seinen eigenen Bildern tut (Planck'sches Strahlungsgesetz, in der von FLIR
benutzten Form mit fünf Kalibrierwerten je Kameramodell):

```
S = 4 · Rohwert                     (14-Bit-Wert → 16-Bit-Skala der FLIR-Kalibrierung)
T = B / ln( R1 / (R2 · (S + O)) + F )      in Kelvin
R1 = 16495,186   R2 = 0,011747577   B = 1426,9   F = 1   O = −1835   (FLIR ONE Gen 3)
```

`B` entspricht c₂/λ (zweite Strahlungskonstante durch die wirksame
Wellenlänge, hier ≈ 10 µm), `R1/R2` dem Planck-Vorfaktor samt
Sensor-Empfindlichkeit. Diese Werte schreibt FLIR selbst in die EXIF-Daten
jedes Fotos einer FLIR ONE Gen 3 (ausgelesen mit ExifTool).

Der **Offset `O`** hängt von der Temperatur des Sensors ab, die sich ständig
ändert. Die Kamera liefert dafür in jedem Bild ihre eigene Messung mit: Der
Lepton-Sensor rechnet selbst die Temperatur eines Messfelds in der Bildmitte
aus (*Spotmeter*, in den Telemetriezeilen). Isotherm legt `O` je Bild so, dass
die Planck-Kurve genau diese Temperatur im Messfeld ergibt (geglättet), und
rechnet damit das ganze Bild um. So stimmt die Umrechnung mit der der Kamera
überein, und die Kurve sorgt für richtige Abstände zwischen warm und kalt.
Emissionsgrad 1 (wie die Kamera); für glänzende Flächen gilt wie immer, dass
die gemessene Temperatur zu niedrig ist.

Geprüft mit einer Aufnahme (73 Bilder): Mit den Gen-3-Werten trifft die Kurve
den Spotmeter der Kamera über 25–36 °C mit ±0,03 K Streuung; mit den oft
zitierten Werten der FLIR ONE Gen 2 liegt sie fast 5 K daneben. Grenze ist die
Kamera selbst: FLIR gibt für den Sensor ±5 K (bzw. ±5 %) an.

Ausführlich, mit Datenblattwerten und allen Quellen samt Seitenzahlen:
[docs/kameras.md](docs/kameras.md#flir-one-3-generation).

Quellen: ExifTool-Forum, Thema 16514 (Gen-3-Werte), Thermimage (`raw2temp`),
EEVblog-Forum „Question about FLIR One for Android“ (Planck-Form, Faktor 4),
fnoop/flirone-v4l2 (USB-Protokoll), Lepton-Datenblatt und Software-Interface
(Telemetrie, Spotmeter).

## Sensoren: Bewegung, Drehung, Stockwerk, Licht

Während einer Messung zeichnet das Gerät **alle Sensoren auf, die es hat**, damit
sich später (auch von einem KI-Agenten) nachvollziehen lässt, wohin die Kamera
zeigte, ob man ging oder stand und auf welchem Stockwerk man war:

- **Android-App:** jeder Sensor des Handys, nativ im Hintergrund (läuft auch bei
  ausgeschaltetem Bildschirm weiter): Gyroskop, Beschleunigung (mit und ohne
  Schwerkraft), Lage (Drehvektor), Kompass, Luftdruck, Licht, Abstand,
  Schrittzähler, falls vorhanden Temperatur und Luftfeuchte. Bewegung mit 50 Hz,
  Kompass mit 20 Hz, der Rest mit 5 Hz. Eine Freigabe ist dafür nicht nötig.
- **Browser (PC, andere Handys):** was der Browser hergibt, meist Beschleunigung,
  Drehrate und Lage (Generic Sensor API bzw. `devicemotion`/`deviceorientation`).

Beim Beenden (und beim Import) schreibt Isotherm zwei Dateien für Leser, die
nicht dabei waren:

- **`frames.csv`**: eine Zeile je Wärmebild mit allem, was zu diesem Moment
  bekannt ist: Temperaturen, Ausrichtung des Bilds, **Blickrichtung der Kamera**
  (Kompass, nach oben/unten), Neigung, **in Bewegung ja/nein**, Schritte,
  Luftdruck, **Höhe gegenüber dem Start und geschätztes Stockwerk**, Licht, GPS,
  Kamerabild.
- **`README.md`**: was in der Messung steckt (Kurzfassung wie „Stockwerk 0 bis 1,
  42 Schritte“), Bedeutung jeder Datei und Spalte, Einheiten und Achsen.

Die Rohwerte stehen in `motion.csv` (`time_ms,sensor,v0..v4,accuracy`), welche
Sensoren es gab in `sensors.json`. Alles ist im Rohdaten-Export dabei.
Stockwerke werden aus dem Luftdruck geschätzt (etwa 0,12 hPa je Meter, 3 m je
Stockwerk). Wetteränderungen verschieben die Höhe über Stunden langsam.

## Diktiergerät (Ton zur Messung)

Mit **„Ton mitschneiden“** (im Bereich *Messung*, normalerweise an) läuft beim
Start einer Messung das Mikrofon mit: Was man sagt, gehört zu den Bildern, die
gleichzeitig entstehen. Über dem Bild zeigt **🎙 0:42** die laufende Tonspur;
antippen schaltet den Ton aus, nochmal antippen wieder an (jedes Stück wird eine
eigene Tonspur an der richtigen Stelle).

In der Android-App nimmt die App selbst auf – der Ton läuft auch bei
ausgeschaltetem Bildschirm weiter (Android zeigt dann das Mikrofon-Symbol). Die
Freigabe „Mikrofon“ steht mit auf dem Freigaben-Schirm. Im Browser am PC nimmt
die Seite auf, solange sie offen ist.

In der Auswertung läuft der Ton beim Abspielen mit 1× synchron zu den Bildern
(🔊/🔇 neben der Geschwindigkeit); unter *Notizen und Markierungen* spielt ▶ eine
Tonspur ab der Stelle ab, an der sie beginnt. Die Tonspuren liegen als
`voice-<zeit>.ogg/.webm` in der Messung und sind in Rohdaten-Export und Import
enthalten.

## Transkription, Texterkennung, Bericht

In der Auswertung, Karte **Dokumentation**. Alles läuft auf dem eigenen Gerät
(auch im Web-Viewer); aus dem Netz kommen nur einmalig die Programme und
Modelle, die der Browser danach zwischenspeichert. Messdaten werden nicht
hochgeladen.

- **Gesprochenes transkribieren:** Whisper (transformers.js). Modelle:
  *Schnell* (≈ 80 MB), *Genau* (≈ 250 MB, empfohlen), *Sehr genau* (≈ 760 MB,
  für starke Rechner). Mit Grafikkarten-Unterstützung (WebGPU), sonst auf dem
  Prozessor. Stille wird übersprungen (Whisper erfindet dort sonst Text wie
  „Untertitel im Auftrag …“). Ergebnis: `transcript.json`, mit absoluten
  Zeiten, also passend zu den Bildern. Optional **Tonspur danach löschen**:
  nur nach gespeicherter Transkription; die Markierung bleibt („Ton gelöscht“).
  Löschen geht auch jederzeit von Hand, mit oder ohne Transkript: **🗑** hier
  (alle) oder bei der einzelnen Markierung.
- **Text in den Kamerabildern erkennen** (Schilder, Typenschilder,
  Beschriftungen): liest das *Kamerabild*, nicht das Wärmebild, mit PP-OCRv5
  (PaddleOCR, ≈ 13 MB, lateinische Schrift mit Umlauten). Das ist für Fotos
  gemacht: auch schräge, kleine, dunkle oder auf dem Kopf stehende Schrift.
  Damit nicht jedes Bild gelesen werden muss, werden die Bilder nach Szenen
  gruppiert und je Szene die zwei schärfsten gelesen (etwa 1–2 s je Bild);
  unsichere Zeilen fallen weg, gleiche Texte stehen einmal da. Ergebnis:
  `ocr.json`. Tipp: Für kleine Typenschilder kurz ruhig und nah davor halten.
  Mit einer **FLIR ONE** werden beide Bildquellen gelesen: das Bild ihrer
  eigenen Kamera und die HD-Fotos der Handykamera (diese Zeilen haben
  `"source": "phone"`).
- **⤓ Dokumentation (.zip):** das Paket zum Weitergeben:
  - `Bericht.html` – Kurzfassung, Ablauf (Orte, Markierungen, Gesagtes,
    gelesene Texte mit Uhrzeit), Bilder der wichtigen Momente (Wärmebild,
    Kamerabild mit markiertem Text, Überlagerung), das ganze Gesprochene und
    alle Texte;
  - `bericht.md` – dasselbe als Markdown, für Agenten und Weiterverarbeitung;
  - `bilder/` und `daten/` (session.json, markers.jsonl, transcript.json,
    ocr.json, frames.csv, README.md, …). Die großen Rohdaten (alle Bilder,
    Ton) gibt es weiterhin über **Rohdaten**.

`frames.csv` bekommt die Spalten `speech` (was in dem Moment gesagt wurde) und
`text_in_picture` (im Kamerabild gelesen), sobald Transkript bzw. Texte
gespeichert sind (App und Desktop; im Web-Viewer stehen sie in den JSON-Dateien
und im Bericht).

### Alle Messungen auf einmal (auch für Agenten)

Ein Befehl transkribiert **alle** Messungen eines Ordners, liest die Schrift in
den Kamerabildern und schreibt Zusammenfassungen. Ohne App, ohne Klicken:

```sh
curl -fsSL https://raw.githubusercontent.com/tna76874/isotherm/main/packaging/nachbereiten.sh | sh -s -- ORDNER
```

`ORDNER` ist ein Ordner mit Messungen (Unterordner werden durchsucht) oder mit
exportierten `.tar`-Dateien (**Rohdaten**, auch in Teilen); die werden daneben entpackt.

> **Die Tonspuren werden danach gelöscht.** Wer sie behalten will, hängt
> `--ton-behalten` an. Gelöscht wird erst, wenn der Text gespeichert ist, und nur,
> wenn wirklich etwas verstanden wurde. Exportierte `.tar` bleiben unverändert,
> also auch mit ihrem Ton.

| Ergebnis | Inhalt |
|---|---|
| `overview.md` (im Ordner) | Tabelle aller Messungen mit Dauer, Temperaturen, Orten |
| `summary.md` (je Messung) | Gesagtes, gelesene Texte, Orte und Markierungen der Reihe nach, mit den Temperaturen in dem Moment |
| `transcript.json`, `ocr.json`, `frames.csv` | dieselben Dateien wie aus der App |

- **Für Agenten:** zuerst `overview.md`, dann die passende `summary.md` lesen,
  statt Ton, Bilder oder die großen Tabellen zu öffnen. Die Ausgabe ist eine Zeile
  je Messung, der Rückgabewert 0 = alles fertig, 1 = etwas ist fehlgeschlagen.
- Schon Fertiges wird übersprungen; nach einem Abbruch einfach neu starten.
- Weitere Angaben: `--probe` (nur zeigen, was zu tun wäre), `--nur-ton`,
  `--nur-text`, `--modell schnell|genau|sehr-genau`, `--sprache english` oder
  `auto`, `--neu` (Schrift noch einmal lesen).
- **Es wird nichts installiert:** Programmteile und Modelle (zusammen etwa 1 GB)
  liegen in `isotherm-werkzeug` im aktuellen Ordner. **Entfernen:** Ordner löschen.
  Messdaten verlassen den Rechner nicht. Läuft unter Linux und auf Macs mit
  Apple-Chip; auf anderen Systemen mit installiertem Node ab 22.18.
- Aus einer Kopie des Projekts: `packaging/nachbereiten.sh ORDNER`.

## Messungen im Browser ansehen (Web-Viewer)

**https://tna76874.github.io/isotherm/viewer/**: Messungen ohne Installation
auswerten, am PC, auf dem Tablet oder auf dem Handy.

1. In der Isotherm-App die Messung öffnen und **„⤓ Rohdaten“** antippen. Das
   speichert eine `.tar`-Datei (oder mehrere Teile).
2. Im Web-Viewer **„⤒ Messung importieren“** klicken und die Datei wählen, bei
   Teilen alle zusammen.
3. Die Auswertung sieht aus wie in der App: durchblättern und abspielen,
   Punkte und Felder mit Verlauf und CSV, Foto, Kamerabild überblenden,
   Tonspuren anhören.

Die Messungen bleiben **nur im Speicher dieses Browsers** auf diesem Gerät. Es
wird nichts hochgeladen, GitHub liefert nur die leere Seite aus. Beim nächsten
Besuch sind sie noch da. Mit **„Dauerhaft speichern“** oben bittet der Viewer
den Browser, sie nicht von selbst zu löschen, wenn der Platz knapp wird. Eine
lange Messung wird beim ersten Öffnen einmal eingelesen, danach öffnet sie
sofort.

Die Auswertung ist derselbe Rust-Code wie im Programm (als WebAssembly), die
Zahlen sind also gleich. Der Viewer wird bei jedem Release mit gebaut und
zusammen mit dem Flatpak-Repository auf GitHub Pages veröffentlicht. Lokal
bauen und ansehen: `make viewer` (öffnet http://localhost:8090).

## Messungen auf ein anderes Gerät bringen

In der Messung **„⤓ Rohdaten“** laden (eine `.tar`-Datei mit allen Rohdaten),
die Datei auf das andere Gerät bringen und dort unter **Messungen → „⤒ Messung
importieren“** auswählen – am PC wie in der Android-App. Die Messung erscheint
danach in der Liste mit allem, was dazugehört (Markierungen, Halo-Korrektur,
Kamera-Ausrichtung). Dieselbe Messung ein zweites Mal zu importieren wird
abgelehnt.

**In mehreren Teilen:** Lange Messungen werden viele GB groß. Beim Laden der
Rohdaten lässt sich unter **Aufteilen** die Größe der Teile wählen, z. B. für
USB-Sticks mit FAT32 (höchstens 4 GB je Datei). Es entstehen `….tar.001`,
`….tar.002`, … Beim Importieren **alle Teile zusammen auswählen**; fehlt einer,
sagt die App welcher. Von Hand zusammensetzen: `cat ….tar.* > messung.tar`. Eine
Obergrenze für die Größe einer Messung gibt es nicht.

**Nur einen Teil:** Im Rohdaten-Dialog **Ausschnitt** wählen (oder in der
Auswertung neben „Ganze Messung“ auf **⤓ Ausschnitt**). Dann gilt der
Zeitraum der Auswertung („Anfang/Ende = aktuelles Bild“), wahlweise nur jedes
n-te Bild und ohne Kamerabilder, Ton, Sensordaten oder FLIR-Rohwerte, auf
Wunsch zusätzlich als NumPy-Datei (`frames.npy` in °C und `markers.csv`, wie
`isotherm export --celsius`). Der Ausschnitt ist eine eigene Messung
(`<id>_teil_<von>-<bis>s`, in `session.json` steht unter `excerpt`, woraus er
stammt) und lässt sich wie jede andere importieren. Er wird auf dem Gerät nur
vorübergehend angelegt (`data/.exports`, nach einem Tag gelöscht).

**Fortschritt:** Im eigenen Fenster der Desktop-App speichert Isotherm selbst
nach `~/Downloads/Isotherm` (bzw. `%USERPROFILE%\Downloads\Isotherm`) und
zeigt, wie weit es ist; in der Android-App ebenso (Downloads/Isotherm). Im
Browser zeigt dessen Download-Liste den Fortschritt.

**Ordner importieren …** nimmt den Ordner einer Messung direkt, z. B. aus der
Nextcloud heruntergeladen. Bequemer geht es mit dem
[Abgleich über die Nextcloud](#nextcloud-messungen-auf-allen-geräten).

## Export für Python

```sh
isotherm export <session-id oder -pfad> [--celsius] [--no-flatfield] [--every N] [-o DIR]
```

Schreibt nach `<session>/export/`:

- `frames.npy`: Array `(N, 192, 256)`, `uint16` roh (bzw. `float32` °C mit `--celsius`),
  Halo-Korrektur angewendet
- `frames.csv`: pro Bild Zeit, Min/Max/Mittel/Mitte und Lage von Min/Max
- `markers.csv`: Markierungen mit `frame_index` in `frames.npy`

Funktioniert auch mit einem heruntergeladenen und entpackten `.tar` vom Handy.

```python
import numpy as np, pandas as pd
frames = np.load("export/frames.npy", mmap_mode="r") / 64 - 273.15
meta   = pd.read_csv("export/frames.csv")
marks  = pd.read_csv("export/markers.csv")
for _, m in marks.iterrows():
    print(m.label, frames[m.frame_index].max())
```

## HTTP-API

| Methode | Pfad | |
|---|---|---|
| GET | `/ws` | WebSocket, ein Binärpaket `ISO1` pro Bild |
| GET | `/api/status` | Kamera, Korrektur, laufende Messung, freier Speicher |
| GET | `/api/diagnostics` | Version, System, letzte Logzeilen (für Fehlerberichte) |
| POST | `/api/calibrate` | `{frames, radius}`, wartet bis fertig, liefert Bericht |
| POST/DELETE | `/api/correction` | `{enabled}` / Kalibrierung löschen |
| POST | `/api/session/start` | `{name, notes, every, projects?}` (ohne `projects`: die für neue Messungen gewählten) |
| POST | `/api/session/marker` | `{label, kind, note, sensors?}` |
| POST | `/api/session/sensors` | beliebiges JSON-Objekt → eine Zeile in `sensors.jsonl` (mit `seq`, `server_ms`) |
| PUT | `/api/sessions/{id}/files/{name}` | nachträglich schreiben: `camera.jsonl`, `camera.orig.jsonl` (nur einmal), `transcript.json`, `ocr.json`; erneuert `frames.csv`/`README.md` |
| DELETE | `/api/sessions/{id}/files/voice-….…` | Tonspur löschen (Markierung bleibt mit `audio_deleted`) |
| POST | `/api/session/motion` | Zeilen `time_ms,sensor,v0,v1,v2,v3,v4,accuracy` → `motion.csv` |
| POST | `/api/session/motion-info` | JSON: welche Sensoren das Gerät hat → `sensors.json` |
| POST | `/api/session/orientation` | `{"turn":0-3,"flip":bool}`: Ausrichtung ab dem nächsten Bild |
| POST | `/api/session/camera?seq=…` | JPEG: Kamerabild zum Wärmebild `seq` (mit `width`, `height`, `t` = Abbildung) |
| POST | `/api/session/stop` | |
| GET | `/api/sessions` | Liste |
| GET/POST | `/api/remote` | Fernsteuerung: Zustand mit Port, Adressen und Code / `{on, protect}` (nur am Gerät selbst); andere Geräte melden sich mit `/?code=…` an |
| GET/PATCH/DELETE | `/api/sessions/{id}` | Metadaten + Markierungen / `{name, notes, projects}` / löschen |
| GET | `/api/sessions/{id}/timeline?max=1500` | Min/Mittel/Max über die Zeit |
| GET | `/api/sessions/{id}/frames/{i}[?raw=1]` | Einzelbild als `ISO1`-Paket |
| POST | `/api/sessions/{id}/track` | `{rois:[{kind,x,y,r,w,h,follow}], from, to, max_samples, corrected}` |
| GET/PUT | `/api/sessions/{id}/analysis` | gespeicherte Auswertung |
| GET | `/api/sessions/{id}/archive?size=…` | Größe des `.tar`, Anzahl der Teile bei `size` Bytes je Teil und ein `tag` für genau diesen Stand |
| GET | `/api/sessions/{id}/download[?size=…&part=1…&tag=…]` | alle Dateien als `.tar`, oder ein Teil davon (409, wenn sich seit `tag` etwas geändert hat) |
| POST | `/api/sessions/{id}/excerpt` | `{from_ms?, to_ms?, every, pictures, sound, sensors, counts, numpy}` → `{key, session}`: Ausschnitt als eigene Messung |
| GET | `/api/excerpts/{key}/archive`, `/api/excerpts/{key}/download` | wie oben, für den Ausschnitt |
| GET/POST/DELETE | `/api/save` | nur im eigenen Fenster der Desktop-App: Fortschritt / `{session` oder `excerpt, size?, parts?, tag?}` in den Download-Ordner speichern / abbrechen |
| GET | `/api/nextcloud` | Abgleich: Konten, Speicherorte, Projekte, Fortschritt, Fehler, Messungen nur in der Cloud (nicht über die Fernsteuerung) |
| POST | `/api/nextcloud/…` | `login {server}`, `link {code}`, `cancel`, `settings {auto, wifi_only, download}`, `folders {host, path}`, `hosts/remove {id}`, `endpoints {id?, name, host, folder}`, `endpoints/remove {id}`, `endpoints/default {id}`, `projects {id?, name, endpoint}`, `projects/remove {id}`, `sync {full}`, `fetch {id}`, `evict {id}` (vom Gerät löschen) |
| GET/POST | `/api/device` | Dieses Gerät: Name, wer misst, Projekte für neue Messungen `{name, operator, projects}` |

## Lizenz

MIT, siehe [LICENSE](LICENSE). Mitgelieferte Schriften (Nunito, Noto Color
Emoji): SIL Open Font License.
