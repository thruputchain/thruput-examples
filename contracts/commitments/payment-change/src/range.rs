// Fixed n=64, m=1 specialization of dalek Bulletproofs 5.0.0 range_proof/mod.rs
// and inner_product_proof.rs. See LICENSE-bulletproofs. Check the polynomial
// and inner-product equations independently so validators need no batching RNG.
use super::{Point, VALUE_BASE, WireProof};
use curve25519_dalek::{constants::RISTRETTO_BASEPOINT_COMPRESSED, scalar::Scalar};
use merlin::Transcript;
use thruput_sdk::*;

const G: &[u8; 2048] = include_bytes!(concat!(env!("OUT_DIR"), "/G.bin"));
const H: &[u8; 2048] = include_bytes!(concat!(env!("OUT_DIR"), "/H.bin"));
const BLIND: Point = RISTRETTO_BASEPOINT_COMPRESSED.to_bytes();

pub(super) struct Equation<const N: usize> {
    terms: [[u8; 64]; N],
    used: usize,
}

impl<const N: usize> Equation<N> {
    pub fn new() -> Self {
        Self {
            terms: [[0; 64]; N],
            used: 0,
        }
    }
    pub fn add(&mut self, s: Scalar, p: &Point) {
        let term = &mut self.terms[self.used];
        term[..32].copy_from_slice(s.as_bytes());
        term[32..].copy_from_slice(p);
        self.used += 1;
    }
    pub fn holds(&self) -> bool {
        assert_eq!(self.used, N);
        match crypto::ristretto255_msm(self.terms.as_flattened()) {
            Err(e) if e.is_invalid_input() => false,
            r => {
                r.or_syscall_throw(sys::SyscallNo::kRistretto255Msm)
                    .into_inner()
                    == [0; 32]
            }
        }
    }
}
fn challenge(t: &mut Transcript, label: &'static [u8]) -> Scalar {
    let mut wide = [0; 64];
    t.challenge_bytes(label, &mut wide);
    Scalar::from_bytes_mod_order_wide(&wide)
}
fn append_point(t: &mut Transcript, label: &'static [u8], point: &Point) -> Option<()> {
    if *point == [0; 32] {
        return None;
    }
    t.append_message(label, point);
    Some(())
}
fn scalar(p: &Point) -> Option<Scalar> {
    Scalar::from_canonical_bytes(*p).into()
}

#[inline(never)]
pub(super) fn verify(mut t: Transcript, output: &Point, p: &WireProof) -> Option<()> {
    t.append_message(b"dom-sep", b"rangeproof v1");
    t.append_u64(b"n", 64);
    t.append_u64(b"m", 1);
    t.append_message(b"V", output);
    append_point(&mut t, b"A", &p[0])?;
    append_point(&mut t, b"S", &p[1])?;
    let y = challenge(&mut t, b"y");
    let z = challenge(&mut t, b"z");
    append_point(&mut t, b"T_1", &p[2])?;
    append_point(&mut t, b"T_2", &p[3])?;
    let x = challenge(&mut t, b"x");
    let tx = scalar(&p[4])?;
    let tx_blind = scalar(&p[5])?;
    let e_blind = scalar(&p[6])?;
    t.append_message(b"t_x", &p[4]);
    t.append_message(b"t_x_blinding", &p[5]);
    t.append_message(b"e_blinding", &p[6]);
    let w = challenge(&mut t, b"w");
    t.append_message(b"dom-sep", b"ipp v1");
    t.append_u64(b"n", 64);
    let mut u = [Scalar::ZERO; 6];
    for (i, value) in u.iter_mut().enumerate() {
        append_point(&mut t, b"L", &p[7 + 2 * i])?;
        append_point(&mut t, b"R", &p[8 + 2 * i])?;
        *value = challenge(&mut t, b"u");
    }
    let a = scalar(&p[19])?;
    let b = scalar(&p[20])?;

    // sum(y^i, i=0..63) = product(1+y^(2^j), j=0..5).
    let mut sum_y = Scalar::ONE;
    let mut power = y;
    for _ in 0..6 {
        sum_y *= Scalar::ONE + power;
        power *= power;
    }
    let zz = z * z;
    let delta = (z - zz) * sum_y - zz * z * Scalar::from(u64::MAX);
    let mut poly = Equation::<5>::new();
    poly.add(x, &p[2]);
    poly.add(x * x, &p[3]);
    poly.add(-tx_blind, &BLIND);
    poly.add(delta - tx, &VALUE_BASE);
    poly.add(zz, output);
    if !poly.holds() {
        return None;
    }

    // Batch-invert the six nonzero inner-product challenges with one inversion.
    let mut prefix = [Scalar::ONE; 6];
    let mut product = Scalar::ONE;
    for i in 0..6 {
        prefix[i] = product;
        product *= u[i];
    }
    if product == Scalar::ZERO || y == Scalar::ZERO {
        return None;
    }
    let mut inverse = product.invert();
    let mut weights = [Scalar::ZERO; 64];
    weights[0] = inverse;
    let mut ip = Equation::<144>::new();
    ip.add(Scalar::ONE, &p[0]);
    ip.add(x, &p[1]);
    for i in (0..6).rev() {
        let u_inv = inverse * prefix[i];
        inverse *= u[i];
        let sq = u[i] * u[i];
        ip.add(sq, &p[7 + 2 * i]);
        ip.add(u_inv * u_inv, &p[8 + 2 * i]);
        let width = 1 << (5 - i);
        for j in 0..width {
            weights[width + j] = weights[j] * sq;
        }
    }
    ip.add(-e_blind, &BLIND);
    ip.add(w * (tx - a * b), &VALUE_BASE);
    let y_inv = y.invert();
    let mut y_power = Scalar::ONE;
    let mut two = Scalar::ONE;
    for i in 0..64 {
        ip.add(
            -z - a * weights[i],
            G[32 * i..32 * i + 32].try_into().unwrap(),
        );
        ip.add(
            z + y_power * (zz * two - b * weights[63 - i]),
            H[32 * i..32 * i + 32].try_into().unwrap(),
        );
        y_power *= y_inv;
        two += two;
    }
    if !ip.holds() {
        return None;
    }
    Some(())
}
