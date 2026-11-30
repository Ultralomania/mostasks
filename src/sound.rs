use std::f32::consts::TAU;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug)]
pub enum Chime {
    /// A focus session finished — time for a break.
    FocusDone,
    /// A break finished — back to work.
    BreakOver,
}

const RATE: u32 = 44_100;

impl Chime {
    fn name(self) -> &'static str {
        match self {
            Chime::FocusDone => "focus-done",
            Chime::BreakOver => "break-over",
        }
    }

    /// (frequency Hz, start seconds) for each bell strike.
    fn notes(self) -> &'static [(f32, f32)] {
        match self {
            // rising C major arpeggio
            Chime::FocusDone => &[(523.25, 0.0), (659.25, 0.16), (783.99, 0.32), (1046.5, 0.48)],
            // "ding-ding, ding-ding"
            Chime::BreakOver => &[(880.0, 0.0), (1318.5, 0.14), (880.0, 0.5), (1318.5, 0.64)],
        }
    }
}

/// Renders a chime as a 16-bit mono WAV file in memory.
pub fn render(chime: Chime) -> Vec<u8> {
    let notes = chime.notes();
    let len = notes.iter().map(|n| n.1).fold(0.0, f32::max) + 1.4;
    let n = (len * RATE as f32) as usize;
    let mut samples = vec![0f32; n];
    for &(freq, start) in notes {
        let s0 = (start * RATE as f32) as usize;
        for (i, out) in samples[s0..].iter_mut().enumerate() {
            let t = i as f32 / RATE as f32;
            let attack = (t / 0.004).min(1.0);
            let env = attack * (-t / 0.38).exp();
            // a soft bell: fundamental plus a couple of quieter overtones
            let v = (TAU * freq * t).sin() + 0.35 * (TAU * 2.0 * freq * t).sin() * (-t / 0.15).exp()
                + 0.12 * (TAU * 3.01 * freq * t).sin() * (-t / 0.08).exp();
            *out += v * env;
        }
    }
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs())).max(1e-6);
    let gain = 0.7 / peak;

    let data_len = (n * 2) as u32;
    let mut wav = Vec::with_capacity(44 + n * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&((s * gain * i16::MAX as f32) as i16).to_le_bytes());
    }
    wav
}

fn chime_file(chime: Chime) -> Option<PathBuf> {
    let dir = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("mostasks-{}.wav", chime.name()));
    if !path.exists() {
        std::fs::write(&path, render(chime)).ok()?;
    }
    Some(path)
}

/// Plays the chime in the background. Falls back to the terminal bell if no player works.
pub fn play(chime: Chime) {
    let played = chime_file(chime).is_some_and(|path| {
        ["paplay", "pw-play", "aplay"].iter().any(|player| {
            let mut cmd = Command::new(player);
            if *player == "aplay" {
                cmd.arg("-q");
            }
            match cmd.arg(&path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(child) => {
                    reap(child);
                    true
                }
                Err(_) => false, // not installed — try the next player
            }
        })
    });
    if !played {
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x07");
        let _ = out.flush();
    }
}

pub fn notify(title: &str, body: &str) {
    if let Ok(child) = Command::new("notify-send")
        .args(["-a", "mostasks", "-i", "alarm-clock", title, body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        reap(child);
    }
}

/// Waits for a background process on a thread so it doesn't linger as a zombie.
fn reap(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_wav() {
        for c in [Chime::FocusDone, Chime::BreakOver] {
            let wav = render(c);
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(&wav[8..16], b"WAVEfmt ");
            let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
            assert_eq!(wav.len(), 44 + data_len);
            assert!(data_len > RATE as usize * 2); // longer than a second
        }
    }
}
