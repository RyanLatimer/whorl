//! Sealing a vault's pages with a passphrase, so they aren't plain text on disk. The format is in
//! FORMAT.md. This only makes keys and seals bytes; `journal` decides when.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit};
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroize;

/// The file at the top of an encrypted vault, which says how to open it.
pub const LOCK_FILE: &str = ".whorl-lock";
/// What a sealed page starts with: `WHORL`, a zero, the kind (1 for a page) and the version.
const PAGE: &[u8] = b"WHORL\0\x01\x01";
/// The same for the lock file (kind 2).
const LOCK: &[u8] = b"WHORL\0\x02\x01";
/// What the lock file seals, so a passphrase can be checked without a page to try it on.
const CHECK: &[u8] = b"whorl";
/// Argon2id at the minimum OWASP suggests: 19 MiB, two passes, one lane.
const COST: [u32; 3] = [19 * 1024, 2, 1];
const SALT: usize = 16;
const NONCE: usize = 12;
/// The tag every sealed thing ends with. Nothing shorter can be a seal at all.
const TAG: usize = 16;
const KEY: usize = 32;
/// The fewest characters a passphrase can have.
pub const SHORTEST: usize = 8;

/// Whether `bytes` is a sealed page, rather than plain Markdown.
pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(PAGE)
}

/// Whether a passphrase is too short to be worth making a vault with.
pub fn too_short(passphrase: &str) -> bool {
    passphrase.chars().count() < SHORTEST
}

/// The key a vault's pages are sealed with. It's wiped when it's dropped.
pub struct Key([u8; KEY]);

impl Drop for Key {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl Key {
    /// `text` as a sealed page.
    pub fn seal(&self, text: &str) -> Vec<u8> {
        seal(&self.0, PAGE, text.as_bytes())
    }

    /// The text of a sealed page, or nothing if it isn't one this key opens.
    pub fn open(&self, bytes: &[u8]) -> Option<String> {
        String::from_utf8(open(&self.0, PAGE, bytes)?).ok()
    }
}

/// What opens a vault: how its key is made from the passphrase, and a check that it was.
pub struct Lock {
    cost: [u32; 3],
    salt: [u8; SALT],
    check: Vec<u8>,
}

impl Lock {
    /// A new lock for `passphrase`, and the key that opens it.
    pub fn new(passphrase: &str) -> (Lock, Key) {
        let mut salt = [0; SALT];
        getrandom::fill(&mut salt).expect("the system’s random numbers");
        let key = derive(passphrase, &salt, COST).expect("a fixed cost that's valid");
        let check = seal(&key.0, LOCK, CHECK);
        (Lock { cost: COST, salt, check }, key)
    }

    /// The key for `passphrase`, if it's the one this vault was made with.
    pub fn unlock(&self, passphrase: &str) -> Option<Key> {
        let key = derive(passphrase, &self.salt, self.cost)?;
        (open(&key.0, LOCK, &self.check)? == CHECK).then_some(key)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let cost: Vec<u8> = self.cost.iter().flat_map(|c| c.to_le_bytes()).collect();
        [LOCK, &cost, &self.salt, &self.check].concat()
    }

    /// The lock in a lock file, or nothing if the file isn't one.
    pub fn from_bytes(bytes: &[u8]) -> Option<Lock> {
        let (cost, rest) = bytes.strip_prefix(LOCK)?.split_first_chunk::<12>()?;
        let cost = cost.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect::<Vec<_>>();
        let cost: [u32; 3] = cost.try_into().ok()?;
        let salt: [u8; SALT] = rest.get(..SALT)?.try_into().ok()?;
        let check = rest[SALT..].to_vec();
        // A file that says a cost that can't be used, or one nobody would honestly use — trying
        // an unreasonable one would take the memory or the time it asks for — is damaged, not a
        // wrong passphrase. And a check too short to be a seal isn't one.
        if cost[0] > 256 * 1024 || cost[1] > 16 || cost[2] > 8 || check.len() < NONCE + TAG {
            return None;
        }
        Params::new(cost[0], cost[1], cost[2], Some(KEY)).ok()?;
        Some(Lock { cost, salt, check })
    }
}

/// The key for `passphrase` and `salt`. Passphrases are normalised, so the same words typed on
/// another keyboard still open the vault.
fn derive(passphrase: &str, salt: &[u8], [m, t, p]: [u32; 3]) -> Option<Key> {
    let params = Params::new(m, t, p, Some(KEY)).ok()?;
    let mut normal: String = passphrase.nfc().collect();
    let mut out = [0; KEY];
    let done = Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(normal.as_bytes(), salt, &mut out);
    normal.zeroize();
    done.ok()?;
    Some(Key(out))
}

/// `plain` sealed under `key`, after `header`, which it's also checked against. The nonce is
/// random, so sealing the same text twice gives different bytes.
fn seal(key: &[u8; KEY], header: &[u8], plain: &[u8]) -> Vec<u8> {
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).expect("the system’s random numbers");
    let cipher = ChaCha20Poly1305::new(&(*key).into());
    let body = cipher.encrypt(&nonce.into(), Payload { msg: plain, aad: header }).expect("a page that fits in memory");
    [header, &nonce, &body].concat()
}

