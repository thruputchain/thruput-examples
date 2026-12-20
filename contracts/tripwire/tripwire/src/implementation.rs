use crate::interfaces::{ExploitClient, HarnessClient, MAX_PARTS, System};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::deletable::Deletable;
use thruput_sdk::storage::{Balance, Map, Value};
use thruput_sdk::*;

/// The code of a system's contracts, one hash a contract.
pub type Codes = heapless::Vec<SHA256Hash, MAX_PARTS>;

/// The most gas terms can give the harness's check: a tenth of the 1,000 million a transaction can
/// budget by default, so that a claim always has room for everything else.
pub const MAX_CHECK_GAS: u64 = 100_000_000;

/// The gas a claim must still have, besides the check's, once the exploit returns: for calling the
/// check, and then recording the breach and paying the bounty. See `tests/test_rv32.rs`.
pub const RESERVE_GAS: u64 = 300_000;

/// The longest notice terms can ask of a funder.
pub const MAX_NOTICE: TimeSpan = TimeSpan::from_days(365);

/// The most bytes an item the tripwire stores can hold: a breach. Its four addresses and hashes take
/// 128, and the time it tripped up to 9, since an integer is stored in as few bytes as it needs.
/// The copy of the system it broke takes up to 129, a notice 9, a commitment 8, and a pledge is an
/// integer.
pub const MAX_ITEM_BYTES: u32 = 137;

/// The item fee that pays for the largest item the tripwire stores, at the network's prices: one
/// data item holding [`MAX_ITEM_BYTES`].
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn item_fee_needed(base: u64, per_byte: u32) -> i128 {
    i128::from(base) + i128::from(per_byte) * i128::from(MAX_ITEM_BYTES)
}

/// How a tripwire checks and pays. Fixed when it starts, with the code of the system it covers.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    /// The sponsor's harness, which sets each copy up and then checks it.
    pub harness: ContractHash<HarnessClient>,

    /// The gas the harness's check gets: exactly this, whatever the exploit left. At most
    /// [`MAX_CHECK_GAS`].
    pub check_gas: u64,

    /// The token the bounty is paid in. Not the native token, which pays for the tripwire's
    /// storage.
    pub currency: Address<ERC20Client>,

    /// How long a funder waits, after giving notice, to take their part of the bounty back. At
    /// most [`MAX_NOTICE`].
    pub notice: TimeSpan,

    /// Native tokens a call pays for each item it stores, and does not get back. See
    /// [`item_fee_needed`].
    pub item_fee: i128,

    /// Native tokens a claim gives each contract it deploys, from the hunter, to pay for the
    /// storage that contract writes. Every contract pays for its own storage, and these are new.
    /// On a network that prices storage, enough for the most any of them writes in the harness's
    /// setup and check.
    pub sandbox_funds: i128,
}

/// An exploit that broke the system. The copy of the system it broke stays on chain as it left
/// it, for anyone to inspect: see [`TripwireClient::wreck`].
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Breach {
    pub hunter: ContractAddress,
    pub exploit: ContractHash<ExploitClient>,
    /// The harness that set the copy up and checked it.
    pub harness: ContractAddress,
    /// The exploit, as deployed.
    pub attacker: ContractAddress,
    pub tripped_at: TimePoint,
}

#[contract_exception]
pub enum TripwireError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a tripwire can run on: see `initialize`.
    InvalidTerms = 3,
    /// An amount must be more than nothing.
    InvalidAmount = 4,
    /// The tripwire has tripped, and its bounty is paid.
    Tripped = 5,
    /// The tripwire has not tripped.
    NotTripped = 6,
    /// The funder has given notice. They may withdraw once it runs, but not add to the bounty.
    NoticeGiven = 7,
    /// The funder has given no notice.
    NoNotice = 8,
    /// The funder's notice has not run yet.
    NoticeRunning = 9,
    /// The caller has nothing in the bounty.
    NothingPledged = 10,
    /// No commitment to this claim from an earlier block.
    NotCommitted = 11,
    /// The harness says what it protects still holds: the exploit broke nothing.
    Holds = 12,
    /// The harness's check threw, faulted or ran out of gas. That trips nothing.
    CheckFailed = 13,
    /// The exploit left too little gas for the check and [`RESERVE_GAS`].
    OutOfGas = 14,
}

