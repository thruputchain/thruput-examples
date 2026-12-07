use crate::logic::{self, Flaw, MAX_CITES, MAX_FORMULA, MAX_PROOF};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::deletable::Deletable;
use thruput_sdk::storage::{Balance, Map, Value};
use thruput_sdk::*;

/// The most axioms a library may have.
pub const MAX_AXIOMS: u32 = 8;

/// Łukasiewicz's axioms, from which every tautology can be proven by modus ponens:
///
/// 1. `CpCqp`: p → (q → p)
/// 2. `CCpCqrCCpqCpr`: (p → (q → r)) → ((p → q) → (p → r))
/// 3. `CCNpNqCqp`: (¬p → ¬q) → (q → p)
pub const LUKASIEWICZ: [&[u8]; 3] = [b"CpCqp", b"CCpCqrCCpqCpr", b"CCNpNqCqp"];

/// A formula, in Polish notation. See [`crate::logic`].
pub type Formula = BytesM<{ MAX_FORMULA as u32 }>;

/// A theorem's id: the SHA-256 of its formula in canonical form. See [`logic::canonicalize`].
pub type TheoremId = SHA256Hash;

/// Gas to give `prove`: about twice the sum of what the two costliest proofs take in the RV32
/// guest. One has the longest text, cites the most theorems, each of the longest formula, and
/// proves one of the longest: 1.17 million. The other compares the most in its `mp` steps: 0.95
/// million. A proof that did both would take no more than the sum. See `tests/test_rv32.rs`.
pub const PROVE_GAS: u64 = 4_500_000;

/// Gas to give `offer`: about twice what the costliest offer takes, 0.55 million in the RV32
/// guest. That offer's formula has the most symbols and all eleven variables, so its truth table
/// has 2,048 rows; see `tests/test_rv32.rs`.
pub const OFFER_GAS: u64 = 1_200_000;

/// The most bytes an item the library stores can hold: a theorem of [`MAX_FORMULA`] symbols. Its
/// formula takes 4 bytes for its length and 256 for its symbols, its author 32, and the time it
/// was proven 8. A bounty takes 284, and a commitment 8.
pub const MAX_ITEM_BYTES: u32 = 300;

/// The item fee that pays for the largest item the library stores, at the network's prices: one
/// data item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// A proof, as `prove` takes it. See [`crate::logic`] for how its text is written.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Proof {
    /// The theorems the proof uses, by id, each once. Step `use k` is an instance of the `k`th,
    /// counting from 0, and every one must be used.
    pub cites: VecM<TheoremId, { MAX_CITES as u32 }>,
    pub text: BytesM<{ MAX_PROOF as u32 }>,
}

/// How a library runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The token bounties are paid in. Not the native token, which pays for the library's
    /// storage.
    pub currency: Address<ERC20Client>,

    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,
}

#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Theorem {
    /// In canonical form.
    pub formula: Formula,
    /// Who proved it. The zero address for an axiom.
    pub author: ContractAddress,
    /// The timepoint of the block it was proven in. For an axiom, when the library started.
    pub proven_at: TimePoint,
}

/// A reward for proving a formula, held by the library until it is claimed or refunded.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Bounty {
    /// In canonical form.
    pub formula: Formula,
    pub amount: i128,
    /// A proof in a block before this wins the bounty. From this on, if none has, the sponsor
    /// may take it back.
    pub expiry: TimePoint,
}

