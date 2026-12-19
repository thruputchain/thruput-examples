//! Evaluate the beacon's delay function for a seed, off the chain, as a prover does.
//!
//! ```sh
//! cargo run -p beacon --release --example evaluate -- <seed, 64 hex digits> <squarings>
//! ```
//!
//! Read a sealed round's seed with `BeaconClient::seed`, and its squarings from the beacon's
//! terms. This prints the output `y` and its proof `π`, 256 big-endian bytes each in hex: an
//! `Evaluation` for `BeaconClient::finalize`. Then it prints the round's randomness, and how long
//! the squarings took.

use beacon::vdf;
use std::time::Instant;
use thruput_sdk::crypto::SHA256Hash;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: evaluate <seed, 64 hex digits> <squarings>";
    let (seed, squarings) = match &args[1..] {
        [seed, squarings] => (
            parse_seed(seed).expect(usage),
            squarings.parse().expect(usage),
        ),
        _ => panic!("{usage}"),
    };

    let started = Instant::now();
    let (y, pi) = vdf::prove(&seed, squarings);
    let elapsed = started.elapsed();
    assert!(vdf::verify(&vdf::challenge(&seed), squarings, &y, &pi));

    println!("y:          {}", hex(&vdf::to_bytes(&y)));
    println!("pi:         {}", hex(&vdf::to_bytes(&pi)));
    println!("randomness: {}", hex(&*vdf::output(&y)));
    println!("{squarings} squarings, and the proof, in {elapsed:.2?}");
}

fn parse_seed(text: &str) -> Option<SHA256Hash> {
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()?;
    Some(SHA256Hash::from(<[u8; 32]>::try_from(bytes).ok()?))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
