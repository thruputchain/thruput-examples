//! Reads an email's header fields and the DKIM signature on them (RFC 6376). The body is never
//! read, and no host call is made, so it runs the same off the chain.

use crate::LetterboxError;
use alloc::vec::Vec;
use thruput_sdk::{TimePoint, TimeSpan};

/// The fields a letter must have once each, and sign: who sent it, to whom, what it says, and
/// which message it is.
pub const REQUIRED_FIELDS: [&[u8]; 4] = [b"from", b"to", b"subject", b"message-id"];

/// A letter's signature, and what it signs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedLetter {
    /// `d=`, the domain that signed, lowercased.
    pub domain: Vec<u8>,
    /// `s=`, which of the domain's keys signed, lowercased.
    pub selector: Vec<u8>,
    /// `t=`: when it was signed.
    pub signed_at: TimePoint,
    /// `x=`: when the signature expires, if it does.
    pub expires_at: Option<TimePoint>,
    /// The signed values of `From`, `To`, `Subject` and `Message-ID`, in relaxed form.
    pub from: Vec<u8>,
    pub to: Vec<u8>,
    pub subject: Vec<u8>,
    pub message_id: Vec<u8>,
    /// What the signature signs: its SHA-256 is the digest the key checks.
    pub signed: Vec<u8>,
    /// `b=`, decoded.
    pub signature: Vec<u8>,
}

/// The most header fields a letter may have. A provider signs about a dozen; a client sends only
/// the fields the signature names, and the signature.
pub const MAX_FIELDS: usize = 64;

/// The most tags a signature may have.
pub const MAX_TAGS: usize = 32;

/// The most names a signature's `h=` may list. Finding each signed field takes a look at every
/// field, so this and [`MAX_FIELDS`] bound the work a letter costs.
pub const MAX_SIGNED: usize = 64;

// The most digits `t=` and `x=` may have: ten digits of seconds fit a `TimePoint`'s nanoseconds.
const MAX_TIME_DIGITS: usize = 10;

struct Field<'a> {
    name: &'a [u8],
    /// Everything after the colon, folds included, without the final CRLF.
    value: &'a [u8],
}

struct Tag<'a> {
    name: &'a [u8],
    value: &'a [u8],
}

/// Read `block`, the header fields of an email, each ending in CRLF, and optionally the blank
/// line after them. The signature checked is the first `DKIM-Signature` field: the one added
/// last.
pub fn read(block: &[u8]) -> Result<SignedLetter, LetterboxError> {
    let fields = parse_fields(block)?;
    let signature_at = fields
        .iter()
        .position(|f| f.name.eq_ignore_ascii_case(b"dkim-signature"))
        .ok_or(LetterboxError::NotSigned)?;
    let tags = parse_tags(fields[signature_at].value)?;
    let tag = |name: &[u8]| tags.iter().find(|t| t.name == name).map(|t| t.value);
    let required = |name: &[u8]| tag(name).ok_or(LetterboxError::MissingTag);

    let header_canon = required(b"c")?.split(|&c| c == b'/').next();
    if required(b"v")? != b"1"
        || required(b"a")? != b"rsa-sha256"
        || header_canon != Some(&b"relaxed"[..])
    {
        return Err(LetterboxError::Unsupported);
    }
    required(b"bh")?;
    let domain = required(b"d")?.to_ascii_lowercase();
    let selector = required(b"s")?.to_ascii_lowercase();
    let signed_at = parse_seconds(required(b"t")?)?;
    let expires_at = tag(b"x").map(parse_seconds).transpose()?;
    let signature = decode_base64(required(b"b")?)?;
    if domain.is_empty() || selector.is_empty() {
        return Err(LetterboxError::BadTags);
    }

    let (mut signed, taken) = signed_fields(&fields, signature_at, required(b"h")?)?;

    // Each required field once, and signed. With one instance, the signed one is the one read.
    let mut values: [Vec<u8>; REQUIRED_FIELDS.len()] = Default::default();
    for (value, name) in values.iter_mut().zip(REQUIRED_FIELDS) {
        let mut found = (0..fields.len())
            .filter(|&i| i != signature_at && fields[i].name.eq_ignore_ascii_case(name));
        match (found.next(), found.next()) {
            (Some(i), None) if taken[i] => relaxed_value(fields[i].value, value),
            _ => return Err(LetterboxError::Unsigned),
        }
    }

    // Last, the signature's own field, with the value of `b=` taken out, and no CRLF.
    let unsigned = without_b(fields[signature_at].value);
    relaxed(
        &Field {
            name: fields[signature_at].name,
            value: &unsigned,
        },
        &mut signed,
    );

    let [from, to, subject, message_id] = values;
    Ok(SignedLetter {
        domain,
        selector,
        signed_at,
        expires_at,
        from,
        to,
        subject,
        message_id,
        signed,
        signature,
    })
}

