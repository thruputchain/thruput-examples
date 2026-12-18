//! A member's side of the draw: what a wallet does off chain. Keys, posts and letters are made
//! here with the same Ristretto255 library the runtime uses, and SHA-256 from a library rather
//! than the syscall.

mod draw;

pub use draw::*;

use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT;
use curve25519_dalek::ristretto::CompressedRistretto;
use curve25519_dalek::scalar::Scalar;
use dcnet::Peer;
use secret_santa::{Bytes32, Keys, Letters, Point, Scalars, Sealed, commitment, session};
use sha2::{Digest, Sha256};
use thruput_sdk::{ContractAddress, Named};

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).unwrap();
    bytes
}

fn random_scalar() -> Scalar {
    Scalar::from_bytes_mod_order_wide(&random_bytes())
}

// A letter's body: the wish, padded with zeros, then a Schnorr signature by the sender's
// pseudonym: its nonce point, then its response.
const WISH_BYTES: usize = 64;
const NONCE_AT: usize = WISH_BYTES;
const RESPONSE_AT: usize = NONCE_AT + 32;
const BODY_BYTES: usize = RESPONSE_AT + 32;

fn public_key(secret: &Scalar) -> Point {
    (secret * RISTRETTO_BASEPOINT_POINT).compress().to_bytes()
}

// The Diffie–Hellman secret of `secret` and `point`; `None` if `point` is not a point.
fn shared_secret(secret: &Scalar, point: &Point) -> Option<[u8; 32]> {
    let point = CompressedRistretto(*point).decompress()?;
    Some((secret * point).compress().to_bytes())
}

// A Ristretto255 key whose public encoding is also a scalar's (below the group order, as about
// one encoding in five is), so that it can be broadcast as a DC-net message.
fn pseudonym() -> (Scalar, Point) {
    loop {
        let secret = random_scalar();
        let point = public_key(&secret);
        if Option::<Scalar>::from(Scalar::from_canonical_bytes(point)).is_some() {
            return (secret, point);
        }
    }
}

/// One member, and the secrets of their current run.
pub struct Member {
    pub account: ContractAddress,
    exchange_secret: Scalar,
    pseudonym_secret: Scalar,
    pub pseudonym: Point,
    salt: Bytes32,
}

impl Member {
    pub fn new(name: &str) -> Self {
        let (pseudonym_secret, pseudonym) = pseudonym();
        Self {
            account: ContractAddress::named(name),
            exchange_secret: random_scalar(),
            pseudonym_secret,
            pseudonym,
            salt: random_bytes(),
        }
    }

    /// Fresh secrets for a new run: a revealed run's are public.
    pub fn renew(&mut self) {
        let (pseudonym_secret, pseudonym) = pseudonym();
        self.exchange_secret = random_scalar();
        self.pseudonym_secret = pseudonym_secret;
        self.pseudonym = pseudonym;
        self.salt = random_bytes();
    }

    /// Use `other`'s pseudonym, as two colluders might, to jam a run with posts that are each
    /// well formed.
    pub fn copy_pseudonym_of(&mut self, other: &Member) {
        self.pseudonym_secret = other.pseudonym_secret;
        self.pseudonym = other.pseudonym;
    }

    pub fn keys(&self, draw: &ContractAddress, run: u32) -> Keys {
        Keys {
            exchange: public_key(&self.exchange_secret),
            commitment: commitment(
                &sha256,
                draw,
                run,
                &self.account,
                &self.pseudonym,
                &self.salt,
            ),
        }
    }

    /// The masked powers of this member's pseudonym, for the run's `members`, as the member at
    /// `seat` (which the contract's `seat_of` gives: another member may have posted the same
    /// exchange key, so the key does not identify the seat).
    pub fn post(
        &self,
        draw: &ContractAddress,
        run: u32,
        seat: u32,
        members: &[secret_santa::Member],
    ) -> Scalars {
        let mine = members.iter().any(|member| {
            member.seat == seat && member.exchange == public_key(&self.exchange_secret)
        });
        assert!(mine, "this member's key is at their seat");
        let peers: Vec<Peer> = members
            .iter()
            .filter(|member| member.seat != seat)
            .map(|member| Peer {
                // `post_keys` refuses an exchange key that is not a point.
                shared: shared_secret(&self.exchange_secret, &member.exchange).expect("a point"),
                // Of each pair, the member with the lower seat adds; the contract checks the same.
                adds: seat < member.seat,
            })
            .collect();
        let message = Scalar::from_canonical_bytes(self.pseudonym).unwrap();
        let values = dcnet::contribution(
            &sha256,
            &session(&sha256, draw, run),
            message,
            members.len(),
            &peers,
        );
        let values: Vec<Bytes32> = values.iter().map(Scalar::to_bytes).collect();
        Scalars::try_from(values).unwrap()
    }

    /// `reveal`'s arguments: the exchange secret, the pseudonym, and the salt.
    pub fn reveal(&self) -> (Bytes32, Point, Bytes32) {
        (self.exchange_secret.to_bytes(), self.pseudonym, self.salt)
    }

    /// Whether this member's pseudonym is on a decoded circle: what a wallet checks before it
    /// accepts the circle.
    pub fn accepts(&self, circle: &[Point]) -> bool {
        circle.contains(&self.pseudonym)
    }

