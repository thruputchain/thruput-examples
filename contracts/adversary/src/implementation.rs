use crate::model::{self, Biases, CHUNK, Chunk, Input, MAX_BIAS, MAX_CHUNKS, MAX_LAYERS, Model};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Array, Map, Value};
use thruput_sdk::*;

/// The most points a bounty can offer a prize for.
pub const MAX_POINTS: u32 = 32;

/// The most weights one `upload` can carry: eight chunks.
pub const MAX_UPLOAD: u32 = 8 * CHUNK as u32;

pub type Upload = BytesM<MAX_UPLOAD>;

/// Gas to give a claim, or `add_point`: twice what a claim takes on the largest model the
/// contract accepts, 8.8 million in the RV32 guest. A claim reads every chunk of weights and does
/// every multiplication, so a smaller model takes less: 3.2 million for 784 inputs, a hidden layer
/// of 64 and 10 classes. See `tests/test_rv32.rs`.
pub const CLAIM_GAS: u64 = 18_000_000;

// The contract types derive `Debug`, except on a guest build for those that hold an `Address`,
// which implements `Debug` on hosts only: `Prize`, and the `Terms` and `Bounty` that hold it.

/// What each point pays the first account to fool the model on it.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Prize {
    pub token: Address<ERC20Client>,
    pub amount: i128,
}

/// The rules of a bounty. Fixed when it starts.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    pub model: Model,

    /// How far a claim may move each pixel of a point, from 1 to 255.
    pub epsilon: u32,

    /// How many pixels a claim may move, from 1 to all of them.
    pub max_changed: u32,

    pub prize: Prize,

    /// The first moment no claim is taken, and the publisher may take back what is left.
    pub deadline: TimePoint,

    /// Native tokens each commitment pays, and does not get back. It pays for the commitment's
    /// storage; see [`commit_fee_needed`].
    pub commit_fee: i128,
}

#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The publisher is uploading the model and adding points.
    Draft = 0,
    /// The prizes are funded, and anyone may claim until the deadline.
    Open = 1,
}

#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Bounty {
    pub publisher: ContractAddress,
    pub terms: Terms,
    pub status: Status,
    /// How many points there are. Once there is one, the model can no longer change.
    pub points: u32,
}

/// An input the publisher says the model gets right, and the class it belongs to.
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    pub input: Input,
    pub label: u32,
}

/// What a commitment commits to. See [`commitment`].
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The bounty: this contract's address.
    pub bounty: ContractAddress,
    /// Who will claim, and be paid.
    pub claimant: ContractAddress,
    pub point: u32,
    pub input: Input,
    /// Random bytes, so that the commitment gives nothing away about the input.
    pub salt: SHA256Hash,
}

#[contract_exception]
pub enum AdversaryError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not a bounty that can run: see `initialize`.
    InvalidTerms = 3,
    NotPublisher = 4,
    /// Not allowed in the bounty's status: drafting after it opens, or claiming before.
    WrongStatus = 5,
    /// The model can't change once it has a point.
    ModelSealed = 6,
    /// Weights or biases that don't fit the model.
    InvalidModel = 7,
    /// An input the wrong size, a label that is not a class, or one point too many.
    InvalidPoint = 8,
    /// The model gets the point wrong already.
    Misclassified = 9,
    /// The deadline has passed.
    Closed = 10,
    /// The deadline has not passed.
    NotClosed = 11,
    NoSuchPoint = 12,
    /// Someone has already fooled the model on this point.
    AlreadyFooled = 13,
    /// No commitment to this claim from an earlier block.
    NotCommitted = 14,
    /// The input moves a pixel too far, or too many pixels.
    TooFar = 15,
    /// The model still gets the input right.
    NotFooled = 16,
}

/// The model got a point wrong, within the terms: the claimant's input, and the class the model
/// gave it.
#[derive(Event, Clone, Debug)]
pub struct Fooled {
    #[topic]
    pub point: u32,
    pub claimant: ContractAddress,
    pub class: u32,
    pub input: Input,
}

