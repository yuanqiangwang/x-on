//! Password generator: per-entry policy, unbiased rejection sampling, CSPRNG
//! driven, guaranteed one character per enabled class, Fisher-Yates shuffle,
//! and optional HMAC-SHA256 history avoidance.

use crate::snippets::crypto::{hmac_fingerprint, zeroize_bytes, PlainSecret};
use crate::snippets::model::PasswordPolicy;

pub const SYMBOLS: &str = "!@#$%^&*-_=+?";
pub const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
pub const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
pub const DIGITS: &str = "0123456789";
pub const AMBIGUOUS: &[char] = &['0', 'O', '1', 'l', 'I'];

/// Platform CSPRNG abstraction (`fill_bytes` must use the OS random source).
pub trait RngSource {
    fn fill_bytes(&mut self, buf: &mut [u8]) -> Result<(), String>;
}

fn pool_filtered(base: &str, exclude_ambiguous: bool) -> Vec<char> {
    base.chars()
        .filter(|c| !exclude_ambiguous || !AMBIGUOUS.contains(c))
        .collect()
}

/// Unbiased uniform integer in `0..n` via rejection sampling on bytes.
pub fn uniform_index<R: RngSource + ?Sized>(rng: &mut R, n: usize) -> Result<usize, String> {
    if n == 0 {
        return Err("空字符池".to_string());
    }
    if n == 1 {
        return Ok(0);
    }
    if n > 256 {
        return Err("字符池过大".to_string());
    }
    let zone = (256usize / n) * n;
    let mut b = [0u8; 1];
    loop {
        rng.fill_bytes(&mut b)?;
        let v = b[0] as usize;
        if v < zone {
            return Ok(v % n);
        }
    }
}

pub fn build_pools(policy: &PasswordPolicy) -> Vec<Vec<char>> {
    let mut pools = Vec::new();
    if policy.upper {
        pools.push(pool_filtered(UPPER, policy.exclude_ambiguous));
    }
    if policy.lower {
        pools.push(pool_filtered(LOWER, policy.exclude_ambiguous));
    }
    if policy.digits {
        pools.push(pool_filtered(DIGITS, policy.exclude_ambiguous));
    }
    if policy.symbols {
        pools.push(pool_filtered(SYMBOLS, policy.exclude_ambiguous));
    }
    pools
}

/// Generate one password. Fails if no class is enabled or length is smaller
/// than the number of enabled classes.
pub fn generate_password<R: RngSource + ?Sized>(
    policy: &PasswordPolicy,
    rng: &mut R,
) -> Result<PlainSecret, String> {
    let pools = build_pools(policy);
    if pools.is_empty() {
        return Err("至少启用一种字符集".to_string());
    }
    let len = policy.length as usize;
    if len == 0 {
        return Err("密码长度不能为 0".to_string());
    }
    if len < pools.len() {
        return Err(format!("长度 {} 不足以容纳 {} 类字符", len, pools.len()));
    }
    let mut chars: Vec<char> = Vec::with_capacity(len);
    // At least one from each enabled class.
    for pool in &pools {
        let idx = uniform_index(rng, pool.len())?;
        chars.push(pool[idx]);
    }
    let all: Vec<char> = pools.iter().flat_map(|p| p.iter().copied()).collect();
    while chars.len() < len {
        let idx = uniform_index(rng, all.len())?;
        chars.push(all[idx]);
    }
    // Fisher-Yates shuffle with unbiased indices.
    for i in (1..chars.len()).rev() {
        let j = uniform_index(rng, i + 1)?;
        chars.swap(i, j);
    }
    let s: String = chars.into_iter().collect();
    Ok(PlainSecret::from_str(&s))
}

/// Generate a password whose HMAC fingerprint is absent from `avoid` (recent
/// history fingerprints plus optionally the current password's fingerprint).
/// Retries up to 32 times.
pub fn generate_unique_password<R: RngSource + ?Sized>(
    policy: &PasswordPolicy,
    rng: &mut R,
    key: &[u8; 32],
    avoid: &[String],
) -> Result<(PlainSecret, String), String> {
    for _ in 0..32 {
        let pw = generate_password(policy, rng)?;
        let fp = hmac_fingerprint(key, pw.as_bytes());
        if !avoid.iter().any(|h| h == &fp) {
            return Ok((pw, fp));
        }
    }
    Err("连续生成到历史密码，请调整策略".to_string())
}