    /// Where this member's pseudonym stands on the circle.
    pub fn place(&self, circle: &[Point]) -> usize {
        circle
            .iter()
            .position(|pseudonym| *pseudonym == self.pseudonym)
            .expect("on the circle")
    }

    /// A letter to every place on the circle: the real one, carrying `wish`, to this member's
    /// Santa, the place before theirs; decoys, the same size, to the rest.
    pub fn letters(&self, draw: &ContractAddress, circle: &[Point], wish: &str) -> Letters {
        let santa_place = (self.place(circle) + circle.len() - 1) % circle.len();
        let letters: Vec<Sealed> = (0..circle.len())
            .map(|place| {
                let body = if place == santa_place {
                    self.letter_body(draw, place as u32, wish)
                } else {
                    random_bytes()
                };
                seal(&circle[place], body)
            })
            .collect();
        Letters::try_from(letters).unwrap()
    }

    // A wish, and a Schnorr signature by this member's pseudonym, binding it to the draw, the
    // sender's account, and the Santa's place. Only the holder of the place after the Santa's
    // can make one, so a Santa can tell the real letter from a forged one.
    fn letter_body(
        &self,
        draw: &ContractAddress,
        santa_place: u32,
        wish: &str,
    ) -> [u8; BODY_BYTES] {
        assert!(
            wish.len() <= WISH_BYTES,
            "a wish fits in {WISH_BYTES} bytes"
        );
        let mut body = [0u8; BODY_BYTES];
        body[..wish.len()].copy_from_slice(wish.as_bytes());
        let nonce = random_scalar();
        let nonce_point = public_key(&nonce);
        let c = challenge(
            draw,
            &self.account,
            santa_place,
            &nonce_point,
            &self.pseudonym,
        );
        body[NONCE_AT..RESPONSE_AT].copy_from_slice(&nonce_point);
        body[RESPONSE_AT..].copy_from_slice(&(nonce + c * self.pseudonym_secret).to_bytes());
        body
    }

    /// Open the letters to this member's place. Returns the senders whose letters were real: one,
    /// if everyone played fair, and that sender is whom this member gives to.
    pub fn open(
        &self,
        draw: &ContractAddress,
        circle: &[Point],
        letters: &[(ContractAddress, u32, Sealed)],
    ) -> Vec<(ContractAddress, String)> {
        let place = self.place(circle);
        let next = circle[(place + 1) % circle.len()];
        letters
            .iter()
            .filter(|(_, to, _)| *to as usize == place)
            .filter_map(|(from, _, sealed)| {
                // A letter from a dishonest member may not even be a ciphertext: skip it.
                let body = unseal(&self.pseudonym_secret, sealed)?;
                let nonce_point: Point = body[NONCE_AT..RESPONSE_AT].try_into().unwrap();
                let response = Option::<Scalar>::from(Scalar::from_canonical_bytes(
                    body[RESPONSE_AT..].try_into().unwrap(),
                ))?;
                let nonce = CompressedRistretto(nonce_point).decompress()?;
                let signer = CompressedRistretto(next).decompress()?;
                let c = challenge(draw, from, place as u32, &nonce_point, &next);
                (response * RISTRETTO_BASEPOINT_POINT == nonce + c * signer).then(|| {
                    let wish = String::from_utf8_lossy(&body[..WISH_BYTES]);
                    (*from, wish.trim_end_matches('\0').to_string())
                })
            })
            .collect()
    }
}

fn challenge(
    draw: &ContractAddress,
    sender: &ContractAddress,
    santa_place: u32,
    nonce_point: &Point,
    signer: &Point,
) -> Scalar {
    let mut place = [0u8; 32];
    place[..4].copy_from_slice(&santa_place.to_le_bytes());
    let statement = [
        *b"thruput.example.santa.letter.v1\0",
        draw.into_inner(),
        sender.into_inner(),
        place,
        *nonce_point,
        *signer,
    ]
    .concat();
    let mut wide = [0u8; 64];
    wide[..32].copy_from_slice(&sha256(&[&statement[..], &[0]].concat()));
    wide[32..].copy_from_slice(&sha256(&[&statement[..], &[1]].concat()));
    Scalar::from_bytes_mod_order_wide(&wide)
}

fn keystream(shared: &[u8; 32]) -> [u8; BODY_BYTES] {
    let mut stream = [0u8; BODY_BYTES];
    for (block, out) in stream.as_chunks_mut::<32>().0.iter_mut().enumerate() {
        out.copy_from_slice(&sha256(&[&shared[..], &[block as u8]].concat()));
    }
    stream
}

// Encrypt `body` to `recipient`: a one-time key, and the body XORed with a keystream from the
// Diffie–Hellman secret. Without the recipient's key, the body looks random, real or decoy.
fn seal(recipient: &Point, body: [u8; BODY_BYTES]) -> Sealed {
    let ephemeral = random_scalar();
    // `decode` refuses a circle with anything but points on it.
    let stream = keystream(&shared_secret(&ephemeral, recipient).expect("a point"));
    Sealed {
        ephemeral: public_key(&ephemeral),
        body: core::array::from_fn(|i| body[i] ^ stream[i]),
    }
}

fn unseal(secret: &Scalar, sealed: &Sealed) -> Option<[u8; BODY_BYTES]> {
    let stream = keystream(&shared_secret(secret, &sealed.ephemeral)?);
    Some(core::array::from_fn(|i| sealed.body[i] ^ stream[i]))
}
