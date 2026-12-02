#![cfg_attr(not(feature = "dev"), no_std)]
use curve25519_dalek::{constants::RISTRETTO_BASEPOINT_COMPRESSED, scalar::Scalar};
use merlin::Transcript;
use thruput_sdk::{
    storage::{Map, Value},
    *,
};

mod range;
thruput_sdk::declare_mock_contract!();

pub type Point = [u8; 32];
type WireProof = [Point; 21];
pub const START: Point = *include_bytes!(concat!(env!("OUT_DIR"), "/input.bin"));
pub const VALUE_BASE: Point = *include_bytes!(concat!(env!("OUT_DIR"), "/value.bin"));

// A note is named by its commitment within this deployment. A spent note stays
// in storage so the same commitment can never be issued a second time.
#[contract_type]
#[derive(Clone, Debug)]
pub struct Note {
    pub owner: ContractAddress,
    pub spent: bool,
}

#[contract_type]
#[derive(Clone, Debug)]
pub struct Payment {
    pub input: Point,
    pub recipient: ContractAddress,
    pub payment: Point,
    pub change: Point,
}

impl Payment {
    pub fn transcript(
        &self,
        network: NetworkHash,
        contract: ContractAddress,
        payer: ContractAddress,
        slot: u64,
    ) -> Transcript {
        let mut t = Transcript::new(b"thruput.example.payment-change.v1");
        t.append_message(b"network", &network.into_inner().into_inner());
        t.append_message(b"contract", &contract.into_inner());
        t.append_message(b"payer", &payer.into_inner());
        t.append_message(b"input", &self.input);
        t.append_message(b"recipient", &self.recipient.into_inner());
        t.append_message(b"payment", &self.payment);
        t.append_message(b"change", &self.change);
        t.append_u64(b"slot", slot);
        t
    }
}

// Slot 2 separates the conservation proof from the two range proofs.
pub fn balance_challenge(mut t: Transcript, nonce: &Point) -> [u8; 64] {
    t.append_message(b"balance-nonce", nonce);
    let mut bytes = [0; 64];
    t.challenge_bytes(b"balance-challenge", &mut bytes);
    bytes
}

#[contract_type]
#[derive(Clone, Debug)]
pub struct BalanceProof {
    pub nonce: Point,
    pub response: Point,
}

#[contract_exception]
pub enum PaymentError {
    DuplicateNote = 1,
    UnknownInput = 2,
    WrongOwner = 3,
    Spent = 4,
    InvalidRange = 5,
    NotConserved = 6,
}

#[thruput_sdk::storage]
pub struct Wallet {
    notes: Map<Point, Value<Note>>,
}

#[contract(throws = PaymentError)]
impl Wallet {
    /// Deploy and initialize in one transaction. Each instance starts with 7.
    pub fn initialize(&mut self) {
        ensure(self.note(&START).is_none(), PaymentError::DuplicateNote);
        self.issue(&START, get_caller());
    }

    pub fn note(&self, id: &Point) -> Option<Note> {
        self.notes.at(id).try_get().none_if_missing()
    }

    pub fn pay(
        &mut self,
        tx: &Payment,
        balance: &BalanceProof,
        payment_proof: &[u8; 672],
        change_proof: &[u8; 672],
    ) {
        let payer = get_caller();
        let input = self.note(&tx.input).or_throw(PaymentError::UnknownInput);
        ensure(input.owner == payer, PaymentError::WrongOwner);
        ensure(!input.spent, PaymentError::Spent);
        ensure(
            tx.payment != tx.change
                && self.note(&tx.payment).is_none()
                && self.note(&tx.change).is_none(),
            PaymentError::DuplicateNote,
        );

        let network = block::get_network_hash();
        let address = get_current_address();
        for (slot, (output, proof)) in [(&tx.payment, payment_proof), (&tx.change, change_proof)]
            .into_iter()
            .enumerate()
        {
            let transcript = tx.transcript(network, address, payer, slot as u64);
            range::verify(
                transcript,
                output,
                proof.as_chunks::<32>().0.try_into().unwrap(),
            )
            .or_throw(PaymentError::InvalidRange);
        }
        let challenge =
            balance_challenge(tx.transcript(network, address, payer, 2), &balance.nonce);
        let c = Scalar::from_bytes_mod_order_wide(&challenge);
        let response = Option::<Scalar>::from(Scalar::from_canonical_bytes(balance.response))
            .or_throw(PaymentError::NotConserved);
        let mut sum = range::Equation::<5>::new();
        sum.add(response, &RISTRETTO_BASEPOINT_COMPRESSED.to_bytes());
        sum.add(-Scalar::ONE, &balance.nonce);
        sum.add(-c, &tx.input);
        sum.add(c, &tx.payment);
        sum.add(c, &tx.change);
        ensure(sum.holds(), PaymentError::NotConserved);

        self.notes.at_mut(&tx.input).set_exclusive(&Note {
            spent: true,
            ..input
        });
        self.issue(&tx.payment, tx.recipient);
        self.issue(&tx.change, payer);
    }
}

impl Wallet {
    fn issue(&mut self, id: &Point, owner: ContractAddress) {
        self.notes.at_mut(id).set_exclusive(&Note {
            owner,
            spent: false,
        });
    }
}