#[contract_exception]
pub enum QedError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms or axioms are not a library that can run: see `initialize`.
    InvalidTerms = 3,
    /// No commitment to this proof from an earlier block.
    NotCommitted = 4,
    /// The proof's text is not a list of steps.
    Syntax = 5,
    /// Something that should be a formula is not one.
    NotAFormula = 6,
    /// A `use` names a cite the proof does not have.
    NoSuchCite = 7,
    /// An `mp` names a step that is not an earlier one.
    NoSuchStep = 8,
    /// A `use`'s formula is not an instance of its theorem.
    NotAnInstance = 9,
    /// An `mp`'s second step is not an implication from its first.
    NotModusPonens = 10,
    /// More steps than a proof may have, or a conclusion longer than a theorem may be.
    TooLong = 11,
    /// A cited theorem that no step uses.
    UnusedCite = 12,
    /// A cite is not a theorem in the library.
    NoSuchTheorem = 13,
    /// A theorem cited twice.
    RepeatedCite = 14,
    /// The formula is a theorem already.
    AlreadyProven = 15,
    /// The formula is false for some setting of its variables, so no proof of it exists.
    NotATautology = 16,
    /// A bounty must be for more than nothing, and expire in the future.
    InvalidBounty = 17,
    /// The sponsor already offers a bounty on this formula.
    AlreadyOffered = 18,
    NoSuchBounty = 19,
    /// The formula was not proven before the bounty expired.
    NotProven = 20,
    /// The bounty has not expired.
    NotExpired = 21,
    /// The formula was proven in time, so the bounty belongs to its prover.
    Claimable = 22,
}

impl From<Flaw> for QedError {
    fn from(flaw: Flaw) -> Self {
        match flaw {
            Flaw::Syntax => QedError::Syntax,
            Flaw::NotAFormula => QedError::NotAFormula,
            Flaw::NoSuchCite => QedError::NoSuchCite,
            Flaw::NoSuchStep => QedError::NoSuchStep,
            Flaw::NotAnInstance => QedError::NotAnInstance,
            Flaw::NotModusPonens => QedError::NotModusPonens,
            Flaw::TooLong => QedError::TooLong,
            Flaw::UnusedCite => QedError::UnusedCite,
        }
    }
}

/// A theorem joined the library.
#[derive(Event, Clone, Debug)]
pub struct Proven {
    #[topic]
    pub id: TheoremId,
    #[topic]
    pub author: ContractAddress,
    pub formula: Formula,
}

#[derive(Event, Clone, Debug)]
pub struct Offered {
    #[topic]
    pub id: TheoremId,
    #[topic]
    pub sponsor: ContractAddress,
    pub formula: Formula,
    pub amount: i128,
    pub expiry: TimePoint,
}

/// A bounty went to the author of the theorem it asked for.
#[derive(Event, Clone, Debug)]
pub struct Paid {
    #[topic]
    pub id: TheoremId,
    #[topic]
    pub sponsor: ContractAddress,
    pub author: ContractAddress,
    pub amount: i128,
}

/// A bounty nobody won went back to its sponsor.
#[derive(Event, Clone, Debug)]
pub struct Refunded {
    #[topic]
    pub id: TheoremId,
    #[topic]
    pub sponsor: ContractAddress,
    pub amount: i128,
}

/// Tags a commitment as one to a proof for a library of this contract, so it is no use anywhere
/// else.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/qed/commitment";

/// What a prover commits to before proving: the SHA-256 of [`COMMITMENT_DOMAIN`], then the
/// library's address, the prover's address and the salt, 32 bytes each, then the number of cites
/// as one byte, each cite's id, and the proof's text.
///
/// The commitment names the prover, so nobody else can use it, and the library, so it cannot be
/// replayed in another. The salt keeps a short proof from being guessed from its commitment.
pub fn commitment(
    library: &ContractAddress,
    prover: &ContractAddress,
    salt: &SHA256Hash,
    proof: &Proof,
) -> SHA256Hash {
    let mut hasher = Hasher::new();
    hasher.update(&COMMITMENT_DOMAIN);
    hasher.update(library);
    hasher.update(prover);
    hasher.update(&**salt);
    hasher.update(&[proof.cites.len() as u8]);
    for cite in proof.cites.iter() {
        hasher.update(&**cite);
    }
    hasher.update(&proof.text.0);
    hasher.finish()
}

/// A library of theorems, each checked by the contract, and bounties for proving more.
///
/// It starts with axioms. Anyone may add a theorem by proving it, from the axioms and the theorems
/// already there, with modus ponens. The contract checks the proof, and records the theorem and
/// who proved it. Anyone may cite it from then on, for free.
///
/// Anyone may offer a bounty on a formula that is not a theorem yet. The contract checks that the
/// formula is a tautology, true however its variables are set, so a proof may exist. Whoever adds
/// it to the library before the bounty expires is paid; after that, if nobody has, the sponsor
/// takes the bounty back.
///
/// A proof reveals itself, so a prover commits to it first, in an earlier block. Proving writes
/// only its new theorem and adds to citation counts, which merge, so proofs of different theorems
/// land in one block without conflict, however many cite the same theorem. Two proofs of one
/// theorem in one block conflict, and one lands.
#[thruput_sdk::storage]
pub struct Library {
    terms: Value<Terms>,

