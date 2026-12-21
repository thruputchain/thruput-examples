//! The P-256 arithmetic, against signatures made elsewhere.
//!
//! The RFC 6979 signatures are the standard's own test vectors. The others were made with
//! Python's `cryptography` package (OpenSSL), each with a fresh key, so the verifier here is
//! checked against an independent signer, not against itself.

use hex_literal::hex;
use passkey::p256::*;

struct Vector {
    x: [u8; 32],
    y: [u8; 32],
    digest: [u8; 32],
    r: [u8; 32],
    s: [u8; 32],
}

impl Vector {
    fn key(&self) -> Affine {
        decode_point(&self.x, &self.y).expect("a point on the curve")
    }

    fn verifies(&self) -> bool {
        verify(&self.key(), &self.digest, &self.r, &self.s)
    }
}

// RFC 6979, appendix A.2.5: the P-256 key, with SHA-256.
const RFC_X: [u8; 32] = hex!("60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6");
const RFC_Y: [u8; 32] = hex!("7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299");

const RFC: [Vector; 2] = [
    // "sample"
    Vector {
        x: RFC_X,
        y: RFC_Y,
        digest: hex!("af2bdbe1aa9b6ec1e2ade1d694f41fc71a831d0268e9891562113d8a62add1bf"),
        r: hex!("efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716"),
        s: hex!("f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"),
    },
    // "test"
    Vector {
        x: RFC_X,
        y: RFC_Y,
        digest: hex!("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"),
        r: hex!("f1abb023518351cd71d881567b1ea663ed3efcf6c5132b354f28d3b0b7d38367"),
        s: hex!("019f4113742a2b14bd25926b49c649155f267e60d3814b4c0cc84250e46f0083"),
    },
];

