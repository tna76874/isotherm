//! Which camera recorded: the USB identity read from the device itself, and
//! what the manufacturer documents about the model (data sheet values, how
//! temperatures come about, sources). Both go into session.json (`camera.usb`,
//! `camera.model`), so a measurement can show later what it was made with.
//!
//! The full explanation with all sources is in docs/kameras.md; the texts here
//! are a short form of it and must stay in step with it.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Identity of a USB camera as it reports itself (device descriptor and its
/// strings). Read from the device; nothing here is guessed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsbInfo {
    /// idVendor, 4 hex digits, e.g. "0bda".
    pub vendor_id: String,
    /// idProduct, 4 hex digits.
    pub product_id: String,
    /// bcdDevice: the device's release number (firmware/hardware revision
    /// as the manufacturer counts it), e.g. "1.00".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    /// Serial number string, if the camera has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// How it was read: "usb" (descriptors from the device), "sysfs" (the
    /// Linux kernel's copy of them) or "windows" (ids from the device path).
    pub source: String,
}

impl UsbInfo {
    pub fn id(&self) -> (u16, u16) {
        let h = |s: &str| u16::from_str_radix(s, 16).unwrap_or(0);
        (h(&self.vendor_id), h(&self.product_id))
    }

    /// From an 18-byte USB device descriptor; strings filled in by the caller.
    pub fn from_device_descriptor(d: &[u8], source: &str) -> Option<Self> {
        if d.len() < 18 || d[1] != 1 {
            return None;
        }
        let w = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
        Some(Self {
            vendor_id: format!("{:04x}", w(8)),
            product_id: format!("{:04x}", w(10)),
            release: Some(bcd(w(12))),
            source: source.into(),
            ..Default::default()
        })
    }
}

impl UsbInfo {
    /// From a Windows device path such as `\\?\usb#vid_0bda&pid_5830&mi_00#…`
    /// (Media Foundation's symbolic link): only the ids are in it.
    pub fn from_windows_link(link: &str) -> Option<Self> {
        let l = link.to_ascii_lowercase();
        let hex = |key: &str| {
            let at = l.find(key)? + key.len();
            let v = l.get(at..at + 4)?;
            v.bytes().all(|b| b.is_ascii_hexdigit()).then(|| v.to_string())
        };
        Some(Self { vendor_id: hex("vid_")?, product_id: hex("pid_")?, source: "windows".into(), ..Default::default() })
    }
}

/// bcdDevice 0x0100 → "1.00".
pub fn bcd(v: u16) -> String {
    format!("{:x}.{:02x}", v >> 8, v & 0xff)
}

/// When the sources were looked at.
const CHECKED: &str = "2026-12-21";

pub const TC001_VID: u16 = 0x0bda;
pub const TC001_PID: u16 = 0x5830;

