// Derive Dalek's single-party Bulletproof vector generators on the build host.
use curve25519_dalek::{
    constants::RISTRETTO_BASEPOINT_POINT, ristretto::RistrettoPoint, scalar::Scalar,
};
use sha2::{Digest, Sha512};
use sha3::{
    Shake256,
    digest::{ExtendableOutput, Update, XofReader},
};
use std::{env, fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for label in *b"GH" {
        let mut hash = Shake256::default();
        hash.update(b"GeneratorsChain");
        hash.update(&[label, 0, 0, 0, 0]);
        let mut stream = hash.finalize_xof();
        let mut points = Vec::new();
        for _ in 0..64 {
            let mut uniform = [0; 64];
            stream.read(&mut uniform);
            points.extend(
                RistrettoPoint::from_uniform_bytes(&uniform)
                    .compress()
                    .to_bytes(),
            );
        }
        fs::write(out.join(format!("{}.bin", char::from(label))), points).unwrap();
    }
    let value = RistrettoPoint::from_uniform_bytes(
        &Sha512::digest(b"thruput.example.merge.value-generator.v1").into(),
    );
    let input = Scalar::from(7u64) * value + Scalar::from(28u64) * RISTRETTO_BASEPOINT_POINT;
    fs::write(out.join("value.bin"), value.compress().as_bytes()).unwrap();
    fs::write(out.join("input.bin"), input.compress().as_bytes()).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