// Split the header block into fields. A field runs to a CRLF that is not followed by a space or
// a tab: those fold it onto the next line.
fn parse_fields(block: &[u8]) -> Result<Vec<Field<'_>>, LetterboxError> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < block.len() {
        if &block[at..] == b"\r\n" {
            break;
        }
        let start = at;
        let end = loop {
            let cr = at
                + block[at..]
                    .iter()
                    .position(|&c| c == b'\r' || c == b'\n')
                    .ok_or(LetterboxError::Malformed)?;
            if block[cr] != b'\r' || block.get(cr + 1) != Some(&b'\n') {
                return Err(LetterboxError::Malformed);
            }
            at = cr + 2;
            if !matches!(block.get(at), Some(b' ' | b'\t')) {
                break cr;
            }
        };
        let line = &block[start..end];
        let colon = line
            .iter()
            .position(|&c| c == b':')
            .ok_or(LetterboxError::Malformed)?;
        if out.len() == MAX_FIELDS {
            return Err(LetterboxError::Malformed);
        }
        let name = trim_end_wsp(&line[..colon]);
        if name.is_empty() || !name.iter().all(u8::is_ascii_graphic) {
            return Err(LetterboxError::Malformed);
        }
        out.push(Field {
            name,
            value: &line[colon + 1..],
        });
    }
    Ok(out)
}

// The signed fields, in relaxed form, in the order `h=` names them, and which fields they are.
// Each name takes the last instance not yet taken; a name with none left adds nothing (RFC 6376,
// section 5.4.2). The signature's own field is never one of them.
fn signed_fields(
    fields: &[Field],
    signature_at: usize,
    names: &[u8],
) -> Result<(Vec<u8>, Vec<bool>), LetterboxError> {
    let mut taken = alloc::vec![false; fields.len()];
    taken[signature_at] = true;
    let mut signed = Vec::new();
    for (n, name) in names.split(|&c| c == b':').map(trim_fws).enumerate() {
        if name.is_empty() || n == MAX_SIGNED {
            return Err(LetterboxError::BadTags);
        }
        if let Some(i) = (0..fields.len())
            .rev()
            .find(|&i| !taken[i] && fields[i].name.eq_ignore_ascii_case(name))
        {
            taken[i] = true;
            relaxed(&fields[i], &mut signed);
            signed.extend_from_slice(b"\r\n");
        }
    }
    Ok((signed, taken))
}

// Parse a tag list: `name=value` pairs separated by semicolons, with folding white space
// around each part, and perhaps a semicolon at the end (RFC 6376, section 3.2).
fn parse_tags(value: &[u8]) -> Result<Vec<Tag<'_>>, LetterboxError> {
    let mut out: Vec<Tag> = Vec::new();
    let parts: Vec<&[u8]> = value.split(|&c| c == b';').collect();
    for (i, part) in parts.iter().enumerate() {
        if i == parts.len() - 1 && trim_fws(part).is_empty() {
            break;
        }
        let eq = part
            .iter()
            .position(|&c| c == b'=')
            .ok_or(LetterboxError::BadTags)?;
        let name = trim_fws(&part[..eq]);
        let good_name = name.first().is_some_and(u8::is_ascii_alphabetic)
            && name.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_');
        if !good_name || out.len() == MAX_TAGS || out.iter().any(|t| t.name == name) {
            return Err(LetterboxError::BadTags);
        }
        out.push(Tag {
            name,
            value: trim_fws(&part[eq + 1..]),
        });
    }
    Ok(out)
}