    // The axioms' ids, in the order given.
    axioms: Value<VecM<TheoremId, MAX_AXIOMS>>,

    // Every theorem, the axioms among them.
    theorems: Map<TheoremId, Value<Theorem>>,

    // How many theorems have cited each one. A citation adds one, and additions merge.
    citations: Map<TheoremId, Balance>,

    // The block each commitment was made in: its height, as 8 big-endian bytes. A fixed size, so
    // that the item fee covers it. An integer would be stored as a varint, whose size grows with
    // its value.
    commitments: Map<SHA256Hash, Value<[u8; 8]>>,

    // Each bounty, by its formula's id and its sponsor.
    bounties: Map<(TheoremId, ContractAddress), Value<Bounty>>,
}

impl Library {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(QedError::NotInitialized)
    }

    fn is_valid(terms: &Terms) -> bool {
        let currency = terms.currency;
        currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(1 + MAX_CITES as i128).is_some()
    }

    // `formula` in canonical form, and its id. Throws if it is not a formula of at most
    // `MAX_FORMULA` symbols.
    fn identify(mut formula: Vec<u8>) -> (Formula, TheoremId) {
        ensure(logic::is_formula(&formula), QedError::NotAFormula);
        ensure(formula.len() <= MAX_FORMULA, QedError::TooLong);
        logic::canonicalize(&mut formula);
        let id = sha256(&formula);
        (BytesM(formula), id)
    }

    fn theorem_of(&self, id: &TheoremId) -> Option<Theorem> {
        self.theorems.at(id).try_get().none_if_missing()
    }

    // The formulas of the cited theorems, in order.
    fn cited(&self, cites: &[TheoremId]) -> Vec<Formula> {
        let mut formulas = Vec::with_capacity(cites.len());
        for (index, id) in cites.iter().enumerate() {
            ensure(!cites[..index].contains(id), QedError::RepeatedCite);
            let theorem = self.theorem_of(id).or_throw(QedError::NoSuchTheorem);
            formulas.push(theorem.formula);
        }
        formulas
    }

    // What `proof` proves: the conclusion of its last step, in canonical form, and its id. Throws
    // the proof's flaw if it is not a proof.
    fn conclusion(&self, proof: &Proof) -> (Formula, TheoremId) {
        let cites = self.cited(&proof.cites);
        let conclusion =
            logic::check(&proof.text, &cites).unwrap_or_else(|flaw| throw(QedError::from(flaw)));
        Self::identify(conclusion.to_vec())
    }

    // Take the item fee for `items` items from `payer`, in native tokens, on an allowance.
    fn charge(terms: &Terms, payer: &ContractAddress, items: usize) {
        // `initialize` checked that this fits, for the most items a call stores.
        let fee = terms.item_fee * items as i128;
        if fee > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                payer,
                &get_current_address(),
                fee,
            );
        }
    }
}