/// The model, as far as the device tells: data sheet values, temperature
/// method and sources (JSON, stored as it is in session.json). `uvc`: a
/// UVC camera with the 256×384 picture (thermal image above, temperatures below).
pub fn model(usb: Option<&UsbInfo>, kind: Kind) -> Option<Value> {
    let id = usb.map(UsbInfo::id);
    match kind {
        Kind::FlirOne => Some(flir_one(id)),
        Kind::Uvc256 => Some(tc001(id)),
        Kind::Other => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// FLIR ONE (09cb:1996), read over USB with the Lepton telemetry.
    FlirOne,
    /// UVC camera giving 256×384 YUYV: picture above, temperatures below.
    Uvc256,
    Other,
}

fn tc001(id: Option<(u16, u16)>) -> Value {
    let known_id = id == Some((TC001_VID, TC001_PID));
    json!({
        "id": "topdon-tc001",
        "name": "TOPDON TC001",
        "identified_by": if known_id {
            "USB-Kennung 0bda:5830 und Bildformat 256×384 YUYV (Wärmebild oben, Temperaturwerte unten)"
        } else {
            "Bildformat 256×384 YUYV (Wärmebild oben, Temperaturwerte unten); USB-Kennung nicht 0bda:5830"
        },
        "identification_note": "Die USB-Kennung 0bda:5830 und das Bildformat haben auch baugleiche Kameras anderer Marken mit demselben Modul (z. B. InfiRay P2 Pro). Das Modell ist daraus nur wahrscheinlich, nicht sicher; Hersteller, Produkt und Seriennummer unter camera.usb stammen vom Gerät selbst.",
        "datasheet": {
            "detector": "im Datenblatt nicht angegeben",
            "spectral_range_um": "8–14",
            "resolution": "256 × 192",
            "pixel_pitch_um": 12,
            "netd": "< 40 mK @ 25 °C, F#1.0, 25 Hz",
            "frame_rate_hz": 25,
            "object_range_c": "−20 … 150 °C und 150 … 550 °C (zwei Bereiche, in der App umzuschalten)",
            "accuracy": "±2 °C oder ±2 % (der größere Wert); unter 100 °C laut Datenblatt Fehler < ±1 °C",
            "field_of_view": "56,0° × 42,2° (Diagonale 71,3°)",
            "distance_note": "Messentfernung bis 5 m (Entfernungskorrektur der Hersteller-App bis 5 m)",
            "shutter": "Automatischer Shutter: regelmäßige interne Kalibrierung",
            "emissivity_setting": "0–1,0, in der Hersteller-App einstellbar",
        },
        "temperature_method": "Die Kamera liefert ein 256×384-YUYV-Bild. Die untere Hälfte (256×192) enthält je Pixel einen 16-Bit-Wert (little-endian) in 1/64 Kelvin; Isotherm rechnet °C = Wert / 64 − 273,15 (isotherm-core, raw_to_celsius). Format und Umrechnung stehen im Android Development Document des TOPDON-SDK (S. 5, S. 8, S. 14; allgemeines SDK-Handbuch, Modul Tiny1c, TC001 nicht namentlich genannt) und so auch in der Community-Software (PyThermalCamera). Isotherm sendet der Kamera keine Befehle (keine Umschaltung der Verstärkung, keine Parameter) Firmware-Stand und die in der Kamera gespeicherten Parameter (Verstärkung, Emissionsgrad, Luft- und reflektierte Temperatur, Transmission, Entfernung) liest Isotherm unter Linux und Android beim Anschließen nur aus und speichert sie unter camera.module (noch nicht mit echter Kamera geprüft, siehe docs/kameras.md). Laut API-Doku des SDK (InfiSense, IRCMD.setPropTPDParams) ist die Korrektur für Entfernung und Umgebung ab Firmware 3.05 nicht mehr im Modul, sondern nur in der App-Software (IRUtils.temperatureCorrection); bei aktueller Firmware sind die gespeicherten Werte also ohne diese Korrektur.",
        "vendor_documented": true,
        "sources": [
            {
                "title": "TOPDON TC001 Product Profile V2 (Datenblatt)",
                "url": "https://web-file.topdon.com/topdon-web/information_download/TC001-Product-Profile-V2.pdf",
                "used_for": "Spektralbereich, Auflösung, Pixelgröße, NETD, Bildrate, Messbereiche (S. 4), Genauigkeit (S. 4, S. 7), Messentfernung und Shutter (S. 16–18)",
                "checked": CHECKED,
            },
            {
                "title": "TOPDON Knowledge Base: Portable Thermal Imager (TC001)",
                "url": "https://service.topdon.com/portal/en/kb/articles/portable-thermal-imager",
                "used_for": "Sichtfeld (1.15), Emissionsgrad 0–1,0 (1.42), Messentfernung 5 m (1.44), Genauigkeit ±2 % (1.45)",
                "checked": CHECKED,
            },
            {
                "title": "TOPDON Technology: Android Development Document (English Version 20231110), Repository Thermal",
                "url": "https://github.com/TopdonTechnology/Thermal/blob/main/Android%20Development%20Document%20(English%20Version%2020231110).pdf",
                "used_for": "Bildformat 256×384 = Bild + Temperatur (S. 5, S. 14), Umrechnung Wert/64 − 273,15 (S. 8), Modul Tiny1c (S. 3), Nachkorrektur in der Software (S. 6, S. 10), Verstärkung und Überbelichtungsschutz (S. 11, S. 13)",
                "checked": CHECKED,
            },
            {
                "title": "TOPDON/InfiSense: ANDROID_SDK_USB_IR_1.3.7.zip (API-Doku IRCMD, IRUtils, CommonParams.PropTPDParams)",
                "url": "https://github.com/TopdonTechnology/Thermal/blob/main/ANDROID_SDK_USB_IR_1.3.7.zip",
                "used_for": "Parameter der Firmware (Emissionsgrad, Luft-/reflektierte Temperatur, Transmission, Entfernung, Verstärkung), Wegfall der Korrektur im Modul ab Firmware 3.05, Korrektur in Software, Nachkalibrierung in der Kamera",
                "checked": CHECKED,
            },
            {
                "title": "PyThermalCamera (Les Wright), src/tc001v4.2.py",
                "url": "https://github.com/leswright1977/PyThermalCamera",
                "used_for": "Aufbau des Bildes (obere Hälfte Bild, untere Hälfte Temperaturen) und Umrechnung (Wert/64 − 273,15); Community, nicht Hersteller",
                "checked": CHECKED,
            },
            {
                "title": "EEVblog-Forum: InfiRay and their P2 Pro discussion (LeoDJ, Ableitung des Formats)",
                "url": "https://www.eevblog.com/forum/thermal-imaging/infiray-and-their-p2-pro-discussion/200/",
                "used_for": "Herkunft des Formats; Community, nicht Hersteller",
                "checked": CHECKED,
            },
        ],
        "docs": "docs/kameras.md#topdon-tc001",
    })
}

fn flir_one(id: Option<(u16, u16)>) -> Value {
    let p = isotherm_core::flirone::Planck::FLIR_ONE_GEN3;
    json!({
        "id": "flir-one-gen3",
        "name": "FLIR ONE (3. Generation, Android)",
        "identified_by": match id {
            Some((v, d)) => format!("USB-Kennung {v:04x}:{d:04x}"),
            None => "USB-Kennung 09cb:1996".to_string(),
        },
        "identification_note": "09cb:1996 melden die FLIR ONE der 3. Generation (auch Pro/Edge-Vorgänger mit gleichem Protokoll). Welche Variante genau, steht in camera.usb (Produkt, Seriennummer) vom Gerät selbst.",
        "datasheet": {
            "detector": "FLIR Lepton: ungekühlter VOx-Mikrobolometer, 17 µm",
            "spectral_range_um": "8–14",
            "resolution": "80 × 60 (Wärmebild); 1440 × 1080 (Sichtbild)",
            "pixel_pitch_um": 17,
            "netd": "MRDT 150 mK (FLIR ONE); Lepton < 50 mK",
            "frame_rate_hz": 8.7,
            "object_range_c": "−20 … 120 °C",
            "accuracy": "±3 °C oder ±5 % (typisch, Prozent der Differenz zwischen Umgebungs- und Objekttemperatur), gültig 60 s nach dem Einschalten bei 15–35 °C Gerätetemperatur und 5–120 °C Objekttemperatur",
            "field_of_view": "50° ± 1° × 38° ± 1°",
            "operating_temperature_c": "0 … 35 °C",
            "focus": "fest, 15 cm bis unendlich",
            "shutter": "automatisch/manuell; der Lepton gleicht beim Start, alle 3 min und bei 1,5 °C Temperaturänderung ab (FFC)",
        },
        "temperature_method": format!(
            "Die Kamera liefert 14-Bit-Zählwerte (80×60) und eine Telemetriezeile des Lepton. Isotherm rechnet sie mit der Planck-Formel T = B / ln(R1 / (R2 · (4·Zählwert + O + dO)) + F) − 273,15 um, Konstanten R1 = {}, R2 = {}, B = {}, F = {}, O = {} (aus den radiometrischen JPEGs der FLIR ONE, ExifTool). Zum Versatz O kommt ein Zusatz dO, der so nachgeführt wird, dass der Mittelwert der Zählwerte im Spotmeter-Bereich die Spotmeter-Temperatur des Lepton ergibt (Telemetrie Zeile C, Wörter 50–57: Mittel/Max/Min in Kelvin × 100 und der Bereich; geglättet, jedes neue Bild mit Gewicht 0,1; je Bild in flirone.jsonl). Der Lepton rechnet dort mit Emissionsgrad 1 (Telemetrie Zeile B, Wort 19: 8192 = 1,0), die Werte sind also Strahlungstemperaturen eines schwarzen Körpers. Gespeichert wird T in 1/64 Kelvin wie bei den anderen Kameras. Bilder während des Shutter-Abgleichs (FFC) werden verworfen. Diese Umrechnung ist nicht von FLIR für die FLIR ONE dokumentiert; die Telemetrie und der Spotmeter sind im Lepton-Datenblatt beschrieben.",
            p.r1, p.r2, p.b, p.f, p.o
        ),
        "vendor_documented": false,
        "sources": [
            {
                "title": "FLIR ONE Gen 3 Datasheet",
                "url": "https://flir.netx.net/file/asset/5654/original/attachment",
                "used_for": "Auflösung, Messbereich, Genauigkeit, Betriebstemperatur, Bildrate, Sichtfeld, Fokus, MRDT, Pixelgröße, Spektralbereich",
                "checked": CHECKED,
            },
            {
                "title": "FLIR Lepton with Radiometry Engineering Datasheet, 500-0763-01-09 Rev 110",
                "url": "https://cdn.sparkfun.com/assets/8/b/a/2/d/lepton-engineering-datasheet---with-radiometry.pdf",
                "used_for": "Detektor, NETD, Genauigkeit des Lepton (S. 10), FFC (S. 23–24), Telemetrie: Spotmeter, Emissionsgrad, FPA-Temperatur (S. 28–34)",
                "checked": CHECKED,
            },
            {
                "title": "ExifTool: FLIR Tags (Planck R1, B, F, O, R2)",
                "url": "https://exiftool.org/TagNames/FLIR.html",
                "used_for": "Bedeutung der Planck-Konstanten in radiometrischen FLIR-JPEGs",
                "checked": CHECKED,
            },
            {
                "title": "ExifTool-Forum, Thema 16514 (Planck-Konstanten einer FLIR ONE Gen 3)",
                "url": "https://exiftool.org/forum/index.php?topic=16514.0",
                "used_for": "Werte R1, B, F, O, R2 der FLIR ONE Gen 3; Community, nicht Hersteller",
                "checked": CHECKED,
            },
            {
                "title": "Thermimage (R): raw2temp",
                "url": "https://rdrr.io/cran/Thermimage/man/raw2temp.html",
                "used_for": "Planck-Formel für FLIR-Rohwerte",
                "checked": CHECKED,
            },
        ],
        "docs": "docs/kameras.md#flir-one-3-generation",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_descriptor() {
        let mut d = [0u8; 18];
        d[0] = 18;
        d[1] = 1;
        d[8..10].copy_from_slice(&0x0bdau16.to_le_bytes());
        d[10..12].copy_from_slice(&0x5830u16.to_le_bytes());
        d[12..14].copy_from_slice(&0x0123u16.to_le_bytes());
        let u = UsbInfo::from_device_descriptor(&d, "usb").unwrap();
        assert_eq!((u.vendor_id.as_str(), u.product_id.as_str()), ("0bda", "5830"));
        assert_eq!(u.release.as_deref(), Some("1.23"));
        assert_eq!(u.id(), (TC001_VID, TC001_PID));
        let m = model(Some(&u), Kind::Uvc256).unwrap();
        assert_eq!(m["id"], "topdon-tc001");
        assert!(m["sources"].as_array().unwrap().len() >= 3);
        let w = UsbInfo::from_windows_link(r"\\?\USB#VID_0BDA&PID_5830&MI_00#6&1&0000#{guid}").unwrap();
        assert_eq!(w.id(), (TC001_VID, TC001_PID));
        assert!(model(None, Kind::FlirOne).unwrap()["temperature_method"].as_str().unwrap().contains("1426.9"));
    }
}