// The signature's field value with the value of `b=`, and the white space around it, taken out:
// what the signer hashed before there was a signature to put there.
fn without_b(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    for (i, part) in value.split(|&c| c == b';').enumerate() {
        if i > 0 {
            out.push(b';');
        }
        match part.iter().position(|&c| c == b'=') {
            Some(eq) if trim_fws(&part[..eq]) == b"b" => out.extend_from_slice(&part[..=eq]),
            _ => out.extend_from_slice(part),
        }
    }
    out
}

// Append a field in relaxed form (RFC 6376, section 3.4.2), without the CRLF: the name
// lowercased, a colon, and the value unfolded, with each run of white space one space, and none
// at either end.
fn relaxed(field: &Field, out: &mut Vec<u8>) {
    out.extend(field.name.iter().map(u8::to_ascii_lowercase));
    out.push(b':');
    relaxed_value(field.value, out);
}

fn relaxed_value(value: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    let mut space = false;
    for &c in value {
        match c {
            // Unfolding: the parser only lets a CRLF through before a space or a tab.
            b'\r' | b'\n' => {}
            b' ' | b'\t' => space = true,
            _ => {
                if space && out.len() > start {
                    out.push(b' ');
                }
                space = false;
                out.push(c);
            }
        }
    }
}

fn is_fws(c: &u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

fn trim_fws(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|c| !is_fws(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|c| !is_fws(c)).map_or(start, |i| i + 1);
    &s[start..end]
}

fn trim_end_wsp(s: &[u8]) -> &[u8] {
    let end = s
        .iter()
        .rposition(|&c| c != b' ' && c != b'\t')
        .map_or(0, |i| i + 1);
    &s[..end]
}

// A time written as seconds since 1970.
fn parse_seconds(digits: &[u8]) -> Result<TimePoint, LetterboxError> {
    if digits.is_empty() || digits.len() > MAX_TIME_DIGITS || !digits.iter().all(u8::is_ascii_digit)
    {
        return Err(LetterboxError::BadEncoding);
    }
    let secs = digits.iter().fold(0, |n, d| n * 10 + u64::from(d - b'0'));
    Ok(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(secs))
}

// Decode base64 with padding, skipping folding white space, as `b=` is written.
fn decode_base64(text: &[u8]) -> Result<Vec<u8>, LetterboxError> {
    let chars: Vec<u8> = text.iter().copied().filter(|c| !is_fws(c)).collect();
    if !chars.len().is_multiple_of(4) {
        return Err(LetterboxError::BadEncoding);
    }
    let pad = chars.iter().rev().take_while(|&&c| c == b'=').count();
    if pad > 2 {
        return Err(LetterboxError::BadEncoding);
    }
    let mut out = Vec::with_capacity(chars.len() / 4 * 3);
    let mut acc = 0u32;
    for (i, &c) in chars[..chars.len() - pad].iter().enumerate() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(LetterboxError::BadEncoding),
        };
        acc = (acc << 6) | u32::from(v);
        if i % 4 == 3 {
            out.extend_from_slice(&acc.to_be_bytes()[1..]);
            acc = 0;
        }
    }
    // The bits padding leaves over must be zero, so that one value has one encoding.
    match pad {
        1 if acc & 0b11 == 0 => out.extend_from_slice(&(acc >> 2).to_be_bytes()[2..]),
        2 if acc & 0b1111 == 0 => out.push((acc >> 4) as u8),
        0 => {}
        _ => return Err(LetterboxError::BadEncoding),
    }
    Ok(out)
}
