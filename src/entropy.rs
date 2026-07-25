use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::FileTypeExt;

/// Backstop for the rejection-sampling loop. A single rejection on a 7776-word
/// list has probability 2624/2^64; 128 consecutive rejections cannot happen
/// with a working source, so reaching this bound means the device is broken
/// rather than unlucky.
const MAX_REJECTIONS: usize = 128;

enum Inner {
    Device {
        file: File,
        last_block: Option<[u8; 8]>,
    },
    Dice {
        next_word: usize,
        total_words: usize,
    },
}

pub struct EntropySource {
    inner: Inner,
}

impl EntropySource {
    pub fn open(path: &str) -> io::Result<Self> {
        let file = File::open(path).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("cannot open entropy device '{path}': {e}"),
            )
        })?;
        if !file.metadata()?.file_type().is_char_device() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("'{path}' is not a character device"),
            ));
        }
        Ok(Self {
            inner: Inner::Device {
                file,
                last_block: None,
            },
        })
    }

    pub fn dice(total_words: usize) -> Self {
        Self {
            inner: Inner::Dice {
                next_word: 0,
                total_words,
            },
        }
    }

    pub fn next_index(&mut self, list_len: usize) -> io::Result<usize> {
        match &mut self.inner {
            Inner::Device { file, last_block } => sample(file, last_block, list_len),
            Inner::Dice {
                next_word,
                total_words,
            } => {
                const DICE_COMBINATIONS: usize = 7776;
                if list_len != DICE_COMBINATIONS {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("dice mode requires a {DICE_COMBINATIONS}-word list, but wordlist has {list_len} words"),
                    ));
                }
                *next_word += 1;
                read_dice_roll(*next_word, *total_words)
            }
        }
    }
}

fn read_dice_roll(word_num: usize, total_words: usize) -> io::Result<usize> {
    eprintln!("Word {word_num}/{total_words} — roll 5 dice:");
    let mut index = 0usize;
    for die in 1usize..=5 {
        index = index * 6 + read_single_die(die)?;
    }
    Ok(index)
}

fn read_single_die(die_num: usize) -> io::Result<usize> {
    let stderr = io::stderr();
    loop {
        {
            let mut err = stderr.lock();
            write!(err, "  Die {die_num}/5 (1-6): ")?;
            err.flush()?;
        }
        let mut line = String::new();
        let n = io::stdin().read_line(&mut line)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "stdin closed"));
        }
        match line.trim().parse::<usize>() {
            Ok(n @ 1..=6) => return Ok(n - 1),
            _ => eprintln!("  enter a single digit from 1 to 6"),
        }
    }
}

fn stuck_source(detail: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("entropy source is stuck or defective: {detail}"),
    )
}

/// Reads eight bytes, rejecting a block identical to its predecessor.
///
/// This is a repetition count test. Without it a device stuck at a constant
/// non-zero value passes the rejection threshold on every draw and yields the
/// same word every time, producing a worthless passphrase with no complaint.
/// Two identical blocks from a working source have probability 2^-64.
fn read_block<R: Read>(source: &mut R, last_block: &mut Option<[u8; 8]>) -> io::Result<[u8; 8]> {
    let mut buf = [0u8; 8];
    source.read_exact(&mut buf)?;
    if *last_block == Some(buf) {
        return Err(stuck_source("returned identical consecutive blocks"));
    }
    *last_block = Some(buf);
    Ok(buf)
}

/// Uniformly distributed index in [0, list_len) via rejection sampling over u64.
///
/// Rejection probability = (2^64 mod list_len) / 2^64.
/// For a 7776-word list this is 2624/2^64 ≈ 1.4e-16; the loop body
/// executes exactly once in any practical lifetime of the universe.
pub(crate) fn sample<R: Read>(
    source: &mut R,
    last_block: &mut Option<[u8; 8]>,
    list_len: usize,
) -> io::Result<usize> {
    if list_len == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "list_len must be > 0",
        ));
    }
    let n = list_len as u64;
    // threshold == 2^64 mod n; reject values in [0, threshold) to avoid modulo bias.
    let threshold = n.wrapping_neg() % n;
    for _ in 0..MAX_REJECTIONS {
        let v = u64::from_le_bytes(read_block(source, last_block)?);
        if v >= threshold {
            return Ok((v % n) as usize);
        }
    }
    Err(stuck_source(&format!(
        "rejected {MAX_REJECTIONS} consecutive samples"
    )))
}

#[cfg(test)]
mod tests {
    use super::{sample, MAX_REJECTIONS};
    use std::io::Cursor;

    fn cursor(values: &[u64]) -> Cursor<Vec<u8>> {
        Cursor::new(values.iter().flat_map(|v| v.to_le_bytes()).collect())
    }

