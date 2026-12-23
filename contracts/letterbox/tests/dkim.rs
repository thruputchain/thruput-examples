//! Reading letters and checking their signatures, off the chain: against letters dkimpy signed,
//! and letters changed or broken on purpose.

mod common;

use common::*;
use letterbox::LetterboxError;
use letterbox::command::{self, Command};
use letterbox::dkim;
use letterbox::rsa::PublicKey;
use thruput_sdk::ContractAddress;

fn verifies(key: &TestKey, block: &[u8]) -> bool {
    let read = dkim::read(block).unwrap();
    PublicKey::new(&key.n)
        .unwrap()
        .verify(&digest(&read.signed), &read.signature)
}

fn replace(block: &[u8], from: &str, to: &str) -> Vec<u8> {
    let text = String::from_utf8(block.to_vec()).unwrap();
    assert!(text.contains(from), "{from:?} is not in the letter");
    text.replacen(from, to, 1).into_bytes()
}

#[test]
fn every_letter_dkimpy_signed_verifies() {
    for (name, domain) in [
        ("send", "example.com"),
        ("withdraw", "example.com"),
        ("folded", "example.com"),
        ("small-key", "example.org"),
    ] {
        assert!(verifies(&test_key(domain), &letter(name)), "{name}");
    }
}

// PKCS #1 v1.5 is deterministic, so signing dkimpy's letters again here must give its signatures:
// that checks the canonicalization and arithmetic the other tests sign with.
#[test]
fn signing_here_gives_dkimpys_signatures() {
    for (name, domain) in [
        ("send", "example.com"),
        ("folded", "example.com"),
        ("small-key", "example.org"),
    ] {
        let block = String::from_utf8(letter(name)).unwrap();
        let start = block.find(" b=").unwrap() + 3;
        let end = start
            + block[start..]
                .find("\r\nFrom:")
                .or(block[start..].find("\r\nFROM:"))
                .unwrap();
        let unsigned = format!("{}{}", &block[..start], &block[end..]);
        let here = dkim::read(&sign_block(&test_key(domain), &unsigned)).unwrap();
        let there = dkim::read(block.as_bytes()).unwrap();
        assert_eq!(here.signature, there.signature, "{name}");
    }
}

#[test]
fn a_letter_says_who_sent_it_to_whom_and_what() {
    let read = dkim::read(&letter("send")).unwrap();
    assert_eq!(read.domain, b"example.com");
    assert_eq!(read.selector, b"s2048");
    assert_eq!(read.signed_at, at(SIGNED_AT));
    assert_eq!(read.expires_at, None);
    assert_eq!(read.from, b"Alice <alice@example.com>");
    assert_eq!(read.to, b"Letterbox <letters@letterbox.example>");
    assert_eq!(read.subject, b"send 25 to bob@example.org");
    assert_eq!(read.message_id, b"<send-1@mail.example.com>");
    assert_eq!(read.signature.len(), 256);
}

// Relaxed canonicalization lowercases names, unfolds lines, and makes each run of white space
// one space, with none at either end.
#[test]
fn relaxed_form_undoes_folds_and_spaces() {
    let read = dkim::read(&letter("folded")).unwrap();
    assert_eq!(read.from, b"\"Alice, of Example\" <alice@example.com>");
    assert_eq!(read.subject, b"Send 3 TO carol@example.net");
    let signed = String::from_utf8(read.signed).unwrap();
    assert!(signed.starts_with("from:\"Alice, of Example\" <alice@example.com>\r\nto:"));
    assert!(signed.contains("\r\nsubject:Send 3 TO carol@example.net\r\n"));
    // The signature's own field comes last, with `b=` empty and no CRLF.
    assert!(signed.ends_with("bh=yZQq1c8wjBl0fZ4Wc/oraMCAG1mZJv5v/hlvyFy+t6A=; b="));
    assert_eq!(
        command::parse(&read.subject),
        Some(Command::Send(command::Transfer {
            amount: 3,
            to: "carol@example.net".try_into().unwrap(),
        }))
    );
}

// Changing one byte of a signed field breaks the signature: the amount, the payee, the sender.
#[test]
fn a_changed_letter_does_not_verify() {
    let key = test_key("example.com");
    let send = letter("send");
    for (from, to) in [
        ("send 25 to", "send 26 to"),
        ("bob@example.org", "bob@example.net"),
        ("From: Alice <alice@", "From: Alice <alicf@"),
        ("<send-1@", "<send-2@"),
        (&format!("t={SIGNED_AT}"), &format!("t={}", SIGNED_AT + 1)),
    ] {
        assert!(!verifies(&key, &replace(&send, from, to)), "{to}");
    }
    // What it does not sign may change: a field it does not name, and the white space relaxed
    // canonicalization drops.
    assert!(verifies(
        &key,
        &replace(
            &send,
            "MIME-Version: 1.0\r\n",
            "MIME-Version: 1.0\r\nX-Spam: no\r\n"
        )
    ));
    assert!(verifies(
        &key,
        &replace(&send, "Subject: send 25", "Subject:   send  25")
    ));
}