#[derive(Event, Clone, Debug)]
pub struct Funded {
    #[topic]
    pub funder: ContractAddress,
    pub amount: i128,
}

/// A funder gave notice: from `after`, they may take `amount` back.
#[derive(Event, Clone, Debug)]
pub struct Leaving {
    #[topic]
    pub funder: ContractAddress,
    pub amount: i128,
    pub after: TimePoint,
}

#[derive(Event, Clone, Debug)]
pub struct Withdrawn {
    #[topic]
    pub funder: ContractAddress,
    pub amount: i128,
}

/// An exploit broke the system, and its hunter was paid what the bounty held.
#[derive(Event, Clone)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Breached {
    #[topic]
    pub hunter: ContractAddress,
    #[topic]
    pub exploit: ContractHash<ExploitClient>,
    pub paid: i128,
}

/// What reached the bounty in the block the tripwire tripped went to the hunter.
#[derive(Event, Clone, Debug)]
pub struct Collected {
    #[topic]
    pub hunter: ContractAddress,
    pub amount: i128,
}

/// Tags a commitment as one to a claim on a tripwire of this contract.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/tripwire/commitment";

/// Tags the nonces a claim deploys its fresh contracts with.
pub const SANDBOX_DOMAIN: &str = "thruput-examples/tripwire/sandbox";

/// The slot of a claim's harness among the contracts it deploys. The system's contracts take the
/// slots below [`MAX_PARTS`].
pub const HARNESS_SLOT: u32 = MAX_PARTS as u32;

/// The slot of a claim's exploit among the contracts it deploys.
pub const EXPLOIT_SLOT: u32 = MAX_PARTS as u32 + 1;

/// What a hunter commits to before claiming: the SHA-256 of [`COMMITMENT_DOMAIN`], then the
/// tripwire's address, the hunter's address, the exploit's code hash and the salt, 32 bytes each.
///
/// The commitment names the hunter, so nobody else can use it, and the salt keeps anyone from
/// telling which known exploit it is by trying them all against it.
pub fn commitment(
    tripwire: &ContractAddress,
    hunter: &ContractAddress,
    exploit: &ContractHash<ExploitClient>,
    salt: &SHA256Hash,
) -> SHA256Hash {
    let mut bytes = [0u8; COMMITMENT_DOMAIN.len() + 4 * 32];
    let fields: [&[u8]; 4] = [
        tripwire.as_ref(),
        hunter.as_ref(),
        &**exploit.as_hash(),
        &**salt,
    ];
    bytes[..COMMITMENT_DOMAIN.len()].copy_from_slice(COMMITMENT_DOMAIN);
    for (i, field) in fields.iter().enumerate() {
        let at = COMMITMENT_DOMAIN.len() + 32 * i;
        bytes[at..at + 32].copy_from_slice(field);
    }
    crypto::sha256(&bytes)
}

/// The nonce a claim with `commitment` deploys the contract in `slot` with. A deployment's address
/// is a function of the deployer, the nonce and the code, so nobody but the tripwire can deploy
/// there, and no two claims share an address.
pub fn sandbox_nonce(commitment: &SHA256Hash, slot: u32) -> DeployNonce {
    DeployNonce::derive(&(SANDBOX_DOMAIN, commitment, slot))
}

