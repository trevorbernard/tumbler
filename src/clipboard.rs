use base64::{engine::general_purpose::STANDARD, Engine};
use std::fs::OpenOptions;
use std::io::{self, Write};
use zeroize::Zeroizing;

/// Builds the OSC 52 clipboard-set sequence: `ESC ] 52 ; c ; <base64> BEL`.
fn osc52(text: &str) -> Zeroizing<String> {
    let encoded = Zeroizing::new(STANDARD.encode(text));
    Zeroizing::new(format!("\x1b]52;c;{}\x07", encoded.as_str()))
}

pub fn copy(text: &str) -> io::Result<()> {
    let mut tty = OpenOptions::new().write(true).open("/dev/tty")?;
    tty.write_all(osc52(text).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::osc52;

    #[test]
    fn osc52_encodes_known_value() {
        assert_eq!(osc52("hello").as_str(), "\x1b]52;c;aGVsbG8=\x07");
    }

    #[test]
    fn osc52_encodes_empty_input() {
        assert_eq!(osc52("").as_str(), "\x1b]52;c;\x07");
    }

    #[test]
    fn osc52_does_not_leak_plaintext() {
        let seq = osc52("CorrectHorseBattery");
        assert!(
            !seq.contains("CorrectHorseBattery"),
            "payload must be base64-encoded, got: {seq:?}"
        );
    }
}