/// Clear a UTF-8 string buffer in place.
pub fn zeroize_string(s: &mut String) {
    if !s.is_empty() {
        let mut bytes = std::mem::take(s).into_bytes();
        zeroize_bytes(&mut bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct XorShift(u64);
    impl RngSource for XorShift {
        fn fill_bytes(&mut self, buf: &mut [u8]) -> Result<(), String> {
            for b in buf.iter_mut() {
                let mut x = self.0;
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                self.0 = x;
                *b = (x >> 24) as u8;
            }
            Ok(())
        }
    }

    struct Scripted(Vec<u8>, usize);
    impl RngSource for Scripted {
        fn fill_bytes(&mut self, buf: &mut [u8]) -> Result<(), String> {
            for b in buf.iter_mut() {
                if self.1 >= self.0.len() {
                    return Err("脚本耗尽".into());
                }
                *b = self.0[self.1];
                self.1 += 1;
            }
            Ok(())
        }
    }

    #[test]
    fn uniform_index_rejects_bias_tail() {
        // n=10 -> zone=250; bytes 250..=255 must be rejected, 3 accepted -> 3.
        let mut rng = Scripted(vec![250, 255, 3], 0);
        assert_eq!(uniform_index(&mut rng, 10).unwrap(), 3);
        assert_eq!(rng.1, 3);
        // n=1 consumes no bytes.
        let mut rng = Scripted(vec![], 0);
        assert_eq!(uniform_index(&mut rng, 1).unwrap(), 0);
    }

    #[test]
    fn generator_respects_policy_classes_and_defaults() {
        let mut rng = XorShift(0x1234_5678_9abc_def0);
        let p = PasswordPolicy::default();
        for _ in 0..200 {
            let pw = generate_password(&p, &mut rng).unwrap();
            let s = pw.as_str().unwrap();
            assert_eq!(s.chars().count(), 16);
            assert!(s.chars().any(|c| UPPER.contains(c)));
            assert!(s.chars().any(|c| LOWER.contains(c)));
            assert!(s.chars().any(|c| DIGITS.contains(c)));
            assert!(s.chars().any(|c| SYMBOLS.contains(c)));
            assert!(s.chars().all(|c| !AMBIGUOUS.contains(&c)), "{s}");
        }
        // Two consecutive draws differ.
        let a = generate_password(&p, &mut rng).unwrap();
        let b = generate_password(&p, &mut rng).unwrap();
        assert_ne!(a.as_bytes(), b.as_bytes());

        let digits_only = PasswordPolicy { length: 8, upper: false, lower: false, digits: true, symbols: false, exclude_ambiguous: true };
        let pw = generate_password(&digits_only, &mut rng).unwrap();
        let s = pw.as_str().unwrap();
        assert_eq!(s.len(), 8);
        assert!(s.chars().all(|c| c.is_ascii_digit() && c != '0' && c != '1'));

        let no_symbols = PasswordPolicy { length: 12, upper: true, lower: true, digits: true, symbols: false, exclude_ambiguous: false };
        let s = generate_password(&no_symbols, &mut rng).unwrap();
        assert!(s.as_str().unwrap().chars().all(|c| c.is_ascii_alphanumeric()));

        let too_short = PasswordPolicy { length: 2, upper: true, lower: true, digits: true, symbols: true, exclude_ambiguous: true };
        assert!(generate_password(&too_short, &mut rng).is_err());
        let none = PasswordPolicy { length: 8, upper: false, lower: false, digits: false, symbols: false, exclude_ambiguous: true };
        assert!(generate_password(&none, &mut rng).is_err());
    }

    #[test]
    fn generator_distribution_is_roughly_uniform() {
        // digits-only excluding 0/1 -> 8 symbols, 8-char password, check first char counts.
        let mut rng = XorShift(0xfeed_beef_cafe_f00d);
        let p = PasswordPolicy { length: 8, upper: false, lower: false, digits: true, symbols: false, exclude_ambiguous: true };
        let mut counts = [0u32; 10];
        let n = 8000;
        for _ in 0..n {
            let pw = generate_password(&p, &mut rng).unwrap();
            let s = pw.as_str().unwrap();
            let first = s.chars().next().unwrap().to_digit(10).unwrap() as usize;
            counts[first] += 1;
        }
        for d in [2usize, 3, 4, 5, 6, 7, 8, 9] {
            let expected = n / 8;
            assert!(
                (counts[d] as i64 - expected as i64).abs() < expected as i64 / 3,
                "digit {d} count {} expected ~{expected}",
                counts[d]
            );
        }
        assert_eq!(counts[0], 0);
        assert_eq!(counts[1], 0);
    }

    #[test]
    fn unique_generator_avoids_history_fingerprints() {
        let mut rng = XorShift(42);
        let key = [7u8; 32];
        let p = PasswordPolicy { length: 12, upper: false, lower: false, digits: true, symbols: false, exclude_ambiguous: true };
        // Force the first candidate's fingerprint into avoid: reproduce generation stream then retry.
        let mut probe_rng = XorShift(42);
        let first = generate_password(&p, &mut probe_rng).unwrap();
        let fp = hmac_fingerprint(&key, first.as_bytes());
        let (pw, fp2) = generate_unique_password(&p, &mut rng, &key, &[fp.clone()]).unwrap();
        assert_ne!(fp, fp2);
        assert_ne!(pw.as_bytes(), first.as_bytes());
    }

    #[test]
    fn zeroize_string_clears() {
        let mut s = String::from("secret");
        zeroize_string(&mut s);
        assert!(s.is_empty());
    }
}
