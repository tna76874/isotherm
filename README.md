# Isotherm

Live-Wärmebild im Browser für 256×192-UVC-Wärmebildkameras (USB-ID `0bda:5830`),
mit Aufzeichnung von Messungen und Halo-Korrektur.

- **Live-Ansicht**: Rohdaten (1/64 K) werden unverändert an den Browser
  gestreamt und dort per WebGL eingefärbt. Paletten, Auto-/fester Bereich,
  Min/Max/Mitte, Temperatur unter dem Mauszeiger, Foto als PNG.
- **Messung**: kontinuierliche, verlustfreie Aufzeichnung aller Rohdaten
  plus Markierungen (Ort, Markierung, Foto) mit Zeitstempel.
- **Halo-Korrektur**: Flat-Field-Kalibrierung auf eine gleichmäßige Fläche,
  live abgezogen; Aufnahmen bleiben roh, die Kalibrierung wird mitgespeichert.
- **Export** nach NumPy/CSV für die Analyse.

## Aufbau

```
crates/isotherm-core    Frame-Dekodierung, Temperaturen, Flat-Field, Aufnahmeformat (keine Abhängigkeiten zu Hardware)
crates/isotherm-server  Binary `isotherm`: V4L2-Erfassung, HTTP/WebSocket-Server, Export
web/                    Svelte + WebGL-Oberfläche
```

## Bauen und starten

Am einfachsten mit `make` (zeigt alle Befehle). `make run` installiert fehlende
Pakete, baut alles und startet; `make demo` geht ohne Kamera. Weitere:
`make clip`, `make replay`, `make sessions`, `make export SESSION=<id>`,
`make test`, `make static` (Paket für andere x86_64-Rechner), `make pi`.

Von Hand:

```sh
npm --prefix web ci && npm --prefix web run build
cargo build --release
./target/release/isotherm                 # erste passende /dev/video*, Port 8080
./target/release/isotherm -d /dev/video0  # bestimmtes Gerät
./target/release/isotherm --demo          # ohne Kamera, synthetische Bilder
./target/release/isotherm --replay data/sessions/<id>   # Messung abspielen
./target/release/isotherm --replay clip.yuyv            # Rohmitschnitt abspielen
```

Dann `http://<rechner>:8080` öffnen. Daten liegen unter `./data` (`--data`).

Für einen Rechner mit älterer glibc (z. B. Raspberry Pi OS, ältere Ubuntu):
statisch bauen mit `cargo build --release --target x86_64-unknown-linux-musl`
bzw. `aarch64-unknown-linux-gnu` für den Pi.

Entwicklung der Oberfläche mit Hot-Reload: Server starten, dann
`npm --prefix web run dev` (leitet `/api` und `/ws` an Port 8080 weiter).

Einen Rohmitschnitt der Kamera zum Testen erzeugen:

```sh
v4l2-ctl -d /dev/video0 --set-fmt-video=width=256,height=384,pixelformat=YUYV \
  --stream-mmap --stream-count=75 --stream-to=clip.yuyv
```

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
zum Median, nicht die absolute Temperatur.

## Daten

```
data/
  flatfield.bin                       aktuelle Kalibrierung
  sessions/2026-12-18_153012_<name>/
    session.json                      Metadaten: Name, Notizen, Kamera, Zeiten, Zähler
    frames.isr                        alle Rohbilder, verlustfrei komprimiert
    markers.jsonl                     eine Markierung pro Zeile (time_ms, seq, kind, label, note)
    flatfield-<seq>.bin               Kalibrierung, gültig ab Bild <seq>
```

Temperatur: `°C = raw / 64 − 273.15`. Speicherbedarf mit echten Daten etwa
53 kB pro Bild, bei 25 fps rund 4,8 GB pro Stunde (Aufnahmerate 5 fps oder 1 fps
in der Oberfläche wählbar). Wird die Platte zu langsam, werden Bilder verworfen
und in `dropped` gezählt; das Livebild läuft weiter.

Formatdetails: `crates/isotherm-core/src/record.rs` (Aufnahme),
`flatfield.rs` (Kalibrierung), `lib.rs` (`wire`, WebSocket-Paket).

## Export und Analyse

```sh
isotherm export <session-id oder -pfad> [--celsius] [--no-flatfield] [--every N] [-o DIR]
```

Schreibt nach `<session>/export/`:

- `frames.npy`: Array `(N, 192, 256)`, `uint16` roh (bzw. `float32` °C mit `--celsius`),
  Halo-Korrektur angewendet
- `frames.csv`: pro Bild Zeit, Min/Max/Mittel/Mitte und Lage von Min/Max
- `markers.csv`: Markierungen mit `frame_index` in `frames.npy`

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
| GET | `/api/status` | Kamera, Korrektur, laufende Messung |
| POST | `/api/calibrate` | `{frames, radius}`, wartet bis fertig, liefert Bericht |
| POST/DELETE | `/api/correction` | `{enabled}` / Kalibrierung löschen |
| POST | `/api/session/start` | `{name, notes, every}` |
| POST | `/api/session/marker` | `{label, kind, note}` |
| POST | `/api/session/stop` | |
| GET | `/api/sessions`, `/api/sessions/{id}` | Liste / Metadaten + Markierungen |

Tastatur in der Oberfläche: `M` Markierung, `P` Foto.
