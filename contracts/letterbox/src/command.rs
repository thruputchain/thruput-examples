//! What a letter asks for, read from its subject, and the email addresses it names.

use thruput_sdk::*;

/// An email address, lowercased: `local@domain`. 254 bytes is the most a path in SMTP holds.
pub type Email = heapless::String<254>;

/// What a letter's subject asks for. Words are separated by spaces; `send`, `withdraw` and `to`
/// may be in any case.
// A `Send` holds an address of up to 254 bytes, a `Withdraw` one of 32. Boxing the larger saves
// copying it once a letter, and costs an allocation.
#[allow(clippy::large_enum_variant)]
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Command {
    /// `send <amount> to <email address>`: move tokens to another mailbox.
    Send(Send) = 0,
    /// `withdraw <amount> to <base58 address>`: pay tokens out to an account on the chain.
    Withdraw(Withdraw) = 1,
}

#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Send {
    pub amount: i128,
    pub to: Email,
}

#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Withdraw {
    pub amount: i128,
    pub to: ContractAddress,
}

impl Command {
    pub fn amount(&self) -> i128 {
        match self {
            Command::Send(send) => send.amount,
            Command::Withdraw(withdraw) => withdraw.amount,
        }
    }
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
        Some(Command::Send(Send { amount, to }))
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

/// The address in a `From` or `To` value: the part in angle brackets, as in
/// `Alice <alice@example.com>`, or the whole value if it is a bare address.
pub fn mailbox(value: &[u8]) -> Option<Email> {
    match value.split_last() {
        // An address holds no `<`, so the last one opens it, whatever the name before it says.
        Some((b'>', rest)) => email(&rest[rest.iter().rposition(|&c| c == b'<')? + 1..]),
        _ => email(value),
    }
}

/// `text` as an [`Email`], lowercased, if it is one: a dot-atom local part, an `@`, and a domain
/// of two labels or more.
pub fn email(text: &[u8]) -> Option<Email> {
    if text.len() > Email::new().capacity() {
        return None;
    }
    let at = text.iter().position(|&c| c == b'@')?;
    let (local, domain) = (&text[..at], &text[at + 1..]);
    let atext = |c: &u8| c.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(c);
    let local_ok = (1..=64).contains(&local.len())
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
/// to 63 to a label and 253 in all.
pub fn is_domain(text: &[u8]) -> bool {
    let label = |l: &[u8]| {
        (1..=63).contains(&l.len())
            && l.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'-')
            && l[0] != b'-'
            && l[l.len() - 1] != b'-'
    };
    text.len() <= 253 && text.contains(&b'.') && text.split(|&c| c == b'.').all(label)
}

/// The address `text` encodes in base58, Bitcoin's alphabet, as Thruput's wallets and explorer
/// show addresses: exactly 32 bytes, with a leading `1` for each leading zero byte.
pub fn base58_address(text: &[u8]) -> Option<ContractAddress> {
    const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    if text.len() > 44 {
        return None;
    }
    let mut bytes = [0u8; 32];
    for c in text {
        let mut carry = ALPHABET.iter().position(|a| a == c)? as u32;
        for b in bytes.iter_mut().rev() {
            carry += u32::from(*b) * 58;
            *b = carry as u8;
            carry >>= 8;
        }
        if carry != 0 {
            return None;
        }
    }
    // One encoding for each address: as many leading `1`s as leading zero bytes.
    let ones = text.iter().take_while(|&&c| c == b'1').count();
    let zeros = bytes.iter().take_while(|&&b| b == 0).count();
    (ones == zeros).then(|| ContractAddress::from(bytes))
}
