//! Random password generation from the operating system's CSPRNG.

use zeroize::Zeroizing;

#[derive(Clone, Copy)]
pub struct Options {
    pub length: usize,
    pub upper: bool,
    pub digits: bool,
    pub symbols: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            length: 24,
            upper: true,
            digits: true,
            symbols: true,
        }
    }
}

/// Generates a password with at least one character from every enabled set.
/// Lowercase letters are always included.
pub fn generate(options: Options) -> Result<Zeroizing<String>, getrandom::Error> {
    let mut sets: Vec<&[u8]> = vec![b"abcdefghijklmnopqrstuvwxyz"];
    if options.upper {
        sets.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    }
    if options.digits {
        sets.push(b"0123456789");
    }
    if options.symbols {
        sets.push(b"!@#$%^&*()-_=+[]{}:,.?");
    }
    let all = sets.concat();
    let length = options.length.max(sets.len());

    // Redrawing until every set appears keeps valid passwords equally likely.
    loop {
        let mut password = Zeroizing::new(String::with_capacity(length));
        for _ in 0..length {
            password.push(all[random_below(all.len())?] as char);
        }
        if sets
            .iter()
            .all(|set| password.bytes().any(|b| set.contains(&b)))
        {
            return Ok(password);
        }
    }
}

/// Uniform in `0..n` for `n <= 256`, rejecting values that would add modulo bias.
fn random_below(n: usize) -> Result<usize, getrandom::Error> {
    let limit = 256 - 256 % n;
    loop {
        let mut byte = [0u8];
        getrandom::fill(&mut byte)?;
        let value = byte[0] as usize;
        if value < limit {
            return Ok(value % n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_length_and_sets() {
        for length in [8, 24, 128] {
            let password = generate(Options {
                length,
                ..Default::default()
            })
            .unwrap();
            assert_eq!(password.len(), length);
            assert!(password.bytes().any(|b| b.is_ascii_lowercase()));
            assert!(password.bytes().any(|b| b.is_ascii_uppercase()));
            assert!(password.bytes().any(|b| b.is_ascii_digit()));
            assert!(password.bytes().any(|b| b.is_ascii_punctuation()));
        }
        let plain = generate(Options {
            length: 64,
            upper: false,
            digits: false,
            symbols: false,
        })
        .unwrap();
        assert!(plain.bytes().all(|b| b.is_ascii_lowercase()));
    }

    #[test]
    fn random_below_covers_range() {
        let mut seen = [false; 84];
        for _ in 0..20_000 {
            seen[random_below(84).unwrap()] = true;
        }
        assert!(seen.iter().all(|s| *s));
    }
}