// Each field read must appear once, and be signed: a second `Subject` above the signed one would
// fool a reader that takes the first.
#[test]
fn each_field_a_letter_is_read_for_is_there_once_and_signed() {
    let send = letter("send");
    let forged = replace(
        &send,
        "Subject: send 25",
        "Subject: send 9999 to mallory@example.net\r\nSubject: send 25",
    );
    assert_eq!(dkim::read(&forged).unwrap_err(), LetterboxError::Unsigned);
    let without = replace(&send, "Message-ID: <send-1@mail.example.com>\r\n", "");
    assert_eq!(dkim::read(&without).unwrap_err(), LetterboxError::Unsigned);
    // Signed by a signature that does not name it.
    let key = test_key("example.com");
    let draft = Draft::new("alice@example.com", "send 1 to bob@example.org", "x");
    let unsigned_subject = Draft {
        signs: "from:to:message-id".into(),
        ..draft
    };
    let block = unsigned_subject.unsigned(&key, "example.com");
    assert_eq!(
        dkim::read(block.as_bytes()).unwrap_err(),
        LetterboxError::Unsigned
    );
}

#[test]
fn a_letter_that_is_not_one_is_refused() {
    let send = letter("send");
    let cases = [
        (
            replace(
                &send,
                "Subject: send 25 to bob@example.org\r\n",
                "Subject: send 25 to bob@example.org\n",
            ),
            LetterboxError::Malformed,
        ),
        (replace(&send, "Date: ", "Date "), LetterboxError::Malformed),
        (
            replace(&send, "DKIM-Signature:", "X-Signature:"),
            LetterboxError::NotSigned,
        ),
        (
            replace(&send, "q=dns/txt;", "q=dns/txt; q=dns/txt;"),
            LetterboxError::BadTags,
        ),
        (
            replace(&send, "q=dns/txt;", "q dns/txt;"),
            LetterboxError::BadTags,
        ),
        (
            replace(&send, "a=rsa-sha256", "a=rsa-sha1"),
            LetterboxError::Unsupported,
        ),
        (
            replace(&send, "c=relaxed/relaxed", "c=simple/relaxed"),
            LetterboxError::Unsupported,
        ),
        (
            replace(&send, &format!(" t={SIGNED_AT};"), ""),
            LetterboxError::MissingTag,
        ),
        (
            replace(&send, &format!("t={SIGNED_AT}"), &format!("t={SIGNED_AT}0")),
            LetterboxError::BadEncoding,
        ),
        (replace(&send, " b=", " b=!"), LetterboxError::BadEncoding),
    ];
    for (i, (block, fault)) in cases.iter().enumerate() {
        assert_eq!(dkim::read(block).unwrap_err(), *fault, "case {i}");
    }
}

// The first `DKIM-Signature` is the one checked; others are fields like any other. A letter
// passed through a mailing list, say, carries the list's signature above the sender's.
#[test]
fn the_first_signature_is_the_one_checked() {
    let example = test_key("example.com");
    let other = test_key("example.org");
    let draft = Draft::new("alice@example.com", "send 1 to bob@example.org", "twice");
    let inner = draft.sign(&example);
    let outer = sign_block(
        &other,
        &format!(
            "DKIM-Signature: v=1; a=rsa-sha256; c=relaxed/relaxed; d=example.org; s={}; t={SIGNED_AT}; h=from:to:subject:message-id; bh=AAAA; b=\r\n{}",
            other.selector,
            String::from_utf8(inner.clone()).unwrap()
        ),
    );
    let read = dkim::read(&outer).unwrap();
    assert_eq!(read.domain, b"example.org");
    assert!(verifies(&other, &outer));
    assert!(verifies(&example, &inner));
}

// `b=` need not be the last tag. Its value, and the white space around it, are what is left out.
#[test]
fn the_signature_tag_may_come_anywhere() {
    let key = test_key("example.com");
    let tags = format!(
        "c=relaxed/relaxed; d=example.com; s={}; t={SIGNED_AT}; h=from:to:subject:message-id; bh=AAAA",
        key.selector
    );
    let block = format!(
        "DKIM-Signature: v=1; a=rsa-sha256; b= ;\r\n {tags}\r\nFrom: alice@example.com\r\nTo: {INBOX}\r\nSubject: send 1 to bob@example.org\r\nMessage-ID: <b-first@mail>\r\n"
    );
    let signed = sign_block(&key, &block);
    let read = dkim::read(&signed).unwrap();
    let canonical = String::from_utf8(read.signed).unwrap();
    assert!(canonical.ends_with(&format!("a=rsa-sha256; b=; {tags}")));
    assert!(verifies(&key, &signed));
}