// Made with Python's `cryptography`, signing each digest as given. The last two digests are the
// extremes: all ones, which is above n and so is reduced, and one.
const OPENSSL: [Vector; 7] = [
    Vector {
        x: hex!("0c178df61ae16cf2c696f056d80cc9c281fa1a7d3bb42ce60e289a81e8a1cf9c"),
        y: hex!("42be86cc8b0875bbf79cfbd5057b1b7ff9a01ee13bd1948608897b47ed7596c4"),
        digest: hex!("1f2d7327ff601bc5074ce2b682be9f18b50dcd18d179d43c15ebaed665a9b9bd"),
        r: hex!("c78e27555fc9898048fc28627c6c0fb2d3be416d12891030bd2fddc11cd23b2f"),
        s: hex!("25e03959e9540de0d377c420c641884b2f19ff47f9737755320387c2257d6270"),
    },
    Vector {
        x: hex!("ecdcb789737430ba7f638c1afdcfae9310f6d6b7d9cdfca0fa5d8268c51f0d12"),
        y: hex!("48b502ac8ad032cac02419140130d870eaa6f34f82a14c9a93b8437098039796"),
        digest: hex!("94689fd2329c7237a30c691b0a258b631b50bfa22518c266358f77b2487f1db6"),
        r: hex!("88000f653c7d2054fc024252ba0196c9b7f9f8c0ce7a4b74645aadbbacaeb9e9"),
        s: hex!("11bc2b4db3dc4e62ee7885a214719a3e6c83289decb5788920372f4a391208c9"),
    },
    Vector {
        x: hex!("c254f71fde043ffbd97490971ff69e827eafb0226efaadfaeaf3c253cf036cdd"),
        y: hex!("ccd14be09aa4a3181c5b495bc813fb9442c65c7bcb4b8fd36e76871bab41eb47"),
        digest: hex!("e63e0d14f0804a9beffb027d0aedee3649a4cc6f9b251d4b125f5ae31a53bd3d"),
        r: hex!("8e129a00419ec8f24f97da2a90e880a210bcdeb7688b26b88dfe250b0a5d22b1"),
        s: hex!("68968bafb7aa0ac297cf6b9ad74ce4a7c1bd095744023be2bb3b0872047749eb"),
    },
    Vector {
        x: hex!("9456bb9a14b018734af0aa8b7cebf725cce069c1de85bbd9a10b012ea3b10e40"),
        y: hex!("80543ff3608af624527e0f631485a0b460bfaad3624ebe9a64bcc68e85bcff02"),
        digest: hex!("65789e15f2ed86f844e50083e07d334a07a70530a7a45fd16ab5b52fcdb62b26"),
        r: hex!("c4aa7e34ab025691b59efd7437093badc737a6f7fa4bbc51c1363216629ae910"),
        s: hex!("739af735a6dfcfd9b6ebdef3b97a1ab85b14bf50d9fe0a6cfcba83d2b39a28f6"),
    },
    Vector {
        x: hex!("5bb561e2f12b6b1f20441aed760fab9ffe2674b048ce6ca956a331f6bc4bb5cd"),
        y: hex!("12bba64d6859624b58f4b04b18f358ade8c1ab4fb6929188e3d6339b2dff9b97"),
        digest: hex!("f241e0b06ad79fb8b92e1e1e4a838821f8c8edfa18f5e7196c50369ba5485903"),
        r: hex!("0a67cc55584dd880baa8f077d8da5cda890b77eb4719443eea3dc724db1ceecd"),
        s: hex!("33cc744659dd7dc4b41c335271bfcf05099acfffcc3f687dd38e59286ba99f65"),
    },
    Vector {
        x: hex!("cd73d1730a4986661b3c23a6f8df9b465102ddf2ac3a05de63a0143874579943"),
        y: hex!("a52f155a22a643504cdb3debdc21edb938666a271bca20ea81c413d2517aabd4"),
        digest: hex!("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
        r: hex!("154228b9a4f230e7463561ba259211dc27784ddb0f419fb7ade70b9f9dc083c8"),
        s: hex!("ce22578322e91e3d8abbeb125a52e00daaa7e05e1339965af10954d63b824811"),
    },
    Vector {
        x: hex!("6dc2b5aa2a8b84b3a937aa14767c2c310c44f9a5fdb7a404c4fb6693a0bd2351"),
        y: hex!("891cf2c2818328c8b466aa10f4035d1c804bac08d0e3cbd8697a7fff538e3f8d"),
        digest: hex!("0000000000000000000000000000000000000000000000000000000000000001"),
        r: hex!("9c091cde63d17288e68c38609a069adb08367fed4ef22059758c3398ac61db76"),
        s: hex!("c9fdff7e25e46f47ea3aa17d0908f7511a9e126bb430f7985cc17df5ed26ac72"),
    },
];

#[test]
fn the_standards_signatures_verify() {
    for vector in &RFC {
        assert!(vector.verifies());
    }
}

#[test]
fn openssls_signatures_verify() {
    for vector in &OPENSSL {
        assert!(vector.verifies());
    }
}

// Changing any one bit of the digest or of the signature breaks it.
#[test]
fn a_changed_bit_breaks_a_signature() {
    let vector = &RFC[0];
    let key = vector.key();
    for byte in [0, 13, 31] {
        for bit in [0, 7] {
            let flip = |mut bytes: [u8; 32]| {
                bytes[byte] ^= 1 << bit;
                bytes
            };
            assert!(!verify(&key, &flip(vector.digest), &vector.r, &vector.s));
            assert!(!verify(&key, &vector.digest, &flip(vector.r), &vector.s));
            assert!(!verify(&key, &vector.digest, &vector.r, &flip(vector.s)));
        }
    }
}

// A signature from one key says nothing under another.
#[test]
fn a_signature_is_one_keys() {
    let other = OPENSSL[0].key();
    for vector in &RFC {
        assert!(!verify(&other, &vector.digest, &vector.r, &vector.s));
    }
}

// `r` and `s` must be in 1..n: zero has no inverse, and a value at or above n would be a second
// spelling of a smaller one.
#[test]
fn r_and_s_must_be_in_range() {
    let vector = &RFC[0];
    let key = vector.key();
    let zero = [0; 32];
    let n = bytes(&N.modulus);
    assert!(!verify(&key, &vector.digest, &zero, &vector.s));
    assert!(!verify(&key, &vector.digest, &vector.r, &zero));
    assert!(!verify(&key, &vector.digest, &n, &vector.s));
    assert!(!verify(&key, &vector.digest, &vector.r, &n));
    assert!(!verify(&key, &vector.digest, &[0xff; 32], &vector.s));
}

#[test]
fn a_key_must_be_on_the_curve() {
    assert!(decode_point(&bytes(&GX), &bytes(&GY)).is_some());

    let mut y = RFC_Y;
    y[31] ^= 1;
    assert!(decode_point(&RFC_X, &y).is_none());
    assert!(decode_point(&[0; 32], &[0; 32]).is_none());

    // A coordinate at or above p is refused, even one that reduces to a point.
    let p = bytes(&P.modulus);
    assert!(decode_point(&p, &RFC_Y).is_none());
}

// The generator has order n: (n - 1)·G is -G, and n·G is the point at infinity.
#[test]
fn the_generator_has_order_n() {
    let g = generator();
    let zero = [0; 8];
    let mut n_minus_one = N.modulus;
    n_minus_one[0] -= 1;

    let minus_g = double_mul(&n_minus_one, &zero, &g).to_affine().unwrap();
    assert_eq!(minus_g.x, g.x);
    assert_eq!(P.add(&minus_g.y, &g.y), [0; 8]);

    assert!(double_mul(&N.modulus, &zero, &g).is_infinity());
}

// Doubling, and adding a point to itself or to its negation, agree.
#[test]
fn adding_handles_equal_and_opposite_points() {
    let g = generator();
    let g_jacobian = Jacobian::from_affine(&g);
    let doubled = g_jacobian.double().to_affine().unwrap();
    assert_eq!(g_jacobian.add_affine(&g).to_affine().unwrap(), doubled);

    let minus_g = Affine {
        x: g.x,
        y: P.sub(&[0; 8], &g.y),
    };
    assert!(g_jacobian.add_affine(&minus_g).is_infinity());

    // 2G + G, by Shamir's trick and by hand.
    let three = [3, 0, 0, 0, 0, 0, 0, 0];
    let by_hand = Jacobian::from_affine(&doubled).add_affine(&g).to_affine();
    assert_eq!(double_mul(&three, &[0; 8], &g).to_affine(), by_hand);
}

// Montgomery arithmetic: a number times its inverse is one, in both moduli.
#[test]
fn inverses_invert() {
    for modulus in [&P, &N] {
        for value in [[1, 0, 0, 0, 0, 0, 0, 0], [2, 0, 0, 0, 0, 0, 0, 0], GX, GY] {
            let kept = modulus.to_montgomery(&value);
            let product = modulus.mul(&kept, &modulus.invert(&kept));
            assert_eq!(product, modulus.one());
            assert_eq!(modulus.from_montgomery(&kept), value);
        }
    }
}