    #[test]
    fn dice_index_accumulation() {
        // all-1s (die value 0 each): 0
        let idx: usize = [0, 0, 0, 0, 0].iter().fold(0, |acc, &v| acc * 6 + v);
        assert_eq!(idx, 0);
        // all-6s (die value 5 each): 7775
        let idx: usize = [5, 5, 5, 5, 5].iter().fold(0, |acc, &v| acc * 6 + v);
        assert_eq!(idx, 7775);
        // 2,1,3,4,5 (values 1,0,2,3,4): 1*1296 + 0*216 + 2*36 + 3*6 + 4 = 1390
        let idx: usize = [1, 0, 2, 3, 4].iter().fold(0, |acc, &v| acc * 6 + v);
        assert_eq!(idx, 1390);
    }

    #[test]
    fn known_value_maps_correctly() {
        // 14 % 7 == 0, 15 % 7 == 1, 20 % 7 == 6
        let mut src = cursor(&[14, 15, 20]);
        let mut last = None;
        assert_eq!(sample(&mut src, &mut last, 7).unwrap(), 0);
        assert_eq!(sample(&mut src, &mut last, 7).unwrap(), 1);
        assert_eq!(sample(&mut src, &mut last, 7).unwrap(), 6);
    }

    #[test]
    fn rejection_sampling_skips_invalid_value() {
        // For list_len = 7: threshold = 7u64.wrapping_neg() % 7 == 2.
        // Values in [0, 2) are rejected, so 0 is rejected; 14 is accepted.
        let mut src = cursor(&[0, 14]);
        assert_eq!(sample(&mut src, &mut None, 7).unwrap(), 0); // 14 % 7 == 0
    }

    #[test]
    fn all_indices_in_range() {
        // Draw 10_000 samples from /dev/urandom and verify every result is valid.
        let list_len = 7776;
        let mut rng = std::fs::File::open("/dev/urandom").unwrap();
        let mut last = None;
        for _ in 0..10_000 {
            let idx = sample(&mut rng, &mut last, list_len).unwrap();
            assert!(idx < list_len, "index {idx} out of range [0, {list_len})");
        }
    }

    #[test]
    fn uniform_distribution() {
        // Generate 50_000 samples over a small list and verify every item
        // appears at least once. P(any item missing) is negligible at this count.
        let list_len = 10usize;
        let mut counts = vec![0u32; list_len];
        let mut rng = std::fs::File::open("/dev/urandom").unwrap();
        let mut last = None;
        for _ in 0..50_000 {
            counts[sample(&mut rng, &mut last, list_len).unwrap()] += 1;
        }
        for (i, &count) in counts.iter().enumerate() {
            assert!(count > 0, "index {i} never selected in 50_000 draws");
        }
    }

    #[test]
    fn open_nonexistent_device_gives_clear_error() {
        match super::EntropySource::open("/nonexistent/device") {
            Ok(_) => panic!("expected an error opening a nonexistent device"),
            Err(e) => assert!(
                e.to_string().contains("/nonexistent/device"),
                "error should name the device: {e}"
            ),
        }
    }

    #[test]
    fn exhausted_source_returns_error() {
        let mut src = cursor(&[14]);
        let mut last = None;
        assert!(sample(&mut src, &mut last, 7).is_ok());
        // No more bytes — next call must fail, not hang or panic.
        assert!(sample(&mut src, &mut last, 7).is_err());
    }

    #[test]
    fn source_stuck_at_zero_errors_instead_of_hanging() {
        // A zero block is below the 7776-word threshold (2624), so it is
        // rejected; the second identical block trips the repetition test.
        let mut src = cursor(&[0; 16]);
        let err = sample(&mut src, &mut None, 7776).unwrap_err();
        assert!(
            err.to_string().contains("stuck or defective"),
            "expected a stuck-source error, got: {err}"
        );
    }

    #[test]
    fn source_stuck_at_constant_errors_on_second_draw() {
        // u64::MAX clears the threshold, so the first draw succeeds. The
        // repeated block must be caught rather than yielding the same word.
        let mut src = cursor(&[u64::MAX; 4]);
        let mut last = None;
        assert!(sample(&mut src, &mut last, 10).is_ok());
        let err = sample(&mut src, &mut last, 10).unwrap_err();
        assert!(
            err.to_string().contains("stuck or defective"),
            "expected a stuck-source error, got: {err}"
        );
    }

    #[test]
    fn rejection_loop_is_bounded() {
        // Distinct values that all fall below the 7776-word threshold (2624)
        // evade the repetition test, so only the retry bound stops the loop.
        let values: Vec<u64> = (0..MAX_REJECTIONS as u64).collect();
        let err = sample(&mut cursor(&values), &mut None, 7776).unwrap_err();
        assert!(
            err.to_string().contains("consecutive samples"),
            "expected a bounded-retry error, got: {err}"
        );
    }
}
