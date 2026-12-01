//! Laptop battery level, read from the kernel's power-supply files.

use std::fs;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// All batteries averaged together; `None` on machines without one (or non-Linux).
pub fn read() -> Option<Battery> {
    read_from(Path::new("/sys/class/power_supply"))
}

fn read_from(dir: &Path) -> Option<Battery> {
    let (mut sum, mut n, mut charging) = (0u32, 0u32, false);
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        let file = |name: &str| fs::read_to_string(p.join(name)).ok().map(|s| s.trim().to_string());
        if file("type").as_deref() != Some("Battery") {
            continue;
        }
        let Some(cap) = file("capacity").and_then(|c| c.parse::<u32>().ok()) else { continue };
        sum += cap.min(100);
        n += 1;
        charging |= file("status").as_deref() == Some("Charging");
    }
    (n > 0).then(|| Battery { percent: (sum / n) as u8, charging })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_battery_and_ignores_mains() {
        let dir = std::env::temp_dir().join(format!("mostasks-bat-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (name, ty, cap, status) in [("AC", "Mains", "", ""), ("BAT0", "Battery", "42", "Charging")] {
            let d = dir.join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("type"), format!("{ty}\n")).unwrap();
            if !cap.is_empty() {
                fs::write(d.join("capacity"), format!("{cap}\n")).unwrap();
                fs::write(d.join("status"), format!("{status}\n")).unwrap();
            }
        }
        assert_eq!(read_from(&dir), Some(Battery { percent: 42, charging: true }));
        assert_eq!(read_from(&dir.join("nope")), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
