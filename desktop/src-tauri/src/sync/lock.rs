// The locks of sync. Everything that goes to the server is locked here first, and nothing that comes back is used before it
// opened here. Only known building blocks, all from ring: HKDF-SHA256, HMAC-SHA256, ChaCha20-Poly1305, X25519 (pair.rs).
//
// - A vault is an id (random, the server knows it) and the account key (256 random bits, only on the person's computers).
// - An item's name on the server is a keyed hash of its kind, name, version, writer and part: the server sees neither what
//   an item is nor that two versions belong together.
// - Each item has its own key (HKDF of the account key with the item's id) and a fresh random nonce. The vault, the id, the
//   kind, the version and the part are bound to it as associated data, so an item that the server puts in the place of
//   another, or an older version, does not open.
// - The text is filled up with zeros to one of a few sizes (an eighth of its power of two), so the size says little.
// - The recovery code is 160 random bits. It locks the account key for the server to keep; a code with that many bits
//   cannot be guessed, so no slow hash is needed.

use ring::{aead, hkdf, hmac};
use sha2::{Digest as _, Sha256};

use crate::account::{b64url_decode, random_bytes};
use crate::connectors::oauth::b64url;

pub(super) type Key = [u8; 32];
const FORMAT: &str = "practorum-sync/1";

/// HKDF-SHA256: 32 bytes for one use, named by `info`.
pub(super) fn derive(secret: &[u8], salt: &[u8], info: &[&str]) -> Key {
    let info: Vec<&[u8]> = info.iter().flat_map(|s| [s.as_bytes(), b"\n"]).collect();
    let mut out = [0u8; 32];
    hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(secret).expand(&info, hkdf::HKDF_SHA256)
        .and_then(|okm| okm.fill(&mut out)).expect("32 bytes are a length HKDF-SHA256 gives");
    out
}

/// The size `n` bytes are filled up to: the next eighth of its power of two, 1 KiB at least.
fn room(n: usize) -> usize {
    let step = (n.next_power_of_two() / 16).max(1024);
    n.div_ceil(step) * step
}

fn cipher(key: &Key) -> aead::LessSafeKey {
    aead::LessSafeKey::new(aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key).expect("a key of 32 bytes"))
}

pub(super) fn seal(key: &Key, bound: &[&str], plain: &[u8]) -> Result<String, String> {
    let nonce: [u8; 12] = random_bytes()?;
    let mut text = Vec::with_capacity(room(plain.len() + 4) + 28);
    text.extend(u32::try_from(plain.len()).map_err(|_| "too large to lock")?.to_le_bytes());
    text.extend(plain);
    text.resize(room(plain.len() + 4), 0);
    cipher(key).seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::from(bound.join("\n")), &mut text)
        .map_err(|_| "could not lock it".to_string())?;
    text.splice(0..0, nonce);
    Ok(b64url(&text))
}

/// None: another key, another place or version, or a changed byte.
pub(super) fn open(key: &Key, bound: &[&str], text: &str) -> Option<Vec<u8>> {
    let mut all = b64url_decode(text)?;
    let nonce: [u8; 12] = all.get(..12)?.try_into().ok()?;
    let plain = cipher(key).open_in_place(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::from(bound.join("\n")), &mut all[12..]).ok()?;
    let len = u32::from_le_bytes(plain.get(..4)?.try_into().ok()?) as usize;
    plain.get(4..4usize.checked_add(len)?).map(<[u8]>::to_vec)
}

/// What an item is. `t` is its version: a version of one writer is given once.
pub(super) struct Item<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub t: u64,
    pub by: &'a str,
    pub part: usize,
    pub of: usize,
}

#[derive(Clone, PartialEq)]
pub(super) struct Vault {
    pub id: String,
    pub key: Key,
}

impl Vault {
    pub fn new() -> Result<Vault, String> {
        Ok(Vault { id: b64url(&random_bytes::<32>()?), key: random_bytes()? })
    }