/// A bug bounty the chain judges and pays by itself, and a circuit breaker for the code it covers.
///
/// A sponsor names the code of a system, such as a vault and the token it holds, and a harness:
/// a contract that sets up a fresh copy of the system and then checks a property of it, such as
/// "a depositor can take out what they put in". Anyone may add to the bounty.
///
/// A hunter who finds a bug writes an exploit contract, and claims with it. The claim deploys a
/// fresh copy of the system, a fresh harness and the exploit, has the harness set the copy up, runs
/// the exploit against it, and asks the harness whether its property still holds. If it does not,
/// the tripwire trips and pays the hunter the bounty. If it does, the claim fails, and leaves
/// nothing behind, the exploit's code included.
///
/// Contracts running the covered code read [`TripwireClient::tripped`], and stop what the bug could
/// abuse once it is true. See `tripwire-vault`.
#[thruput_sdk::storage]
pub struct Tripwire {
    terms: Value<Terms>,
    system: Value<Codes>,
    // The bounty. Funding adds, and additions merge, so any number land in one block.
    pot: Balance,
    // What each funder has put in the bounty, which they may take back after a notice.
    pledges: Map<ContractAddress, Balance>,
    // When each funder who gave notice may withdraw.
    notices: Map<ContractAddress, Value<TimePoint>>,
    // The block each commitment was made in: its height, as 8 big-endian bytes. A fixed size, so
    // that the item fee covers it.
    commitments: Map<SHA256Hash, Value<[u8; 8]>>,
    breach: Value<Breach>,
    wreck: Value<System>,
}