/// What `seal` made, or nothing if `key` doesn't open it or it isn't after `header`.
fn open(key: &[u8; KEY], header: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let rest = sealed.strip_prefix(header)?;
    let nonce: [u8; NONCE] = rest.get(..NONCE)?.try_into().ok()?;
    let cipher = ChaCha20Poly1305::new(&(*key).into());
    cipher.decrypt(&nonce.into(), Payload { msg: &rest[NONCE..], aad: header }).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_opens_with_its_key_and_no_other() {
        let (lock, key) = Lock::new("a long passphrase");
        let sealed = key.seal("Walked to work the long way.\n");
        assert!(is_sealed(&sealed));
        assert_eq!(key.open(&sealed).as_deref(), Some("Walked to work the long way.\n"));
        let (_, other) = Lock::new("another passphrase");
        assert_eq!(other.open(&sealed), None);
        // Sealing twice gives different bytes, so the same text doesn't show through.
        assert_ne!(sealed, key.seal("Walked to work the long way.\n"));
        assert!(lock.unlock("a long passphrase").is_some());
    }

    #[test]
    fn a_changed_page_does_not_open() {
        let (_, key) = Lock::new("a long passphrase");
        let mut sealed = key.seal("Today.");
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert_eq!(key.open(&sealed), None);
        assert_eq!(key.open(b"Plain text, not a page."), None);
    }

    #[test]
    fn a_lock_opens_only_with_its_passphrase() {
        let (lock, _) = Lock::new("correct horse");
        let again = Lock::from_bytes(&lock.to_bytes()).expect("a lock file reads back");
        assert!(again.unlock("correct horse").is_some());
        assert!(again.unlock("correct horses").is_none());
        assert!(Lock::from_bytes(b"not a lock file").is_none());
    }

    #[test]
    fn a_lock_file_that_asks_too_much_is_damaged() {
        let (lock, _) = Lock::new("correct horse");
        let mut bytes = lock.to_bytes();
        // The cost the file asks for, inflated past anything honest: opening it must say no at
        // once, not set out to use gigabytes.
        bytes[LOCK.len()..LOCK.len() + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Lock::from_bytes(&bytes).is_none());
        let mut bytes = lock.to_bytes();
        bytes.truncate(bytes.len() - 20);
        assert!(Lock::from_bytes(&bytes).is_none(), "a check too short to be a seal");
        // One byte appended is a different check, and no passphrase opens it.
        let mut bytes = lock.to_bytes();
        bytes.push(0);
        let again = Lock::from_bytes(&bytes).expect("it still reads as a lock");
        assert!(again.unlock("correct horse").is_none());
    }

    #[test]
    fn an_empty_page_seals_and_opens_and_kinds_do_not_cross() {
        let (lock, key) = Lock::new("correct horse");
        assert_eq!(key.open(&key.seal("")).as_deref(), Some(""));
        // A lock file is not a sealed page, and a page cut in half is not either.
        assert_eq!(key.open(&lock.to_bytes()), None);
        assert_eq!(key.open(&key.seal("x")[..10]), None);
    }

    #[test]
    fn the_same_words_from_another_keyboard_open_it() {
        // "é" as one character, and as an “e” with an accent after it.
        let (lock, _) = Lock::new("caf\u{e9} au lait");
        assert!(lock.unlock("cafe\u{301} au lait").is_some());
    }
}
