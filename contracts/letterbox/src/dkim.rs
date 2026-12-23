//! Reading a letter: the header fields of an email, and the DKIM signature on them (RFC 6376).
//!
//! [`read`] finds the signature, puts the fields it signs into their signed form, and returns
//! that form with the signature, for a key to check. It needs no host call, so it runs the same
//! on and off the chain. The body is never read: a letter is its header fields.

use alloc::vec::Vec;

/// Why a letter could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The header fields are not `Name: value` lines that end in CRLF, or there are more than
    /// [`MAX_FIELDS`].
    Malformed,
    /// No field is a `DKIM-Signature`.
    NotSigned,
    /// The signature's tags do not parse, one appears twice, or there are more than [`MAX_TAGS`]
    /// tags or [`MAX_SIGNED`] names in `h=`.
    BadTags,
    /// The signature lacks one of the tags `v`, `a`, `b`, `bh`, `c`, `d`, `h`, `s` and `t`.
    MissingTag,
    /// The signature is not version 1 and `rsa-sha256`, with relaxed header canonicalization.
    Unsupported,
    /// `b=` is not base64, or `t=` or `x=` is not a number of seconds.
    BadEncoding,
    /// `From`, `To`, `Subject` or `Message-ID` is missing, appears twice, or is not signed.
    Unsigned,
}

/// The fields a letter must have once each, and sign: who sent it, to whom, what it says, and
/// which message it is.
pub const REQUIRED: [&[u8]; 4] = [b"from", b"to", b"subject", b"message-id"];

/// A letter's signature, and what it signs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Letter {
    /// `d=`, the domain that signed, lowercased.
    pub domain: Vec<u8>,
    /// `s=`, which of the domain's keys signed, lowercased.
    pub selector: Vec<u8>,
    /// `t=`: when it was signed, in seconds since 1970.
    pub signed_at: u64,
    /// `x=`: when the signature expires, if it does.
    pub expires_at: Option<u64>,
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

/// The most tags a signature may have, and the most names its `h=` may list. Finding each
/// signed field takes a look at every field, so these bound the work a letter costs.
pub const MAX_TAGS: usize = 32;
pub const MAX_SIGNED: usize = 64;

/// The most digits `t=` and `x=` may have. Ten digits of seconds reach the year 2286, and fit a
/// `TimePoint`'s nanoseconds.
pub const MAX_TIME_DIGITS: usize = 10;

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
pub fn read(block: &[u8]) -> Result<Letter, Fault> {
    let fields = fields(block)?;
    let at = fields
        .iter()
        .position(|f| f.name.eq_ignore_ascii_case(b"dkim-signature"))
        .ok_or(Fault::NotSigned)?;
    let tags = tags(fields[at].value)?;
    let tag = |name: &[u8]| tags.iter().find(|t| t.name == name).map(|t| t.value);
    let required = |name: &[u8]| tag(name).ok_or(Fault::MissingTag);

    let header_canon = required(b"c")?.split(|&c| c == b'/').next();
    if required(b"v")? != b"1"
        || required(b"a")? != b"rsa-sha256"
        || header_canon != Some(&b"relaxed"[..])
    {
        return Err(Fault::Unsupported);
    }
    required(b"bh")?;
    let domain = required(b"d")?.to_ascii_lowercase();
    let selector = required(b"s")?.to_ascii_lowercase();
    let signed_at = seconds(required(b"t")?)?;
    let expires_at = tag(b"x").map(seconds).transpose()?;
    let signature = base64(required(b"b")?)?;
    if domain.is_empty() || selector.is_empty() {
        return Err(Fault::BadTags);
    }

    // The signed fields, in the order `h=` names them. Each name takes the last instance not yet
    // taken; a name with none left adds nothing (RFC 6376, section 5.4.2).
    let mut taken = alloc::vec![false; fields.len()];
    taken[at] = true;
    let mut signed = Vec::with_capacity(block.len());
    for (n, name) in required(b"h")?
        .split(|&c| c == b':')
        .map(trim_fws)
        .enumerate()
    {
        if name.is_empty() || n == MAX_SIGNED {
            return Err(Fault::BadTags);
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

    // Each required field once, and signed. With one instance, the signed one is the one read.
    let mut values: [Vec<u8>; 4] = Default::default();
    for (value, name) in values.iter_mut().zip(REQUIRED) {
        let mut found =
            (0..fields.len()).filter(|&i| i != at && fields[i].name.eq_ignore_ascii_case(name));
        match (found.next(), found.next()) {
            (Some(i), None) if taken[i] => relaxed_value(fields[i].value, value),
            _ => return Err(Fault::Unsigned),
        }
    }

    // Last, the signature's own field, with the value of `b=` taken out, and no CRLF.
    let unsigned = without_b(fields[at].value);
    relaxed(
        &Field {
            name: fields[at].name,
            value: &unsigned,
        },
        &mut signed,
    );

    let [from, to, subject, message_id] = values;
    Ok(Letter {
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
fn fields(block: &[u8]) -> Result<Vec<Field<'_>>, Fault> {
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
                    .ok_or(Fault::Malformed)?;
            if block[cr] != b'\r' || block.get(cr + 1) != Some(&b'\n') {
                return Err(Fault::Malformed);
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
            .ok_or(Fault::Malformed)?;
        let name = trim_end_wsp(&line[..colon]);
        if name.is_empty()
            || !name.iter().all(|c| (33..=126).contains(c))
            || out.len() == MAX_FIELDS
        {
            return Err(Fault::Malformed);
        }
        out.push(Field {
            name,
            value: &line[colon + 1..],
        });
    }
    Ok(out)
}

// Parse a tag list: `name=value` pairs separated by semicolons, with folding white space
// around each part, and perhaps a semicolon at the end (RFC 6376, section 3.2).
fn tags(value: &[u8]) -> Result<Vec<Tag<'_>>, Fault> {
    let mut out: Vec<Tag> = Vec::new();
    let parts: Vec<&[u8]> = value.split(|&c| c == b';').collect();
    for (i, part) in parts.iter().enumerate() {
        if i == parts.len() - 1 && trim_fws(part).is_empty() {
            break;
        }
        let eq = part.iter().position(|&c| c == b'=').ok_or(Fault::BadTags)?;
        let name = trim_fws(&part[..eq]);
        let good_name = name.first().is_some_and(u8::is_ascii_alphabetic)
            && name.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_');
        if !good_name || out.len() == MAX_TAGS || out.iter().any(|t| t.name == name) {
            return Err(Fault::BadTags);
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

fn seconds(digits: &[u8]) -> Result<u64, Fault> {
    if digits.is_empty() || digits.len() > MAX_TIME_DIGITS || !digits.iter().all(u8::is_ascii_digit)
    {
        return Err(Fault::BadEncoding);
    }
    Ok(digits.iter().fold(0, |n, d| n * 10 + u64::from(d - b'0')))
}

// Decode base64 with padding, skipping folding white space, as `b=` is written.
fn base64(text: &[u8]) -> Result<Vec<u8>, Fault> {
    let chars: Vec<u8> = text.iter().copied().filter(|c| !is_fws(c)).collect();
    if !chars.len().is_multiple_of(4) {
        return Err(Fault::BadEncoding);
    }
    let pad = chars.iter().rev().take_while(|&&c| c == b'=').count();
    if pad > 2 {
        return Err(Fault::BadEncoding);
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
            _ => return Err(Fault::BadEncoding),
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
        _ => return Err(Fault::BadEncoding),
    }
    Ok(out)
}