    /// As the keychain keeps it: `<id>.<key>`.
    pub fn to_text(&self) -> String {
        format!("{}.{}", self.id, b64url(&self.key))
    }

    pub fn from_text(s: &str) -> Option<Vault> {
        let (id, key) = s.split_once('.')?;
        Some(Vault { id: id.to_string(), key: b64url_decode(key)?.try_into().ok()? })
    }

    pub fn id_of(&self, i: &Item) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &derive(&self.key, self.id.as_bytes(), &[FORMAT, "names"]));
        b64url(hmac::sign(&key, [i.kind, i.name, &i.t.to_string(), i.by, &i.part.to_string()].join("\n").as_bytes()).as_ref())
    }

    fn with<T>(&self, i: &Item, f: impl FnOnce(&Key, &[&str]) -> T) -> T {
        let id = self.id_of(i);
        let (t, part) = (i.t.to_string(), format!("{}/{}", i.part, i.of));
        f(&derive(&self.key, self.id.as_bytes(), &[FORMAT, "item", &id]), &[FORMAT, &self.id, &id, i.kind, &t, &part])
    }

    pub fn seal(&self, i: &Item, plain: &[u8]) -> Result<String, String> {
        self.with(i, |key, bound| seal(key, bound, plain))
    }

    pub fn open(&self, i: &Item, text: &str) -> Option<Vec<u8>> {
        self.with(i, |key, bound| open(key, bound, text))
    }

    /// The account key locked with a recovery code, with the head this computer knows now. A server cannot start a computer that
    /// comes with the code on a head older than the code, but on any after it: the app shows the date of what it got.
    pub fn wrap(&self, code: &Code, n: u64, h: &str) -> Result<String, String> {
        seal(&derive(code, self.id.as_bytes(), &[FORMAT, "recovery"]), &[FORMAT, &self.id, "recovery"], self.carry(n, h).as_bytes())
    }

    pub fn unwrap(id: &str, code: &Code, text: &str) -> Option<(Vault, u64, String)> {
        Vault::carried(id, &open(&derive(code, id.as_bytes(), &[FORMAT, "recovery"]), &[FORMAT, id, "recovery"], text)?)
    }

    /// What a new computer gets: the key, and the number and hash of the newest head.
    pub fn carry(&self, n: u64, h: &str) -> String {
        format!("{}\n{n}\n{h}", b64url(&self.key))
    }

    pub fn carried(id: &str, plain: &[u8]) -> Option<(Vault, u64, String)> {
        let text = std::str::from_utf8(plain).ok()?;
        let mut parts = text.split('\n');
        let key = b64url_decode(parts.next()?)?.try_into().ok()?;
        Some((Vault { id: id.to_string(), key }, parts.next()?.parse().ok()?, parts.next()?.to_string()))
    }
}

pub(super) fn hash(text: &[u8]) -> String {
    b64url(&Sha256::digest(text)[..16])
}

// ---------- the recovery code ----------

pub(super) type Code = [u8; 20];
/// Crockford's base32: no I, L, O or U. What a person reads as one of them is taken for the digit it looks like.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Eight groups of four: `7K3D-…`.
pub(super) fn code_text(code: &Code) -> String {
    let mut out = String::new();
    for (i, five) in code.chunks(5).enumerate() {
        let n = five.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
        for k in (0..8).rev() {
            if k % 4 == 3 && !(i == 0 && k == 7) {
                out.push('-');
            }
            out.push(LETTERS[(n >> (5 * k) & 31) as usize] as char);
        }
    }
    out
}