impl Tripwire {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(TripwireError::NotInitialized)
    }

    fn valid(terms: &Terms, system: &Codes) -> bool {
        let currency = terms.currency;
        !system.is_empty()
            && system.iter().all(|code| *code != SHA256Hash::default())
            && terms.harness != ContractHash::default()
            && (1..=MAX_CHECK_GAS).contains(&terms.check_gas)
            && currency != ContractAddress::default()
            && currency != get_current_address()
            && currency != ADDRESS_NATIVE_TOKEN
            && terms.notice <= MAX_NOTICE
            && terms.item_fee >= 0
            && terms.item_fee.checked_mul(2).is_some()
            && terms.sandbox_funds >= 0
    }

    fn ensure_standing(&self) {
        ensure(!self.tripped(), TripwireError::Tripped);
    }

    // Pay `hunter` everything in the bounty.
    fn pay_out(&mut self, terms: &Terms, hunter: &ContractAddress) -> i128 {
        let amount = self.pot.get();
        if amount > 0 {
            self.pot.decrease(amount);
            terms.currency.client().transfer(hunter, amount);
        }
        amount
    }

    // Give `contract`, which a claim of `hunter`'s deployed, the native tokens the terms say, from
    // the hunter, on an allowance.
    fn fund_sandbox(terms: &Terms, hunter: &ContractAddress, contract: &ContractAddress) {
        if terms.sandbox_funds > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                hunter,
                contract,
                terms.sandbox_funds,
            );
        }
    }

    // Take the item fee for `items` items from `payer`, in native tokens, on an allowance.
    fn charge(terms: &Terms, payer: &ContractAddress, items: i128) {
        // `initialize` checked that this fits, for the most items a call stores.
        let fee = terms.item_fee * items;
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
    throws(TripwireError, thruput_erc20_if::ERC20Error),
    emits(Funded, Leaving, Withdrawn, Breached, Collected)
)]
impl Tripwire {
    /// Start the tripwire, covering `system`: the code of each of the contracts of the system under
    /// test, in the order the harness and the exploit receive their copies. Call it in the
    /// transaction that deploys the contract.
    ///
    /// The system has at least one contract, and no zero hash. The harness is not the zero hash.
    /// The check's gas is from 1 to [`MAX_CHECK_GAS`], and the notice at most [`MAX_NOTICE`]. The
    /// currency is a token other than this contract and the native token, and neither the item fee
    /// nor the sandbox's funds is negative. On a network that prices storage, send the contract's
    /// address the native tokens for its own items before deploying it: its terms, its system, and
    /// the bounty's pot, which the first bounty creates.
    pub fn initialize(&mut self, terms: Terms, system: &Codes) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            TripwireError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms, system), TripwireError::InvalidTerms);
        self.terms.set_exclusive(&terms);
        self.system.set_exclusive(system);
    }

    /// Add `amount` of the currency, on an allowance, to the bounty. The caller may take it back
    /// after giving notice, unless the tripwire trips first.
    ///
    /// A caller's first pledge pays the item fee, in native tokens on an allowance.
    pub fn fund(&mut self, amount: i128) {
        let terms = self.load();
        self.ensure_standing();
        ensure(amount > 0, TripwireError::InvalidAmount);
        let funder = get_caller();
        // A notice covers what a funder had in the bounty when they gave it. Adding more under it
        // would show hunters a bounty that can leave the moment it is added.
        ensure(self.notice(funder).is_none(), TripwireError::NoticeGiven);
        if self.pledges.at(&funder).get() == 0 {
            Self::charge(&terms, &funder, 1);
        }
        terms
            .currency
            .client()
            .transfer_from(&funder, &get_current_address(), amount);
        self.pot.lazy_increase(amount);
        self.pledges.at_mut(&funder).lazy_increase(amount);
        log_event(&Funded { funder, amount });
    }

    /// Give notice that the caller will take their part of the bounty back. They may, with
    /// [`withdraw`](Self::withdraw), once the terms' notice has run, if the tripwire has not
    /// tripped by then. Returns when.
    ///
    /// The caller pays the item fee, in native tokens on an allowance.
    pub fn give_notice(&mut self) -> TimePoint {
        let terms = self.load();
        self.ensure_standing();
        let funder = get_caller();
        let amount = self.pledges.at(&funder).get();
        ensure(amount > 0, TripwireError::NothingPledged);
        ensure(self.notice(funder).is_none(), TripwireError::NoticeGiven);
        Self::charge(&terms, &funder, 1);
        let after = get_block_timepoint() + terms.notice;
        self.notices.at_mut(&funder).set(&after);
        log_event(&Leaving {
            funder,
            amount,
            after,
        });
        after
    }

    /// Take the caller's part of the bounty back, once their notice has run. Returns the amount.
    pub fn withdraw(&mut self) -> i128 {
        let terms = self.load();
        self.ensure_standing();
        let funder = get_caller();
        let after = self.notice(funder).or_throw(TripwireError::NoNotice);
        ensure(get_block_timepoint() >= after, TripwireError::NoticeRunning);
        let mut pledge = self.pledges.at_mut(&funder);
        let amount = pledge.get();
        pledge.decrease(amount);
        // Against the bounty as the block began. A claim in the same block takes all of it, so of
        // the two, one lands.
        self.pot.decrease(amount);
        self.notices.at_mut(&funder).delete();
        terms.currency.client().transfer(&funder, amount);
        log_event(&Withdrawn { funder, amount });
        amount
    }

    /// Commit to a claim, a block or more before making it: see [`commitment`]. The caller pays
    /// the item fee in native tokens, on an allowance they grant this contract.
    pub fn commit(&mut self, commitment: SHA256Hash) {
        let terms = self.load();
        self.ensure_standing();
        Self::charge(&terms, &get_caller(), 1);
        // A commitment made again moves to the later block. That never stops a claim: any claim
        // that sees the new block's commitment is in a later block still.
        let height = get_block_height().into_inner();
        self.commitments
            .at_mut(&commitment)
            .set(&height.to_be_bytes());
    }

    /// Claim the bounty with `exploit`, the code of an [`Exploit`](crate::Exploit), which the
    /// caller committed to in an earlier block with `salt`. Attach the exploit's code to the
    /// transaction: it reaches the chain only if the claim succeeds.
    ///
    /// Deploys a fresh copy of the system, a fresh harness and the exploit, has the harness set the
    /// copy up, runs the exploit against it, and then gives the harness's check the terms' gas. If
    /// the check returns `false`, the tripwire trips, and the caller is paid the bounty; the
    /// amount is returned. If it returns `true`, or fails, the claim fails.
    ///
    /// The caller pays the gas of everything the claim runs, and in native tokens on an allowance,
    /// the item fee for the breach and the record of the copy it broke, and the terms'
    /// `sandbox_funds` to each contract the claim deploys. A claim that fails costs only its gas.
    pub fn claim(&mut self, exploit: ContractHash<ExploitClient>, salt: SHA256Hash) -> i128 {
        let terms = self.load();
        self.ensure_standing();
        let codes = self.system();
        let hunter = get_caller();
        let digest = commitment(&get_current_address(), &hunter, &exploit, &salt);
        // The commitment must come from an earlier block: before anyone could have seen the
        // exploit. One made earlier in this same transaction is there, so check the block.
        ensure(
            self.committed(digest)
                .is_some_and(|made| made < get_block_height().into_inner()),
            TripwireError::NotCommitted,
        );

        // A fresh copy of everything, at addresses only this claim deploys to.
        let mut system = System::new();
        for (slot, code) in (0..).zip(&codes) {
            let part = deploy_contract(sandbox_nonce(&digest, slot).as_hash(), code);
            Self::fund_sandbox(&terms, &hunter, &part);
            // `Codes` and `System` have the same capacity.
            let _ = system.push(part);
        }
        let harness = terms.harness.deploy(&sandbox_nonce(&digest, HARNESS_SLOT));
        Self::fund_sandbox(&terms, &hunter, harness.address());
        let attacker = exploit.deploy(&sandbox_nonce(&digest, EXPLOIT_SLOT));
        Self::fund_sandbox(&terms, &hunter, attacker.address());

        harness.client().setup(&system, attacker.address());
        // The runtime refuses reentrant calls, so the exploit cannot call this tripwire, or the
        // vault's own guard, while it runs.
        attacker.client().run(&system);

        // The check gets the terms' gas, whatever the exploit left: an exploit cannot win by
        // starving it. And only `false` trips: a check that fails says nothing about the system.
        ensure(
            stats::gas_remaining() >= terms.check_gas + RESERVE_GAS,
            TripwireError::OutOfGas,
        );
        let held = harness
            .client()
            .with_gas_limit(terms.check_gas)
            .map_exceptions(|_| ())
            .try_holds();
        match held {
            Ok(false) => {}
            Ok(true) => throw(TripwireError::Holds),
            Err(_) => throw(TripwireError::CheckFailed),
        }

        // Exclusive, so that of two claims in one block, which both found the tripwire standing,
        // one lands.
        self.breach.set_exclusive(&Breach {
            hunter,
            exploit,
            harness: harness.into_address(),
            attacker: attacker.into_address(),
            tripped_at: get_block_timepoint(),
        });
        self.wreck.set(&system);
        Self::charge(&terms, &hunter, 2);
        let paid = self.pay_out(&terms, &hunter);
        log_event(&Breached {
            hunter,
            exploit,
            paid,
        });
        paid
    }

    /// Pay the hunter whatever reached the bounty in the block the tripwire tripped, after the
    /// claim had read it. Anyone may call it, since it only ever pays the hunter. Returns the
    /// amount.
    pub fn collect(&mut self) -> i128 {
        let terms = self.load();
        let breach = self.breach().or_throw(TripwireError::NotTripped);
        let amount = self.pay_out(&terms, &breach.hunter);
        if amount > 0 {
            log_event(&Collected {
                hunter: breach.hunter,
                amount,
            });
        }
        amount
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    /// The code the tripwire covers: one hash for each contract of the system under test.
    pub fn system(&self) -> Codes {
        self.load();
        self.system.get()
    }

    /// Whether an exploit has broken the system. Contracts running its code read this, as of
    /// their block's start.
    pub fn tripped(&self) -> bool {
        self.breach.try_get().none_if_missing().is_some()
    }

    pub fn breach(&self) -> Option<Breach> {
        self.breach.try_get().none_if_missing()
    }

    /// The copy of the system the exploit broke, if one did.
    pub fn wreck(&self) -> Option<System> {
        self.wreck.try_get().none_if_missing()
    }

    /// What the bounty holds, as of this block's start.
    pub fn pot(&self) -> i128 {
        self.pot.get()
    }

    /// What `funder` has put in the bounty and not taken back.
    pub fn pledge(&self, funder: ContractAddress) -> i128 {
        self.pledges.at(&funder).get()
    }

    /// When `funder`, who gave notice, may withdraw.
    pub fn notice(&self, funder: ContractAddress) -> Option<TimePoint> {
        self.notices.at(&funder).try_get().none_if_missing()
    }

    /// The height of the block `commitment` was made in, if it was.
    pub fn committed(&self, commitment: SHA256Hash) -> Option<i64> {
        self.commitments
            .at(&commitment)
            .try_get()
            .none_if_missing()
            .map(i64::from_be_bytes)
    }
}
