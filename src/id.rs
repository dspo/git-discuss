use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ"; // Crockford base32 (no I/L/O/U)

/// Generate a short, readable id such as `th_01J9X8`, `cm_01J9X9` or `rv_01J9XA`.
///
/// Entropy comes from the OS random state (`RandomState`), the clock and the pid,
/// mixed with splitmix64. `exists` lets the caller dodge collisions with ids already in the log.
pub fn new_id(prefix: &str, exists: impl Fn(&str) -> bool) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let mut seed =
        RandomState::new().build_hasher().finish() ^ nanos ^ (pid << 32) ^ (pid.rotate_left(17));
    loop {
        let mut id = String::with_capacity(prefix.len() + 6);
        id.push_str(prefix);
        for _ in 0..6 {
            seed = splitmix64(seed);
            id.push(ALPHABET[((seed >> 59) as usize) % 32] as char);
        }
        if !exists(&id) {
            return id;
        }
    }
}

pub fn new_thread_id(exists: impl Fn(&str) -> bool) -> String {
    new_id("th_", exists)
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_short_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..2000 {
            let id = new_thread_id(|s| seen.contains(s));
            assert!(id.starts_with("th_") && id.len() == 9, "{id}");
            assert!(seen.insert(id));
        }
        for _ in 0..100 {
            assert!(new_id("cm_", |_| false).starts_with("cm_"));
            assert!(new_id("rv_", |_| false).starts_with("rv_"));
        }
    }
}
