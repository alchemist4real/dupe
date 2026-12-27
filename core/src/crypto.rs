//! One 128-bit pairing code, shown as a QR on one device and scanned by the
//! other. The room address, the auth token and the encryption key are all
//! derived from it, so the relay never sees anything it could decrypt with.

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use hkdf::Hkdf;
use sha2::Sha256;

/// Crockford base32: no I, L, O or U, so a code survives being read out loud.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

pub struct Pair {
    code: [u8; 16],
    pub room: String,
    pub auth: String,
    cipher: XChaCha20Poly1305,
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("the OS has no randomness to give");
    b
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

impl Pair {
    pub fn generate() -> Self {
        Self::from_bytes(random())
    }

    fn from_bytes(code: [u8; 16]) -> Self {
        let hk = Hkdf::<Sha256>::new(Some(b"dupe/v1"), &code);
        let (mut room, mut auth, mut key) = ([0; 16], [0; 32], [0; 32]);
        hk.expand(b"room", &mut room).unwrap();
        hk.expand(b"auth", &mut auth).unwrap();
        hk.expand(b"key", &mut key).unwrap();
        Self {
            code,
            room: hex(&room),
            auth: hex(&auth),
            cipher: XChaCha20Poly1305::new(&key.into()),
        }
    }

    /// `DUPE-XXXXX-XXXXX-XXXXX-XXXXX-XXXXXX`
    pub fn code(&self) -> String {
        let n = u128::from_be_bytes(self.code);
        let mut out = String::from("DUPE");
        for i in 0..26 {
            if i % 5 == 0 && i < 25 {
                out.push('-');
            }
            out.push(ALPHABET[(n >> (125 - i * 5) & 31) as usize] as char);
        }
        out
    }

    /// Forgiving on purpose: case, spaces, dashes and look-alikes don't matter.
    pub fn parse(text: &str) -> Option<Self> {
        let clean: String = text
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let body = clean.strip_prefix("DUPE").unwrap_or(&clean);
        if body.len() != 26 {
            return None;
        }
        let mut n: u128 = 0;
        for (i, c) in body.bytes().enumerate() {
            let c = match c {
                b'O' => b'0',
                b'I' | b'L' => b'1',
                c => c,
            };
            let v = ALPHABET.iter().position(|a| *a == c)? as u128;
            if i == 0 && v > 7 {
                return None; // 26 * 5 = 130 bits, the top two are always zero
            }
            n = n << 5 | v;
        }
        Some(Self::from_bytes(n.to_be_bytes()))
    }

    fn aad(&self, from: &str) -> Vec<u8> {
        format!("{}|{from}", self.room).into_bytes()
    }

    pub fn seal(&self, from: &str, plain: &[u8]) -> String {
        let nonce: [u8; 24] = random();
        let aad = self.aad(from);
        let payload = Payload { msg: plain, aad: &aad };
        let mut out = nonce.to_vec();
        out.extend(self.cipher.encrypt(XNonce::from_slice(&nonce), payload).expect("seal"));
        B64.encode(out)
    }

    pub fn open(&self, from: &str, body: &str) -> Option<Vec<u8>> {
        let raw = B64.decode(body).ok()?;
        let (nonce, ct) = raw.split_at_checked(24)?;
        let aad = self.aad(from);
        self.cipher
            .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: &aad })
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_round_trips_even_when_typed_badly() {
        for _ in 0..200 {
            let a = Pair::generate();
            let sloppy = a.code().to_lowercase().replace('-', " ").replace('0', "o");
            let b = Pair::parse(&sloppy).expect("parses");
            assert_eq!((&a.room, &a.auth), (&b.room, &b.auth));
        }
        assert!(Pair::parse("DUPE-nope").is_none());
        assert!(Pair::parse(&"Z".repeat(26)).is_none());
    }

    #[test]
    fn sealed_means_sealed() {
        let (a, b) = (Pair::generate(), Pair::generate());
        let body = a.seal("aa", b"hi");
        assert_eq!(a.open("aa", &body).unwrap(), b"hi");
        assert!(a.open("bb", &body).is_none(), "sender is authenticated");
        assert!(b.open("aa", &body).is_none(), "other rooms can't read it");
        assert!(a.open("aa", "AAAA").is_none());
    }
}
