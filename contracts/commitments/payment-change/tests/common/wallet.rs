// Off-chain wallet. The two openings stay outside the public payment arguments.
use bulletproofs::{BulletproofGens, PedersenGens, RangeProof};
use payment_change::{BalanceProof, Payment, Point, VALUE_BASE, balance_challenge};
use prover_dalek::{
    constants::RISTRETTO_BASEPOINT_POINT, ristretto::CompressedRistretto, scalar::Scalar,
};
use rand::{RngCore, rngs::OsRng};
use thruput_sdk::{ContractAddress, NetworkHash};

fn bases() -> PedersenGens {
    PedersenGens {
        B: CompressedRistretto(VALUE_BASE).decompress().unwrap(),
        B_blinding: RISTRETTO_BASEPOINT_POINT,
    }
}
pub struct Opening {
    pub amount: u64,
    pub blind: Scalar,
}
impl Opening {
    pub fn commitment(&self) -> Point {
        bases()
            .commit(self.amount.into(), self.blind)
            .compress()
            .to_bytes()
    }
}

pub struct Prepared {
    pub public: Payment,
    pub balance: BalanceProof,
    pub proofs: [[u8; 672]; 2],
    pub supplier_opening: Opening,
    pub change_opening: Opening,
}

pub struct Prover {
    pub network: NetworkHash,
    pub contract: ContractAddress,
}

impl Prover {
    pub fn prepare(
        &self,
        input: &Opening,
        payer: ContractAddress,
        recipient: ContractAddress,
        amount: u64,
    ) -> Prepared {
        let change = input.amount.checked_sub(amount).unwrap();
        self.with_values(
            input,
            payer,
            recipient,
            [amount, change],
            [amount.into(), change.into()],
        )
    }

    // Tests can vary commitments independently of claimed amounts to exercise rejection.
    pub fn with_values(
        &self,
        input: &Opening,
        payer: ContractAddress,
        recipient: ContractAddress,
        amounts: [u64; 2],
        values: [Scalar; 2],
    ) -> Prepared {
        let blinds = [random_scalar(), random_scalar()];
        let pc = bases();
        let bp = BulletproofGens::new(64, 1);
        let [payment, change] =
            std::array::from_fn(|i| pc.commit(values[i], blinds[i]).compress().to_bytes());
        let public = Payment {
            input: input.commitment(),
            recipient,
            payment,
            change,
        };
        let proofs = std::array::from_fn(|i| {
            let mut t = public.transcript(self.network, self.contract, payer, i as u64);
            let (proof, _) =
                RangeProof::prove_single(&bp, &pc, &mut t, amounts[i], &blinds[i], 64).unwrap();
            proof.to_bytes().try_into().unwrap()
        });
        let k = random_scalar();
        let nonce = (k * RISTRETTO_BASEPOINT_POINT).compress().to_bytes();
        let c = Scalar::from_bytes_mod_order_wide(&balance_challenge(
            public.transcript(self.network, self.contract, payer, 2),
            &nonce,
        ));
        let balance = BalanceProof {
            nonce,
            response: (k + c * (input.blind - blinds[0] - blinds[1])).to_bytes(),
        };
        Prepared {
            public,
            balance,
            proofs,
            supplier_opening: Opening {
                amount: amounts[0],
                blind: blinds[0],
            },
            change_opening: Opening {
                amount: amounts[1],
                blind: blinds[1],
            },
        }
    }
}

fn random_scalar() -> Scalar {
    let mut random = [0; 64];
    OsRng.fill_bytes(&mut random);
    Scalar::from_bytes_mod_order_wide(&random)
}
