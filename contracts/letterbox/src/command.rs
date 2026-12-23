//! What a letter asks for, read from its subject, and the email addresses it names.

use thruput_sdk::*;

/// The most bytes an email address has: the most a path in SMTP holds.
pub const EMAIL_BYTES: usize = 254;
/// The most bytes an address's local part has, before the `@`.
pub const LOCAL_BYTES: usize = 64;
/// The most bytes a domain name has.
pub const DOMAIN_BYTES: usize = 253;
/// The most bytes one of its labels has.
pub const LABEL_BYTES: usize = 63;

/// An email address, lowercased: `local@domain`.
pub type Email = heapless::String<EMAIL_BYTES>;

/// What a letter's subject asks for. Words are separated by spaces; `send`, `withdraw` and `to`
/// may be in any case.
// Boxing `Transfer`'s address would cost an allocation a letter.
#[allow(clippy::large_enum_variant)]
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Command {
    /// `send <amount> to <email address>`: move tokens to another mailbox.
    Send(Transfer) = 0,
    /// `withdraw <amount> to <base58 address>`: pay tokens out to an account on the chain.
    Withdraw(Withdraw) = 1,
}

/// Tokens to move from the sender's mailbox to the mailbox of `to`.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Transfer {
    pub amount: i128,
    pub to: Email,
}

/// Tokens to pay from the sender's mailbox to the account `to` on the chain.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Withdraw {
    pub amount: i128,
    pub to: ContractAddress,
}

/// The command in `subject`, a relaxed field value, or `None` if it is not exactly one.
pub fn parse(subject: &[u8]) -> Option<Command> {
    let mut words = subject.split(|&c| c == b' ');
    let (verb, amount, to, target) = (words.next()?, words.next()?, words.next()?, words.next()?);
    if words.next().is_some() || !to.eq_ignore_ascii_case(b"to") {
        return None;
    }
    let amount = parse_amount(amount)?;
    if verb.eq_ignore_ascii_case(b"send") {
        let to = email(target)?;
        Some(Command::Send(Transfer { amount, to }))
    } else if verb.eq_ignore_ascii_case(b"withdraw") {
        let to = base58_address(target)?;
        Some(Command::Withdraw(Withdraw { amount, to }))
    } else {
        None
    }
}

/// A positive amount in decimal digits.
fn parse_amount(digits: &[u8]) -> Option<i128> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let amount = digits.iter().try_fold(0i128, |n, d| {
        n.checked_mul(10)?.checked_add(i128::from(d - b'0'))
    })?;
    (amount > 0).then_some(amount)
}

/// The one address in a `From` or `To` value: a bare address, or `Name <address>`. A list of
/// addresses is refused, so that a provider that checks only the first cannot credit another.
pub fn header_address(value: &[u8]) -> Option<Email> {
    let Some((b'>', rest)) = value.split_last() else {
        return email(value);
    };
    let open = rest.iter().rposition(|&c| c == b'<')?;
    // The name may say anything in quotes, and nothing outside them that starts another address.
    let (mut quoted, mut escaped) = (false, false);
    for &c in &rest[..open] {
        match c {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b'<' | b'>' | b',' | b';' | b':' | b'@' if !quoted => return None,
            _ => {}
        }
    }
    if quoted {
        return None;
    }
    email(&rest[open + 1..])
}

/// `text` as an [`Email`], lowercased, if it is one: a dot-atom local part, an `@`, and a domain
/// of two labels or more.
pub fn email(text: &[u8]) -> Option<Email> {
    if text.len() > EMAIL_BYTES {
        return None;
    }
    let at = text.iter().position(|&c| c == b'@')?;
    let (local, domain) = (&text[..at], &text[at + 1..]);
    let atext = |c: &u8| c.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(c);
    let local_ok = (1..=LOCAL_BYTES).contains(&local.len())
        && local
            .split(|&c| c == b'.')
            .all(|atom| !atom.is_empty() && atom.iter().all(atext));
    if !local_ok || !is_domain(domain) {
        return None;
    }
    let mut out = Email::new();
    for &c in text {
        out.push(char::from(c.to_ascii_lowercase())).ok()?;
    }
    Some(out)
}

/// Whether `text` is a domain name of two labels or more: letters, digits and inner hyphens, up
/// to [`LABEL_BYTES`] to a label and [`DOMAIN_BYTES`] in all.
pub(crate) fn is_domain(text: &[u8]) -> bool {
    let label = |l: &[u8]| {
        (1..=LABEL_BYTES).contains(&l.len())
            && l.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'-')
            && l[0] != b'-'
            && l[l.len() - 1] != b'-'
    };
    text.len() <= DOMAIN_BYTES && text.contains(&b'.') && text.split(|&c| c == b'.').all(label)
}

/// The address `text` encodes in base58, as Thruput's wallets and explorer show addresses: exactly
/// 32 bytes, with a leading `1` for each leading zero byte.
pub fn base58_address(text: &[u8]) -> Option<ContractAddress> {
    let text = core::str::from_utf8(text).ok()?;
    base58::decode_fixed::<32>(text)
        .ok()
        .map(ContractAddress::from)
}