/// The commitment a claimant makes, a block or more before they claim.
///
/// It is the SHA-256 of the [`Entry`]'s XDR. It names the claimant, so the input it hides is
/// worth nothing to anyone who copies it once it is revealed.
pub fn commitment(entry: &Entry) -> SHA256Hash {
    entry.hash()
}

/// How many bytes a commitment stores: the height of the block it was made in.
pub const COMMITMENT_BYTES: u32 = 8;

/// The commit fee that pays for a commitment's storage, at the network's prices: one data item
/// holding [`COMMITMENT_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn commit_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(COMMITMENT_BYTES)
}

/// A bounty on a neural network: a prize for each point anyone can make it get wrong.
///
/// The publisher uploads a model, adds points it classifies correctly, and funds a prize for each.
/// Until the deadline, anyone who finds an input within reach of a point, as the terms set it,
/// that the model gets wrong is paid that point's prize. The contract runs the model to check.
///
/// A claim reveals its input, so it must be committed to first, in an earlier block. A claim
/// writes only its point's record, so claims on different points never conflict; two on one point
/// in a block conflict, and one lands.
#[thruput_sdk::storage]
pub struct Adversary {
    bounty: Value<Bounty>,
    weights: Array<Value<Chunk>, { MAX_CHUNKS as usize }>,
    biases: Array<Value<Biases>, { MAX_LAYERS as usize }>,
    points: Array<Value<Point>, { MAX_POINTS as usize }>,

    // Who fooled the model on each point; the zero address until someone does. `add_point` writes
    // it, so a claim overwrites an item that is already paid for.
    fooled_by: Array<Value<ContractAddress>, { MAX_POINTS as usize }>,

    // The block each commitment was made in: its height, as 8 big-endian bytes. A fixed size, so
    // that the commit fee pays for it exactly. An integer would be stored as a varint, whose size
    // grows with its value.
    commitments: Map<SHA256Hash, Value<[u8; COMMITMENT_BYTES as usize]>>,
}

impl Adversary {
    fn load(&self) -> Bounty {
        self.bounty
            .try_get()
            .none_if_missing()
            .or_throw(AdversaryError::NotInitialized)
    }

    fn valid(terms: &Terms) -> bool {
        let token = terms.prize.token;
        terms.model.valid()
            && (1..=255).contains(&terms.epsilon)
            && (1..=terms.model.inputs).contains(&terms.max_changed)
            && terms.prize.amount > 0
            && token != ContractAddress::default()
            && token != get_current_address()
            && token != ADDRESS_NATIVE_TOKEN
            && terms.deadline > get_block_timepoint()
            && terms.commit_fee >= 0
    }

    // The bounty, if the caller is its publisher and it is still a draft.
    fn drafting(&self) -> Bounty {
        let bounty = self.load();
        ensure(
            bounty.publisher == get_caller(),
            AdversaryError::NotPublisher,
        );
        ensure(bounty.status == Status::Draft, AdversaryError::WrongStatus);
        bounty
    }

    // The bounty, if it is open and the deadline has not passed.
    fn running(&self) -> Bounty {
        let bounty = self.load();
        ensure(bounty.status == Status::Open, AdversaryError::WrongStatus);
        ensure(
            get_block_timepoint() < bounty.terms.deadline,
            AdversaryError::Closed,
        );
        bounty
    }

    // Change the model: the publisher only, before the first point. Rewrites the bounty
    // exclusively, as `add_point` does, so that a change and a point can't land in one block: the
    // point would have been checked against the model before the change.
    fn changing_model(&mut self) -> Bounty {
        let bounty = self.drafting();
        ensure(bounty.points == 0, AdversaryError::ModelSealed);
        self.bounty.set_exclusive(&bounty);
        bounty
    }

    fn run(&self, model: &Model, input: &[u8]) -> u32 {
        model::classify(
            model,
            input,
            |chunk| self.weights.at(chunk).get(),
            |layer| self.biases.at(layer).get(),
        )
    }
}