#[contract(
    throws(QedError, thruput_erc20_if::ERC20Error),
    emits(Proven, Offered, Paid, Refunded)
)]
impl Library {
    /// Start the library with its axioms. Call it in the transaction that deploys the contract.
    ///
    /// The currency is a token other than this contract and the native token, which pays for the
    /// library's storage, and the item fee is not negative. There are one to [`MAX_AXIOMS`]
    /// axioms, each a formula of at most [`MAX_FORMULA`] symbols, and each a tautology, no two the
    /// same but for the names of their variables. Since modus ponens takes tautologies only to
    /// tautologies, every theorem the library ever holds is one: nobody can start a library that
    /// proves something false, and so would pay any bounty.
    ///
    /// On a network that prices storage, send the contract's address the native tokens for its
    /// own items before deploying it: its terms, the axioms' ids, and one item for each axiom.
    pub fn initialize(&mut self, terms: Terms, axioms: VecM<Formula, MAX_AXIOMS>) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            QedError::AlreadyInitialized,
        );
        ensure(
            Self::is_valid(&terms) && !axioms.is_empty(),
            QedError::InvalidTerms,
        );
        let now = get_block_timepoint();
        let mut ids = Vec::with_capacity(axioms.len());
        for axiom in axioms.0 {
            ensure(
                logic::is_formula(&axiom) && logic::tautology(&axiom),
                QedError::InvalidTerms,
            );
            let (formula, id) = Self::identify(axiom.0);
            ensure(!ids.contains(&id), QedError::InvalidTerms);
            self.theorems.at_mut(&id).set_exclusive(&Theorem {
                formula,
                author: ContractAddress::default(),
                proven_at: now,
            });
            ids.push(id);
        }
        self.terms.set_exclusive(&terms);
        self.axioms.set_exclusive(&VecM(ids));
    }

    /// Commit to a proof, a block or more before proving it: see [`commitment`]. The caller pays
    /// the item fee in native tokens, on an allowance they grant this contract.
    pub fn commit(&mut self, commitment: SHA256Hash) {
        let terms = self.load();
        Self::charge(&terms, &get_caller(), 1);
        // A commitment made again moves to the later block. That never stops a proof: any proof
        // that sees the new block's commitment is in a later block still.
        let height = get_block_height().into_inner();
        self.commitments
            .at_mut(&commitment)
            .set(&height.to_be_bytes());
    }

    /// Prove a theorem with `proof`, which the caller committed to in an earlier block, with
    /// `salt`. The contract checks the proof, and adds what it proves to the library, in canonical
    /// form, with the caller as its author. Returns its id.
    ///
    /// The caller pays the item fee for the theorem and for each cite, whose citation count this
    /// may be the first to write, in native tokens on an allowance. Give it [`PROVE_GAS`].
    pub fn prove(&mut self, proof: Proof, salt: SHA256Hash) -> TheoremId {
        let terms = self.load();
        let prover = get_caller();
        // The commitment must come from an earlier block: before anyone could have seen this
        // proof. Other transactions in this block can't see it until the next, but this one can:
        // a commitment made earlier in the same transaction is there, so check the block.
        let committed = self.committed(commitment(&get_current_address(), &prover, &salt, &proof));
        ensure(
            committed.is_some_and(|made| made < get_block_height().into_inner()),
            QedError::NotCommitted,
        );

        let (formula, id) = self.conclusion(&proof);
        let mut entry = self.theorems.at_mut(&id);
        ensure(
            entry.try_get().none_if_missing().is_none(),
            QedError::AlreadyProven,
        );
        // Exclusive, so that of two proofs of this theorem in one block, which both found it
        // missing, one lands.
        entry.set_exclusive(&Theorem {
            formula: formula.clone(),
            author: prover,
            proven_at: get_block_timepoint(),
        });
        for cite in proof.cites.iter() {
            self.citations.at_mut(cite).lazy_increase(1);
        }
        Self::charge(&terms, &prover, 1 + proof.cites.len());

        log_event(&Proven {
            id,
            author: prover,
            formula,
        });
        id
    }

    /// Offer `amount` of the currency, on an allowance, to whoever proves `formula` in a block
    /// before `expiry`. Returns the formula's id.
    ///
    /// The formula must be a tautology, and not yet a theorem. A sponsor may offer one bounty on a
    /// formula; any number of sponsors may offer on one. The caller pays the item fee, in native
    /// tokens on an allowance.
    pub fn offer(&mut self, formula: Formula, amount: i128, expiry: TimePoint) -> TheoremId {
        let terms = self.load();
        let (formula, id) = Self::identify(formula.0);
        ensure(self.theorem_of(&id).is_none(), QedError::AlreadyProven);
        ensure(logic::tautology(&formula), QedError::NotATautology);
        ensure(
            amount > 0 && expiry > get_block_timepoint(),
            QedError::InvalidBounty,
        );

        let sponsor = get_caller();
        let mut entry = self.bounties.at_mut(&(id, sponsor));
        ensure(
            entry.try_get().none_if_missing().is_none(),
            QedError::AlreadyOffered,
        );
        // Exclusive, so that a second offer from this sponsor in this block, which also found
        // none, conflicts instead of taking the amount twice for one record.
        entry.set_exclusive(&Bounty {
            formula: formula.clone(),
            amount,
            expiry,
        });
        terms
            .currency
            .client()
            .transfer_from(&sponsor, &get_current_address(), amount);
        Self::charge(&terms, &sponsor, 1);

        log_event(&Offered {
            id,
            sponsor,
            formula,
            amount,
            expiry,
        });
        id
    }

    /// Pay `sponsor`'s bounty on theorem `id` to the theorem's author, if it was proven before the
    /// bounty expired. Anyone may claim for anyone, since the bounty only ever goes to the author.
    /// Returns the amount.
    pub fn claim(&mut self, id: TheoremId, sponsor: ContractAddress) -> i128 {
        let terms = self.load();
        let bounty = self.bounty(id, sponsor).or_throw(QedError::NoSuchBounty);
        let theorem = self
            .theorem_of(&id)
            .filter(|theorem| theorem.proven_at < bounty.expiry)
            .or_throw(QedError::NotProven);

        // An exclusive delete is what makes a bounty pay once: two claims in one block both find
        // it, but the second conflicts and cannot commit, and in any later block it is gone. (Two
        // plain deletes of one key do not conflict.)
        self.bounties.at_mut(&(id, sponsor)).delete_exclusive();
        terms
            .currency
            .client()
            .transfer(&theorem.author, bounty.amount);
        log_event(&Paid {
            id,
            sponsor,
            author: theorem.author,
            amount: bounty.amount,
        });
        bounty.amount
    }

    /// Take back the caller's bounty on `id`, once it has expired, if nobody proved the formula
    /// before it did. Returns the amount.
    pub fn refund(&mut self, id: TheoremId) -> i128 {
        let terms = self.load();
        let sponsor = get_caller();
        let bounty = self.bounty(id, sponsor).or_throw(QedError::NoSuchBounty);
        ensure(get_block_timepoint() >= bounty.expiry, QedError::NotExpired);
        ensure(
            !self
                .theorem_of(&id)
                .is_some_and(|theorem| theorem.proven_at < bounty.expiry),
            QedError::Claimable,
        );

        // Exclusive, as in `claim`, so that a claim and a refund cannot both land.
        self.bounties.at_mut(&(id, sponsor)).delete_exclusive();
        terms.currency.client().transfer(&sponsor, bounty.amount);
        log_event(&Refunded {
            id,
            sponsor,
            amount: bounty.amount,
        });
        bounty.amount
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    /// The axioms' ids, in the order `initialize` was given them.
    pub fn axioms(&self) -> VecM<TheoremId, MAX_AXIOMS> {
        self.load();
        self.axioms.get()
    }

    pub fn theorem(&self, id: TheoremId) -> Option<Theorem> {
        self.theorem_of(&id)
    }

    /// How many theorems cite theorem `id`, as of this block's start.
    pub fn citations(&self, id: TheoremId) -> i128 {
        self.citations.at(&id).get()
    }

    pub fn bounty(&self, id: TheoremId, sponsor: ContractAddress) -> Option<Bounty> {
        self.bounties.at(&(id, sponsor)).try_get().none_if_missing()
    }

    /// The height of the block `commitment` was made in, if it was.
    pub fn committed(&self, commitment: SHA256Hash) -> Option<i64> {
        self.commitments
            .at(&commitment)
            .try_get()
            .none_if_missing()
            .map(i64::from_be_bytes)
    }

    /// Check `proof` without a commitment, and without recording anything: what it proves, in
    /// canonical form. A prover simulates this before committing, to find a proof's flaws.
    pub fn check(&self, proof: Proof) -> Formula {
        self.load();
        self.conclusion(&proof).0
    }

    /// The id of `formula`, which must be a formula of at most [`MAX_FORMULA`] symbols: the
    /// SHA-256 of its canonical form.
    pub fn id_of(&self, formula: Formula) -> TheoremId {
        Self::identify(formula.0).1
    }

    /// Whether `formula`, which must be a formula, is a tautology.
    pub fn is_tautology(&self, formula: Formula) -> bool {
        ensure(logic::is_formula(&formula), QedError::NotAFormula);
        logic::tautology(&formula)
    }
}