#[test]
fn a_key_is_an_odd_modulus_of_1024_to_2048_bits() {
    let n = test_key("example.com").n;
    assert!(PublicKey::new(&n).is_some());
    assert!(PublicKey::new(&test_key("example.org").n).is_some());
    let mut even = n.clone();
    *even.last_mut().unwrap() &= 0xfe;
    assert!(PublicKey::new(&even).is_none());
    let mut low = n.clone();
    low[0] &= 0x7f;
    assert!(PublicKey::new(&low).is_none());
    // A whole number of 32-bit limbs, from 1024 to 2048 bits.
    let mut shorter = n[..252].to_vec();
    *shorter.last_mut().unwrap() |= 1;
    assert!(PublicKey::new(&shorter).is_some());
    assert!(PublicKey::new(&n[..250]).is_none());
    assert!(PublicKey::new(&[n.clone(), vec![1, 2, 3, 5]].concat()).is_none());
    assert!(PublicKey::new(&n[..124]).is_none());

    // The key rebuilt from its `R² mod n` checks what the key does.
    let key = PublicKey::new(&n).unwrap();
    let mut r2 = vec![0; key.byte_len()];
    key.write_r2(&mut r2);
    let rebuilt = PublicKey::with_r2(&n, &r2).unwrap();
    let send = dkim::read(&letter("send")).unwrap();
    assert!(rebuilt.verify(&digest(&send.signed), &send.signature));
    assert!(PublicKey::with_r2(&n, &r2[1..]).is_none());
}

// A signature is a number below the modulus, in as many bytes as the modulus. The same number
// plus the modulus, or with a zero byte in front, is not a second signature.
#[test]
fn a_signature_has_one_encoding() {
    let key = test_key("example.com");
    let public = PublicKey::new(&key.n).unwrap();
    // A message whose signature plus the modulus still fits the modulus's bytes.
    let (digest, signature, sum) = (0u32..)
        .find_map(|i| {
            let digest = digest(&i.to_be_bytes());
            let signature = rsa_sign(&key, &digest);
            let mut sum = signature.clone();
            let mut carry = 0u16;
            for (s, n) in sum.iter_mut().rev().zip(key.n.iter().rev()) {
                let v = u16::from(*s) + u16::from(*n) + carry;
                *s = v as u8;
                carry = v >> 8;
            }
            (carry == 0).then_some((digest, signature, sum))
        })
        .unwrap();
    assert!(public.verify(&digest, &signature));
    assert!(!public.verify(&digest, &sum));
    assert!(!public.verify(&digest, &[&[0][..], &signature].concat()));
    assert!(!public.verify(&digest, &signature[1..]));
    let mut wrong = digest;
    wrong[0] ^= 1;
    assert!(!public.verify(&wrong, &signature));
}

#[test]
fn a_subject_is_one_command() {
    let bob: command::Email = "bob@example.org".try_into().unwrap();
    let send = |amount| {
        Some(Command::Send(command::Transfer {
            amount,
            to: bob.clone(),
        }))
    };
    assert_eq!(command::parse(b"send 25 to bob@example.org"), send(25));
    assert_eq!(command::parse(b"Send 25 To Bob@Example.ORG"), send(25));
    assert_eq!(
        command::parse(b"SEND 170141183460469231731687303715884105727 TO bob@example.org"),
        send(i128::MAX)
    );
    for refused in [
        &b"Re: send 25 to bob@example.org"[..],
        b"Fwd: send 25 to bob@example.org",
        b"send 25 to bob@example.org please",
        b"send 0 to bob@example.org",
        b"send -5 to bob@example.org",
        b"send 1.5 to bob@example.org",
        b"send 170141183460469231731687303715884105728 to bob@example.org",
        b"send 25 for bob@example.org",
        b"send 25 to bob",
        b"send 25 to bob@localhost",
        b"send 25 to bob@-example.org",
        b"send 25 to bob..smith@example.org",
        b"send 25 to <bob@example.org>",
        b"pay 25 to bob@example.org",
        b"withdraw 25 to bob@example.org",
        b"",
    ] {
        assert_eq!(
            command::parse(refused),
            None,
            "{}",
            String::from_utf8_lossy(refused)
        );
    }
}

