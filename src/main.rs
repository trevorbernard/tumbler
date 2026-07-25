use argh::FromArgs;
use std::io;
use zeroize::Zeroizing;

mod clipboard;
mod entropy;
mod wordlist;

#[cfg(not(unix))]
compile_error!(
    "tumbler targets Unix-like platforms only: it reads a character-device \
     entropy source and writes OSC 52 to /dev/tty"
);

const DEFAULT_DEVICE: &str = "/dev/urandom";

/// Upper bound on the generated word count. 512 words is roughly 6600 bits —
/// orders of magnitude past any real use — and keeps a mistyped `--words` or
/// `--bits` from allocating until the process is killed.
const MAX_WORDS: usize = 512;

#[derive(FromArgs)]
/// Generate a diceware passphrase using a hardware-selectable entropy source.
///
/// The passphrase is copied to your clipboard by default so it never appears
/// in terminal output or shell history. Use --print to write to stdout instead.
struct Args {
    /// number of words to generate [default: 6]
    #[argh(option, short = 'n', default = "6")]
    words: usize,

    /// target entropy in bits; computes word count automatically (overrides --words)
    #[argh(option, short = 'b')]
    bits: Option<f64>,

    /// number of passphrases to generate [default: 1]
    ///
    /// A count above 1 writes to stdout, since the clipboard holds one value.
    #[argh(option, short = 'c', default = "1")]
    count: usize,

    /// entropy source device [default: /dev/urandom]
    ///
    /// Use /dev/hwrng to read directly from a hardware TRNG. Note that raw
    /// hardware RNG output is unwhitened; prefer /dev/urandom unless you have
    /// a specific reason to bypass the kernel CSPRNG.
    #[argh(option, short = 'd')]
    device: Option<String>,

    /// word separator [default: ""]
    #[argh(option, short = 's', default = "String::new()")]
    separator: String,

    /// do not capitalize words
    #[argh(switch)]
    no_capitalize: bool,

    /// use physical dice rolls as the entropy source
    ///
    /// Prompts you to roll 5 dice per word. Each set of 5 rolls (digits 1-6)
    /// selects one word from the 7776-word list with no computer randomness.
    #[argh(switch)]
    dice: bool,

    /// print passphrase to stdout instead of copying to clipboard
    #[argh(switch, short = 'p')]
    print: bool,

    /// show entropy statistics
    #[argh(switch, short = 'e')]
    entropy: bool,

    /// print version and exit
    #[argh(switch, short = 'V')]
    version: bool,
}

const VERSION: &str = {
    const PKG: &str = env!("CARGO_PKG_VERSION");
    const SHA: &str = env!("GIT_SHORT_SHA");
    if SHA.is_empty() {
        PKG
    } else {
        // "0.1.2-dev+abc1234"
        concat!(env!("CARGO_PKG_VERSION"), "+", env!("GIT_SHORT_SHA"))
    }
};

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.into())
}

fn run() -> io::Result<()> {
    let args: Args = argh::from_env();

    if args.version {
        println!("{VERSION}");
        return Ok(());
    }

    if args.count == 0 {
        return Err(invalid("--count must be at least 1"));
    }

    if args.dice && args.device.is_some() {
        return Err(invalid("--dice and --device are mutually exclusive"));
    }

    let words = wordlist::load();
    let bits_per_word = (words.len() as f64).log2();

    let word_count = match args.bits {
        // NaN fails every comparison, so test for finiteness explicitly.
        Some(b) if !b.is_finite() || b <= 0.0 => {
            return Err(invalid("--bits must be a finite value greater than 0"))
        }
        // A float-to-int cast saturates, so an out-of-range target lands on
        // usize::MAX and is caught by the MAX_WORDS check below.
        Some(b) => ((b / bits_per_word).ceil() as usize).max(1),
        None if args.words == 0 => return Err(invalid("--words must be at least 1")),
        None => args.words,
    };

    if word_count > MAX_WORDS {
        return Err(invalid(format!(
            "{word_count} words exceeds the maximum of {MAX_WORDS}"
        )));
    }

    if args.entropy {
        let total_bits = bits_per_word * word_count as f64;
        eprintln!(
            "{} words × {:.3} bits/word = {:.1} bits  (wordlist: {} words)",
            word_count,
            bits_per_word,
            total_bits,
            words.len(),
        );
    }

    let print = args.print || args.count > 1;
    if print && !args.print {
        eprintln!("note: --count above 1 writes to stdout; the clipboard holds one value");
    }

    let mut rng = if args.dice {
        entropy::EntropySource::dice(word_count.saturating_mul(args.count))
    } else {
        entropy::EntropySource::open(args.device.as_deref().unwrap_or(DEFAULT_DEVICE))?
    };

    for _ in 0..args.count {
        let passphrase = generate_passphrase(words, word_count, &mut rng, &args)?;

        if print {
            println!("{}", passphrase.as_str());
        } else {
            match clipboard::copy(passphrase.as_str()) {
                // The terminal never acknowledges OSC 52, so a successful write
                // means the sequence was sent, not that it was honored.
                Ok(()) => eprintln!("Copy sequence sent to terminal (OSC 52)."),
                Err(e) => {
                    eprintln!("warning: clipboard write failed ({e}), printing instead");
                    println!("{}", passphrase.as_str());
                }
            }
        }
    }

    Ok(())
}