pub(super) fn parse_code(text: &str) -> Option<Code> {
    let mut digits = Vec::with_capacity(32);
    for c in text.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        let c = match c.to_ascii_uppercase() { 'O' => '0', 'I' | 'L' => '1', c => c };
        digits.push(LETTERS.iter().position(|l| *l as char == c)? as u64);
    }
    if digits.len() != 32 {
        return None;
    }
    let mut out = [0u8; 20];
    for (five, eight) in out.chunks_mut(5).zip(digits.chunks(8)) {
        let n = eight.iter().fold(0u64, |n, d| n << 5 | d);
        five.copy_from_slice(&n.to_be_bytes()[3..]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item<'a>(kind: &'a str, name: &'a str, t: u64, part: usize) -> Item<'a> {
        Item { kind, name, t, by: "me", part, of: 2 }
    }

    #[test]
    fn an_item_opens_only_in_its_own_place_with_its_own_key() {
        let v = Vault::new().unwrap();
        let text = v.seal(&item("skill", "a", 7, 0), b"hello").unwrap();
        assert_eq!(v.open(&item("skill", "a", 7, 0), &text).unwrap(), b"hello");
        for (what, i) in [("name", item("skill", "b", 7, 0)), ("version", item("skill", "a", 6, 0)), ("kind", item("run", "a", 7, 0)), ("part", item("skill", "a", 7, 1))] {
            assert!(v.open(&i, &text).is_none(), "another {what}");
        }
        assert!(v.open(&Item { of: 3, ..item("skill", "a", 7, 0) }, &text).is_none(), "another number of parts");
        assert!(v.open(&Item { by: "you", ..item("skill", "a", 7, 0) }, &text).is_none(), "another writer");
        assert!(Vault { key: Vault::new().unwrap().key, id: v.id.clone() }.open(&item("skill", "a", 7, 0), &text).is_none(), "another key");
        assert!(Vault { id: "x".into(), key: v.key }.open(&item("skill", "a", 7, 0), &text).is_none(), "another vault");
        let mut raw = b64url_decode(&text).unwrap();
        for at in [0, 12, raw.len() - 1] {
            raw[at] ^= 1;
            assert!(v.open(&item("skill", "a", 7, 0), &b64url(&raw)).is_none(), "a changed byte at {at}");
            raw[at] ^= 1;
        }
        assert!(v.open(&item("skill", "a", 7, 0), "").is_none() && v.open(&item("skill", "a", 7, 0), "AAAA").is_none());
        assert_ne!(text, v.seal(&item("skill", "a", 7, 0), b"hello").unwrap(), "a fresh nonce each time");
    }

    #[test]
    fn sizes_are_rounded_and_the_largest_part_fits_the_server() {
        let v = Vault::new().unwrap();
        let len = |n: usize| v.seal(&item("run", "a", 1, 0), &vec![1; n]).unwrap().len();
        assert_eq!(len(1), len(1000));
        assert_eq!(len(66_000), len(70_000));
        assert!(len(super::super::PART) <= 1_000_000, "{}", len(super::super::PART));
        assert_eq!(room(1_048_577), 1_179_648);
    }

    #[test]
    fn a_recovery_code_reads_back_also_with_the_letters_people_mix_up() {
        let code: Code = random_bytes().unwrap();
        let text = code_text(&code);
        assert_eq!((text.len(), text.matches('-').count()), (39, 7), "{text}");
        assert_eq!(parse_code(&text), Some(code));
        assert_eq!(parse_code(&text.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l")), Some(code));
        assert_eq!(code_text(&[0xff; 20]), "ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ");
        for bad in ["", "7K3D", &text[1..], &format!("{text}0"), &text.replacen(|c: char| c != '-', "U", 1)] {
            assert_eq!(parse_code(bad), None, "{bad}");
        }
        let v = Vault::new().unwrap();
        let locked = v.wrap(&code, 9, "hh").unwrap();
        let (got, n, h) = Vault::unwrap(&v.id, &code, &locked).unwrap();
        assert!(got == v && n == 9 && h == "hh");
        let mut other = code;
        other[19] ^= 1;
        assert!(Vault::unwrap(&v.id, &other, &locked).is_none(), "one bit off");
        assert!(Vault::unwrap("another", &code, &locked).is_none(), "a code belongs to one vault");
        assert!(Vault::from_text(&v.to_text()).unwrap() == v);
    }
}