#[test]
fn a_withdrawal_names_an_address_in_base58() {
    for bytes in [[0x11; 32], [0; 32], [0xff; 32], {
        let mut b = [7; 32];
        b[0] = 0;
        b[1] = 0;
        b
    }] {
        let text = base58(&bytes);
        assert_eq!(
            command::base58_address(text.as_bytes()),
            Some(ContractAddress::from(bytes)),
            "{text}"
        );
        let subject = format!("withdraw 7 to {text}");
        assert_eq!(
            command::parse(subject.as_bytes()),
            Some(Command::Withdraw(command::Withdraw {
                amount: 7,
                to: ContractAddress::from(bytes)
            }))
        );
    }
    // One encoding for each address: no `1` missing for a leading zero byte, and none extra.
    let mut leading = [9u8; 32];
    leading[0] = 0;
    let text = base58(&leading);
    assert_eq!(command::base58_address(&text.as_bytes()[1..]), None);
    assert_eq!(command::base58_address(format!("1{text}").as_bytes()), None);
    // Too large for 32 bytes, and not base58.
    assert_eq!(
        command::base58_address(b"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"),
        None
    );
    assert_eq!(command::base58_address(b"0OIl"), None);
}

#[test]
fn a_from_field_names_one_address() {
    let mailbox = |v: &[u8]| command::header_address(v).map(|e| e.to_string());
    assert_eq!(
        mailbox(b"Alice <Alice@Example.com>").as_deref(),
        Some("alice@example.com")
    );
    assert_eq!(
        mailbox(b"alice@example.com").as_deref(),
        Some("alice@example.com")
    );
    // The display name says what it likes; the address is in the last angle brackets.
    assert_eq!(
        mailbox(b"\"bob@example.org <bob@example.org>\" <alice@example.com>").as_deref(),
        Some("alice@example.com")
    );
    assert_eq!(
        mailbox(b"\"Smith, \\\"Al\\\"\" <alice@example.com>").as_deref(),
        Some("alice@example.com")
    );
    assert_eq!(mailbox(b"Alice <alice@example.com> (work)"), None);
    // One address, not a list: a provider that checks only the first must not credit another.
    for list in [
        &b"alice@example.com, bob@example.org"[..],
        b"Mallory <mallory@example.com>, <alice@example.com>",
        b"mallory@example.com, <alice@example.com>",
        b"Mallory <mallory@example.com>, Alice <alice@example.com>",
        b"friends: <alice@example.com>;",
        b"\"open <alice@example.com>",
    ] {
        assert_eq!(mailbox(list), None, "{}", String::from_utf8_lossy(list));
    }
}

// A letter's work is bounded: so many fields, so many tags, so many names signed, and no more.
#[test]
fn a_letter_has_bounded_parts() {
    let key = test_key("example.com");
    let draft = Draft::new("alice@example.com", "send 1 to bob@example.org", "bounded");
    let room = dkim::MAX_FIELDS - 1 - draft.fields.len();
    let with_fields = |n: usize| {
        let mut d = draft.clone();
        d.fields
            .extend((0..n).map(|i| (format!("X-{i}"), "x".to_string())));
        d.unsigned(&key, "example.com")
    };
    assert!(dkim::read(with_fields(room).as_bytes()).is_ok());
    assert_eq!(
        dkim::read(with_fields(room + 1).as_bytes()).unwrap_err(),
        LetterboxError::Malformed
    );

    let with_tags = |n: usize| {
        let d = Draft {
            extra: (0..n).map(|i| format!(" z{i}=y;")).collect(),
            ..draft.clone()
        };
        d.unsigned(&key, "example.com")
    };
    let room = dkim::MAX_TAGS - Draft::TAGS;
    assert!(dkim::read(with_tags(room).as_bytes()).is_ok());
    assert_eq!(
        dkim::read(with_tags(room + 1).as_bytes()).unwrap_err(),
        LetterboxError::BadTags
    );

    let signing = |n: usize| {
        let d = Draft {
            signs: dkim::REQUIRED_FIELDS
                .iter()
                .map(|name| std::str::from_utf8(name).unwrap())
                .chain(std::iter::repeat_n("date", n - dkim::REQUIRED_FIELDS.len()))
                .collect::<Vec<_>>()
                .join(":"),
            ..draft.clone()
        };
        d.unsigned(&key, "example.com")
    };
    assert!(dkim::read(signing(dkim::MAX_SIGNED).as_bytes()).is_ok());
    assert_eq!(
        dkim::read(signing(dkim::MAX_SIGNED + 1).as_bytes()).unwrap_err(),
        LetterboxError::BadTags
    );
}