/// Builds the passphrase in a single zeroizing buffer. Assembling it word by
/// word rather than collecting into a `Vec<String>` keeps intermediate copies
/// of the words out of the heap.
fn generate_passphrase(
    words: &[&str],
    word_count: usize,
    rng: &mut entropy::EntropySource,
    args: &Args,
) -> io::Result<Zeroizing<String>> {
    let mut phrase = Zeroizing::new(String::new());
    for i in 0..word_count {
        if i > 0 {
            phrase.push_str(&args.separator);
        }
        let word = words[rng.next_index(words.len())?];
        if args.no_capitalize {
            phrase.push_str(word);
        } else {
            push_capitalized(&mut phrase, word);
        }
    }
    Ok(phrase)
}

fn push_capitalized(out: &mut String, word: &str) {
    let mut chars = word.chars();
    if let Some(first) = chars.next() {
        out.extend(first.to_uppercase());
        out.push_str(chars.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::{generate_passphrase, push_capitalized, Args, DEFAULT_DEVICE};

    fn args(words: usize, separator: &str, no_capitalize: bool) -> Args {
        Args {
            words,
            bits: None,
            count: 1,
            device: None,
            separator: separator.to_string(),
            no_capitalize,
            dice: false,
            print: false,
            entropy: false,
            version: false,
        }
    }

    fn generate(word_count: usize, a: &Args) -> String {
        let words = crate::wordlist::load();
        let mut rng = crate::entropy::EntropySource::open(DEFAULT_DEVICE).unwrap();
        generate_passphrase(words, word_count, &mut rng, a)
            .unwrap()
            .as_str()
            .to_owned()
    }

    fn capitalized(word: &str) -> String {
        let mut out = String::new();
        push_capitalized(&mut out, word);
        out
    }

    #[test]
    fn capitalize_regular_word() {
        assert_eq!(capitalized("hello"), "Hello");
    }

    #[test]
    fn capitalize_already_upper() {
        assert_eq!(capitalized("Hello"), "Hello");
    }

    #[test]
    fn capitalize_single_char() {
        assert_eq!(capitalized("a"), "A");
    }

    #[test]
    fn capitalize_empty() {
        assert_eq!(capitalized(""), "");
    }

    #[test]
    fn capitalize_appends_to_existing_buffer() {
        let mut out = String::from("Alpha-");
        push_capitalized(&mut out, "beta");
        assert_eq!(out, "Alpha-Beta");
    }

    #[test]
    fn generate_word_count() {
        for n in [1, 4, 6, 8] {
            let phrase = generate(n, &args(n, " ", false));
            assert_eq!(phrase.split(' ').count(), n, "expected {n} words");
        }
    }

    #[test]
    fn generate_capitalized_by_default() {
        let phrase = generate(6, &args(6, " ", false));
        for word in phrase.split(' ') {
            let first = word.chars().next().unwrap();
            assert!(first.is_uppercase(), "'{word}' should start with uppercase");
        }
    }

    #[test]
    fn generate_no_capitalize() {
        let phrase = generate(6, &args(6, " ", true));
        for word in phrase.split(' ') {
            assert_eq!(
                word,
                word.to_lowercase(),
                "'{word}' should be all lowercase"
            );
        }
    }

    #[test]
    fn generate_respects_separator() {
        let phrase = generate(4, &args(4, "-", true));
        assert_eq!(phrase.matches('-').count(), 3, "4 words need 3 hyphens");
    }

    #[test]
    fn generate_default_no_separator() {
        let phrase = generate(4, &args(4, "", false));
        assert!(!phrase.contains(' '), "default separator should be empty");
        assert!(
            phrase.chars().all(|c| c.is_ascii_alphabetic() || c == '-'),
            "passphrase should be alpha/hyphen only with empty separator"
        );
    }
}
