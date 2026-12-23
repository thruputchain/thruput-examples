//! Letters for the tests: those dkimpy signed, in `fixtures/`, and new ones signed here with the
//! same throwaway keys.

#![allow(dead_code)]

use letterbox::dkim;
use letterbox::rsa::PublicKey;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// When dkimpy signed every fixture: 2027-01-15T08:00:00Z. See `fixtures/sign.py`.
pub const SIGNED_AT: u64 = 1_800_000_000;

pub const INBOX: &str = "letters@letterbox.example";

/// A key from `fixtures/keys.txt`: the domain that publishes it, its selector, and its modulus
/// and private exponent, big-endian.
#[derive(Clone)]
pub struct TestKey {
    pub domain: String,
    pub selector: String,
    pub n: Vec<u8>,
    pub d: Vec<u8>,
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// The key `domain` signs with.
pub fn key(domain: &str) -> TestKey {
    let text = std::fs::read_to_string(fixtures().join("keys.txt")).unwrap();
    let mut key = TestKey {
        domain: domain.into(),
        selector: String::new(),
        n: vec![],
        d: vec![],
    };
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        if words[0] != domain {
            continue;
        }
        key.selector = words[1].into();
        let value = hex::decode(words[3]).unwrap();
        match words[2] {
            "n" => key.n = value,
            "d" => key.d = value,
            _ => panic!("unknown field"),
        }
    }
    assert!(!key.n.is_empty(), "no key for {domain}");
    key
}

/// The header block of fixture `name`.eml: its fields, and the blank line after them.
pub fn letter(name: &str) -> Vec<u8> {
    let eml = std::fs::read(fixtures().join(format!("{name}.eml"))).unwrap();
    let end = eml.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    eml[..end + 4].to_vec()
}

pub fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// The PKCS #1 v1.5 signature `key` makes on `digest`.
pub fn rsa_sign(key: &TestKey, digest: &[u8; 32]) -> Vec<u8> {
    let public = PublicKey::new(&key.n).unwrap();
    let mut padded = vec![0; public.bytes()];
    public.pad(digest, &mut padded);
    let mut signature = vec![0; public.bytes()];
    assert!(public.pow(&padded, &key.d, &mut signature));
    signature
}

pub fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, &b| (n << 8) | u32::from(b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn base58(data: &[u8]) -> String {
    const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut digits: Vec<u8> = vec![];
    for &byte in data {
        let mut carry = u32::from(byte);
        for d in digits.iter_mut() {
            carry += u32::from(*d) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let zeros = data.iter().take_while(|&&b| b == 0).count();
    let mut out = "1".repeat(zeros);
    out.extend(digits.iter().rev().map(|&d| ALPHABET[d as usize] as char));
    out
}

/// Sign `block`, a letter whose signature has an empty `b=`: fill `b=` in with the signature
/// `key` makes. The signed form comes from `dkim::read`, which the fixtures check against dkimpy.
pub fn sign_block(key: &TestKey, block: &str) -> Vec<u8> {
    let read = dkim::read(block.as_bytes()).unwrap();
    let signature = base64(&rsa_sign(key, &digest(&read.signed)));
    let at = block.find(" b=").unwrap() + 3;
    let mut out = block[..at].to_string();
    out.push_str(&signature);
    out.push_str(&block[at..]);
    out.into_bytes()
}

/// A letter to sign: header fields, and the signature's tags.
#[derive(Clone)]
pub struct Draft {
    pub fields: Vec<(String, String)>,
    pub signed_at: u64,
    pub signs: String,
    /// More tags, written before `h=`: `x=…;`, say.
    pub extra: String,
}

impl Draft {
    /// A letter from `from` to the inbox, saying `subject`, with the fields Gmail signs, and
    /// `Message-ID` `<id@mail>`.
    pub fn new(from: &str, subject: &str, id: &str) -> Self {
        Self {
            fields: vec![
                ("From".into(), from.into()),
                ("To".into(), format!("Letterbox <{INBOX}>")),
                ("Subject".into(), subject.into()),
                ("Date".into(), "Fri, 15 Jan 2027 08:00:00 +0000".into()),
                ("Message-ID".into(), format!("<{id}@mail>")),
            ],
            signed_at: SIGNED_AT,
            signs: "to:subject:message-id:date:from:from:to:subject".into(),
            extra: String::new(),
        }
    }

    pub fn set(mut self, name: &str, value: &str) -> Self {
        self.fields.iter_mut().find(|(n, _)| n == name).unwrap().1 = value.into();
        self
    }

    pub fn at(mut self, signed_at: u64) -> Self {
        self.signed_at = signed_at;
        self
    }

    /// The letter, signed by `key` for its domain.
    pub fn sign(&self, key: &TestKey) -> Vec<u8> {
        self.sign_as(key, &key.domain)
    }

    /// The letter, signed by `key` with `d=` `domain`.
    pub fn sign_as(&self, key: &TestKey, domain: &str) -> Vec<u8> {
        sign_block(key, &self.unsigned(key, domain))
    }

    /// The letter as `key` would sign it with `d=` `domain`, with `b=` still empty.
    pub fn unsigned(&self, key: &TestKey, domain: &str) -> String {
        let mut block = format!(
            "DKIM-Signature: v=1; a=rsa-sha256; c=relaxed/relaxed; d={domain}; s={};\r\n\
             \tt={};{} h={};\r\n\
             \tbh=47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=; b=\r\n",
            key.selector, self.signed_at, self.extra, self.signs
        );
        for (name, value) in &self.fields {
            block.push_str(&format!("{name}: {value}\r\n"));
        }
        block
    }
}
