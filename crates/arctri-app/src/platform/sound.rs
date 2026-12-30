//! `features/attention/sound.ts`: Arctri's two alert sounds, synthesized and played by the system's player.
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Alert {
    Done,
    Attention,
}

const RATE: u32 = 44_100;

/// (frequency in Hz, start, length, gain)
fn notes(kind: Alert) -> [(f32, f32, f32, f32); 2] {
    match kind {
        Alert::Done => [(659.25, 0.0, 0.16, 0.14), (880.0, 0.12, 0.26, 0.14)],
        Alert::Attention => [(880.0, 0.0, 0.14, 0.17), (880.0, 0.18, 0.2, 0.17)],
    }
}

/// A 16 bit mono WAV file.
fn wav(kind: Alert) -> Vec<u8> {
    let notes = notes(kind);
    let end = notes.iter().map(|n| n.1 + n.2).fold(0.0, f32::max) + 0.05;
    let mut samples = vec![0.0f32; (end * RATE as f32) as usize];
    for (freq, at, len, gain) in notes {
        let start = (at * RATE as f32) as usize;
        for i in 0..(len * RATE as f32) as usize {
            let t = i as f32 / RATE as f32;
            // a 15 ms rise, then an exponential fall
            let level = if t < 0.015 {
                t / 0.015
            } else {
                (-6.9 * (t - 0.015) / (len - 0.015)).exp()
            };
            samples[start + i] += (t * freq * std::f32::consts::TAU).sin() * level * gain;
        }
    }
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    for part in [16u32, 0x0001_0001, RATE, RATE * 2, 0x0010_0002] {
        out.extend_from_slice(&part.to_le_bytes());
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
thread_local! {
    /// What a test was asked to play: tests make no sound.
    pub static PLAYED: std::cell::RefCell<Vec<Alert>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub fn play(kind: Alert) {
    PLAYED.with_borrow_mut(|played| played.push(kind));
}

/// Plays on a thread of its own. Never fails loudly: no sound is better than a broken window.
#[cfg(not(test))]
pub fn play(kind: Alert) {
    std::thread::spawn(move || {
        let file: PathBuf =
            std::env::temp_dir().join(format!("arctri-{kind:?}.wav").to_lowercase());
        if std::fs::write(&file, wav(kind)).is_err() {
            return;
        }
        let mut player = if cfg!(target_os = "macos") {
            std::process::Command::new("/usr/bin/afplay")
        } else if cfg!(windows) {
            let mut c = std::process::Command::new("powershell");
            c.args([
                "-NoProfile",
                "-Command",
                "(New-Object Media.SoundPlayer $args[0]).PlaySync()",
            ]);
            c
        } else {
            std::process::Command::new("aplay")
        };
        let _ = player.arg(&file).status();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_wav_of_the_right_length() {
        let file = wav(Alert::Done);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(file[40..44].try_into().unwrap()) as usize,
            file.len() - 44
        );
        assert!(file.len() > RATE as usize / 2);
    }

    /// Without playing it: the system's own tool reads the file that `afplay` is given.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_can_read_both_alerts() {
        for kind in [Alert::Done, Alert::Attention] {
            let file = std::env::temp_dir().join(format!("arctri-check-{kind:?}.wav"));
            std::fs::write(&file, wav(kind)).unwrap();
            let info = std::process::Command::new("/usr/bin/afinfo")
                .arg(&file)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&info.stdout);
            assert!(info.status.success(), "{text}");
            assert!(text.contains("44100 Hz") && text.contains("WAVE"), "{text}");
            std::fs::remove_file(file).unwrap();
        }
    }
}