#[contract(throws(AdversaryError, thruput_erc20_if::ERC20Error), emits(Fooled))]
impl Adversary {
    /// Start a bounty, with the caller as its publisher. Call it in the transaction that deploys
    /// the contract, so no one else can.
    ///
    /// The model must be within the limits in [`crate::model`]. A claim may move each pixel by up
    /// to `epsilon`, from 1 to 255, and up to `max_changed` pixels, from 1 to all of them. The
    /// prize must be positive, in a token other than the native token, which pays for this
    /// contract's storage. The deadline must be in the future.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.bounty.try_get().none_if_missing().is_none(),
            AdversaryError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), AdversaryError::InvalidTerms);
        self.bounty.set_exclusive(&Bounty {
            publisher: get_caller(),
            terms,
            status: Status::Draft,
            points: 0,
        });
    }

    /// Store weights, starting at chunk `first`: whole chunks, except that the model's last chunk
    /// may be short. The publisher only, before the first point.
    pub fn upload(&mut self, first: u32, weights: Upload) {
        let bounty = self.changing_model();
        // In 64 bits: on RV32, a `usize` is 32, and `first` chunks of weights can be more.
        let start = u64::from(first) * CHUNK as u64;
        let end = start + weights.len() as u64;
        let total = u64::from(bounty.terms.model.weights());
        ensure(
            !weights.is_empty()
                && end <= total
                && (weights.len().is_multiple_of(CHUNK) || end == total),
            AdversaryError::InvalidModel,
        );
        for (index, piece) in weights.chunks(CHUNK).enumerate() {
            // The model's last chunk is stored full length, padded with zeros it never reads.
            let mut chunk = [0; CHUNK];
            chunk[..piece.len()].copy_from_slice(piece);
            self.weights
                .at_mut(first + index as u32)
                .set_exclusive(&chunk);
        }
    }

    /// Store a layer's biases, one for each of its outputs, each within ±`MAX_BIAS`. The
    /// publisher only, before the first point.
    pub fn set_biases(&mut self, layer: u32, biases: Biases) {
        let bounty = self.changing_model();
        let layers = &bounty.terms.model.layers;
        ensure(
            (layer as usize) < layers.len()
                && biases.len() == layers[layer as usize].outputs as usize
                && biases
                    .iter()
                    .all(|bias| (-MAX_BIAS..=MAX_BIAS).contains(bias)),
            AdversaryError::InvalidModel,
        );
        self.biases.at_mut(layer).set_exclusive(&biases);
    }

    /// Add a point: an input and its class, which the model must already get right. The contract
    /// runs the model to check, so the weights and biases must all be stored. From the first point
    /// on, the model can't change. The publisher only, before the bounty opens.
    pub fn add_point(&mut self, input: Input, label: u32) {
        let mut bounty = self.drafting();
        let model = &bounty.terms.model;
        ensure(
            bounty.points < MAX_POINTS
                && input.len() == model.inputs as usize
                && label < model.classes(),
            AdversaryError::InvalidPoint,
        );
        ensure(
            self.run(model, &input) == label,
            AdversaryError::Misclassified,
        );
        let index = bounty.points;
        self.points
            .at_mut(index)
            .set_exclusive(&Point { input, label });
        self.fooled_by
            .at_mut(index)
            .set_exclusive(&ContractAddress::default());
        bounty.points += 1;
        self.bounty.set_exclusive(&bounty);
    }

    /// Open the bounty: take a prize for each point from the publisher, who must have granted
    /// this contract the allowance. From now until the deadline, anyone may claim. The publisher
    /// only.
    pub fn open(&mut self) {
        let mut bounty = self.drafting();
        ensure(bounty.points > 0, AdversaryError::InvalidPoint);
        ensure(
            get_block_timepoint() < bounty.terms.deadline,
            AdversaryError::Closed,
        );
        let prize = bounty.terms.prize;
        let pool = prize
            .amount
            .checked_mul(i128::from(bounty.points))
            .or_throw(AdversaryError::InvalidTerms);
        prize
            .token
            .client()
            .transfer_from(&bounty.publisher, &get_current_address(), pool);
        bounty.status = Status::Open;
        self.bounty.set_exclusive(&bounty);
    }

    /// Commit to a claim, a block or more before making it: see [`commitment`]. The caller pays
    /// the commit fee in native tokens, on an allowance they grant this contract.
    pub fn commit(&mut self, commitment: SHA256Hash) {
        let bounty = self.running();
        let fee = bounty.terms.commit_fee;
        if fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                &get_caller(),
                &get_current_address(),
                fee,
            );
        }
        // A commitment made again moves to the later block. That never stops a claim: any claim
        // that sees the new block's commitment is in a later block still.
        let height = get_block_height().into_inner();
        self.commitments
            .at_mut(&commitment)
            .set(&height.to_be_bytes());
    }

    /// Claim point `point`'s prize with `input`, which the caller committed to in an earlier
    /// block, with `salt`. The input must be within the terms' reach of the point, and the model
    /// must get it wrong. Returns the class the model gave it.
    ///
    /// Give it [`CLAIM_GAS`].
    pub fn claim(&mut self, point: u32, input: Input, salt: SHA256Hash) -> u32 {
        let bounty = self.running();
        ensure(point < bounty.points, AdversaryError::NoSuchPoint);
        ensure(
            self.fooled_by.at(point).get() == ContractAddress::default(),
            AdversaryError::AlreadyFooled,
        );
        let claimant = get_caller();
        let entry = Entry {
            bounty: get_current_address(),
            claimant,
            point,
            input,
            salt,
        };
        // The commitment must come from an earlier block: before anyone could have seen this
        // input. Other transactions in this block can't see it until the next, but this one can:
        // a commitment made earlier in the same transaction is there, so check the block.
        ensure(
            self.committed(commitment(&entry))
                .is_some_and(|made| made < get_block_height().into_inner()),
            AdversaryError::NotCommitted,
        );
        let terms = &bounty.terms;
        let reference = self.points.at(point).get();
        ensure(
            model::within(
                &reference.input,
                &entry.input,
                terms.epsilon,
                terms.max_changed,
            ),
            AdversaryError::TooFar,
        );
        let class = self.run(&terms.model, &entry.input);
        ensure(class != reference.label, AdversaryError::NotFooled);

        // Exclusive, so that of two claims on this point in one block, one lands.
        self.fooled_by.at_mut(point).set_exclusive(&claimant);
        terms
            .prize
            .token
            .client()
            .transfer(&claimant, terms.prize.amount);
        log_event(&Fooled {
            point,
            claimant,
            class,
            input: entry.input,
        });
        class
    }

    /// After the deadline, send the publisher whatever is left of the prizes. Anyone may call it.
    pub fn reclaim(&mut self) {
        let bounty = self.load();
        ensure(
            get_block_timepoint() >= bounty.terms.deadline,
            AdversaryError::NotClosed,
        );
        let token = bounty.terms.prize.token.client();
        let left = token.get_balance();
        if left > 0 {
            token.transfer(&bounty.publisher, left);
        }
    }

    pub fn bounty(&self) -> Bounty {
        self.load()
    }

    /// Weight chunk `chunk`, padded with zeros after the model's last weight.
    pub fn weights(&self, chunk: u32) -> Chunk {
        self.weights.at(chunk).get()
    }

    pub fn biases(&self, layer: u32) -> Biases {
        self.biases.at(layer).get()
    }

    pub fn point(&self, point: u32) -> Point {
        ensure(point < self.load().points, AdversaryError::NoSuchPoint);
        self.points.at(point).get()
    }

    /// Who fooled the model on `point`, if anyone has.
    pub fn fooled_by(&self, point: u32) -> Option<ContractAddress> {
        ensure(point < self.load().points, AdversaryError::NoSuchPoint);
        Some(self.fooled_by.at(point).get()).filter(|who| *who != ContractAddress::default())
    }

    /// The height of the block `commitment` was made in, if it was.
    pub fn committed(&self, commitment: SHA256Hash) -> Option<i64> {
        self.commitments
            .at(&commitment)
            .try_get()
            .none_if_missing()
            .map(i64::from_be_bytes)
    }

    /// The class the model gives `input`. A view, so anyone can query the model by simulating it,
    /// without a transaction.
    pub fn classify(&self, input: Input) -> u32 {
        let model = self.load().terms.model;
        ensure(
            input.len() == model.inputs as usize,
            AdversaryError::InvalidPoint,
        );
        self.run(&model, &input)
    }
}
