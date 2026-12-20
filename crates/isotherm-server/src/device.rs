//! This device and the person using it. Every new measurement notes them in
//! its session.json (`device`), so that one can tell later where a measurement
//! in a shared Nextcloud folder comes from. Kept in `device.json`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::session::{DeviceInfo, ProjectRef};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    /// Made once, stays with this installation.
    pub id: String,
    /// Given by the user; empty: the computer's or phone's own name.
    pub name: String,
    /// Who measures.
    pub operator: String,
    /// New measurements belong to these projects.
    pub projects: Vec<ProjectRef>,
}

impl Device {
    pub fn name(&self) -> String {
        let n = self.name.trim();
        if n.is_empty() {
            default_name()
        } else {
            n.to_string()
        }
    }

    /// For session.json.
    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            id: self.id.clone(),
            name: self.name(),
            operator: self.operator.trim().to_string(),
            os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            model: model(),
            app: env!("CARGO_PKG_VERSION").into(),
        }
    }
}

pub struct Store {
    path: PathBuf,
    device: Mutex<Device>,
}

impl Default for Store {
    fn default() -> Self {
        Self { path: PathBuf::new(), device: Mutex::new(Device { id: new_id(), ..Default::default() }) }
    }
}

impl Store {
    /// Reads `device.json` in `dir`; a new device gets its id now.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("device.json");
        let mut d: Device = fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let new = d.id.is_empty();
        if new {
            d.id = new_id();
        }
        let s = Self { path, device: Mutex::new(d.clone()) };
        if new {
            if let Err(e) = s.save(&d) {
                tracing::warn!("device.json: {e}");
            }
        }
        s
    }

    pub fn get(&self) -> Device {
        self.device.lock().unwrap().clone()
    }

    /// Changes and keeps it.
    pub fn update(&self, f: impl FnOnce(&mut Device)) -> std::io::Result<Device> {
        let mut d = self.device.lock().unwrap();
        let mut new = d.clone();
        f(&mut new);
        new.projects = crate::session::clean_projects(&new.projects);
        self.save(&new)?;
        *d = new.clone();
        Ok(new)
    }

    fn save(&self, d: &Device) -> std::io::Result<()> {
        if self.path.as_os_str().is_empty() {
            return Ok(());
        }
        if let Some(p) = self.path.parent() {
            fs::create_dir_all(p)?;
        }
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(d).map_err(std::io::Error::other)?)?;
        fs::rename(tmp, &self.path)
    }
}

/// 16 hex digits.
pub fn new_id() -> String {
    let mut b = [0u8; 8];
    if getrandom::fill(&mut b).is_err() {
        // Not secret, only different.
        let t = crate::capture::now_ms() ^ (std::process::id() as u64) << 40;
        b = t.to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The phone model on Android.
#[cfg(target_os = "android")]
fn model() -> Option<String> {
    let prop = |name: &str| -> Option<String> {
        let key = std::ffi::CString::new(name).ok()?;
        let mut buf = [0u8; 92];
        let n = unsafe { libc::__system_property_get(key.as_ptr(), buf.as_mut_ptr() as *mut libc::c_char) };
        (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).trim().to_string()).filter(|s| !s.is_empty())
    };
    match (prop("ro.product.manufacturer"), prop("ro.product.model")) {
        (Some(maker), Some(m)) if !m.to_lowercase().starts_with(&maker.to_lowercase()) => Some(format!("{maker} {m}")),
        (_, Some(m)) => Some(m),
        (m, None) => m,
    }
}

#[cfg(not(target_os = "android"))]
fn model() -> Option<String> {
    None
}

/// The computer's name, or the phone model.
pub fn default_name() -> String {
    #[cfg(target_os = "android")]
    if let Some(m) = model() {
        return m;
    }
    #[cfg(windows)]
    if let Ok(n) = std::env::var("COMPUTERNAME") {
        return n;
    }
    #[cfg(all(unix, not(target_os = "android")))]
    {
        let mut buf = [0u8; 256];
        if unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) } == 0 {
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            let n = String::from_utf8_lossy(&buf[..end]).trim().to_string();
            if !n.is_empty() && n != "localhost" {
                return n;
            }
        }
    }
    "Isotherm".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_its_id() {
        let dir = std::env::temp_dir().join(format!("isotherm-device-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let a = Store::load(&dir);
        let id = a.get().id;
        assert_eq!(id.len(), 16);
        a.update(|d| {
            d.operator = "Anna".into();
            d.projects = vec![ProjectRef { id: "p".into(), name: "P".into() }, ProjectRef { id: "p".into(), name: "P".into() }];
        })
        .unwrap();
        let b = Store::load(&dir);
        assert_eq!((b.get().id, b.get().operator, b.get().projects.len()), (id, "Anna".into(), 1));
        let info = b.get().info();
        assert!(!info.name.is_empty() && info.os.contains(std::env::consts::OS));
        let _ = fs::remove_dir_all(&dir);
    }
}
