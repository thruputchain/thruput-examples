use crate::market::{self, Market, ONE, PPM};
use alloc::vec::Vec;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::crypto::sha256;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Map, Value};
use thruput_sdk::*;

/// The most members a divvy splits among.
pub const MAX_MEMBERS: usize = market::MAX_BUYERS;

/// The most tokens a divvy holds.
pub const MAX_TOKENS: usize = market::MAX_GOODS;

/// Gas to give [`DivvyClient::settle`]: about twice what the costliest settlement takes in the RV32
/// guest. See `tests/test_rv32.rs`.
pub const SETTLE_GAS: u64 = 300_000_000;

/// The members, each with their shares.
pub type Members = VecM<Member, { MAX_MEMBERS as u32 }>;

/// The tokens in the pot.
pub type Tokens = VecM<Address<ERC20Client>, { MAX_TOKENS as u32 }>;

/// A member's value for each token, in the order of [`Terms::tokens`]: the whole pot of it. Only
/// the ratios matter.
pub type Report = VecM<u32, { MAX_TOKENS as u32 }>;

/// A member's part of each token, in parts of [`ONE`], in the order of [`Terms::tokens`].
pub type Fractions = VecM<u64, { MAX_TOKENS as u32 }>;

/// An amount of each token, in the order of [`Terms::tokens`].
pub type Amounts = VecM<i128, { MAX_TOKENS as u32 }>;

/// A total of each token over a divvy's life, in the order of [`Terms::tokens`]. Tokens may pass
/// through a divvy again and again, so a total has 256 bits, and outgrows no token.
pub type Totals = VecM<U256, { MAX_TOKENS as u32 }>;

#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Member {
    pub address: ContractAddress,
    /// The member's budget in the market, and their part of a pro-rata split: `shares` of the
    /// members' total.
    pub shares: u32,
}

/// How a divvy runs. Fixed when it starts.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    pub members: Members,
    pub tokens: Tokens,
    /// Members commit to their reports before this.
    pub reports_close: TimePoint,
    /// Members reveal their reports from `reports_close` until this. Then anyone settles.
    pub reveals_close: TimePoint,
}

/// A member's part of each token, and what they have been paid of it.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Account {
    pub fractions: Fractions,
    pub claimed: Totals,
}

/// What settling found.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Outcome {
    /// The members who revealed a report, and so took part in the market. The others are split
    /// pro-rata.
    pub buyers: u32,
    /// The rounds of proportional response the market ran.
    pub rounds: u32,
    /// The worst envy among the buyers, by their reports, in parts per million: see
    /// [`Market::worst_envy_ppm`].
    pub worst_envy_ppm: u64,
    /// The smallest share any buyer got of what pro-rata would give them, by their report, in
    /// parts per million: see [`Market::worst_share_ppm`]. A million is exactly pro-rata.
    pub worst_share_ppm: u64,
}

#[contract_exception]
pub enum DivvyError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The terms are not ones a divvy can run on: see `initialize`.
    InvalidTerms = 3,
    NotMember = 4,
    /// Reports have closed: commitments are fixed.
    ReportsClosed = 5,
    /// Reveals are taken only between the close of reports and the close of reveals.
    NotRevealing = 6,
    /// No commitment from this member.
    NotCommitted = 7,
    /// The report and salt are not what the member committed to.
    WrongReveal = 8,
    /// A report has a value for each token, and not all of them are zero.
    InvalidReport = 9,
    AlreadyRevealed = 10,
    /// Reveals are still open.
    RevealsOpen = 11,
    AlreadySettled = 12,
    NotSettled = 13,
}

#[derive(Event, Clone, Debug)]
pub struct Committed {
    #[topic]
    pub member: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct Revealed {
    #[topic]
    pub member: ContractAddress,
    pub report: Report,
}

/// See [`Outcome`].
#[derive(Event, Clone, Debug)]
pub struct Settled {
    pub buyers: u32,
    pub rounds: u32,
    pub worst_envy_ppm: u64,
    pub worst_share_ppm: u64,
}

#[derive(Event, Clone, Debug)]
pub struct Claimed {
    #[topic]
    pub member: ContractAddress,
    #[topic]
    pub token: ContractAddress,
    pub amount: i128,
}

/// Tags a commitment as one to a report to a divvy of this contract.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/divvy/commitment";

/// What a member commits to before reports close: the SHA-256 of [`COMMITMENT_DOMAIN`], the
/// divvy's address, the member's address and the salt, 32 bytes each, then each value of the
/// report as 4 bytes, big-endian.
///
/// The commitment names the member, so nobody else can reveal it, and the salt keeps the report
/// from being found by trying likely ones against it.
pub fn commitment(
    divvy: &ContractAddress,
    member: &ContractAddress,
    salt: &SHA256Hash,
    report: &Report,
) -> SHA256Hash {
    const REPORT_AT: usize = COMMITMENT_DOMAIN.len() + 3 * 32;
    let mut bytes = [0u8; REPORT_AT + 4 * MAX_TOKENS];
    bytes[..COMMITMENT_DOMAIN.len()].copy_from_slice(COMMITMENT_DOMAIN);
    for (i, field) in [divvy.as_ref(), member.as_ref(), &**salt]
        .iter()
        .enumerate()
    {
        let at = COMMITMENT_DOMAIN.len() + 32 * i;
        bytes[at..at + 32].copy_from_slice(field);
    }
    for (i, value) in report.iter().enumerate() {
        let at = REPORT_AT + 4 * i;
        bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }
    sha256(&bytes[..REPORT_AT + 4 * report.len()])
}

/// The most bytes each kind of item a divvy stores can hold, with [`MAX_MEMBERS`] members and
/// [`MAX_TOKENS`] tokens: its terms, a commitment, a report, an account, and the outcome. An
/// integer is stored in as few bytes as it needs, so most items are smaller. A test pins each.
pub const TERMS_BYTES: u32 = 1_460;
pub const COMMITMENT_BYTES: u32 = 32;
pub const REPORT_BYTES: u32 = 41;
pub const ACCOUNT_BYTES: u32 = 330;
pub const OUTCOME_BYTES: u32 = 28;

/// The native tokens that pay for everything a divvy with `members` members stores, at the
/// network's prices: its terms and outcome, and a commitment, a report and an account for each
/// member. The founder sends the divvy this much before it starts, and nobody else pays for
/// storage.
///
/// `base` is `baseDataItemCost`, and `per_byte` is `bytestringCostPerByte`, in the RPC's storage
/// costs.
pub fn storage_needed(members: u32, base: u64, per_byte: u32) -> i128 {
    let item = |bytes: u32| i128::from(base) + i128::from(per_byte) * i128::from(bytes);
    item(TERMS_BYTES)
        + item(OUTCOME_BYTES)
        + i128::from(members) * (item(COMMITMENT_BYTES) + item(REPORT_BYTES) + item(ACCOUNT_BYTES))
}

/// A pot of tokens, split among members by a market each member has a budget in, so that nobody
/// envies anybody's part. See the crate README.
///
/// A divvy runs in three steps:
///
/// 1. **Reports.** Before reports close, each member commits to a report: their value for each
///    token. The pot is whatever the divvy holds; anyone may add to it with a plain transfer.
/// 2. **Reveals.** Until reveals close, each member reveals the report they committed to. A
///    member who does not is split pro-rata, and the market splits the rest.
/// 3. **Settling and claims.** Then anyone settles, once: the contract clears the market and
///    writes each member's part of each token. Each member claims their part of everything the
///    divvy has received of each token, as often as they like: tokens that arrive later are split
///    in the same parts.
#[thruput_sdk::storage]
pub struct Divvy {
    terms: Value<Terms>,
    commitments: Map<ContractAddress, Value<SHA256Hash>>,
    reports: Map<ContractAddress, Value<Report>>,
    outcome: Value<Outcome>,
    // Each member's fractions, and what they have been paid. A claim writes only its member's.
    accounts: Map<ContractAddress, Value<Account>>,
}

impl Divvy {
    fn load(&self) -> Terms {
        self.terms
            .try_get()
            .none_if_missing()
            .or_throw(DivvyError::NotInitialized)
    }

    fn valid(terms: &Terms) -> bool {
        let usable = |address: &ContractAddress| {
            *address != ContractAddress::default() && *address != get_current_address()
        };
        let members = &terms.members;
        let tokens = &terms.tokens;
        !members.is_empty()
            && !tokens.is_empty()
            && members.iter().enumerate().all(|(i, member)| {
                usable(&member.address)
                    && member.shares > 0
                    && members[..i].iter().all(|m| m.address != member.address)
            })
            && tokens.iter().enumerate().all(|(i, token)| {
                // The divvy pays for its storage in native tokens, so they are not in the pot.
                usable(token) && **token != ADDRESS_NATIVE_TOKEN && !tokens[..i].contains(token)
            })
            && get_block_timepoint() < terms.reports_close
            && terms.reports_close < terms.reveals_close
    }

    fn ensure_member(terms: &Terms, address: &ContractAddress) {
        ensure(
            terms
                .members
                .iter()
                .any(|member| member.address == *address),
            DivvyError::NotMember,
        );
    }

    fn settled(&self) -> Option<Outcome> {
        self.outcome.try_get().none_if_missing()
    }

    // `member`'s account, and what they are owed of each token now: their fraction of everything
    // the divvy has received of it, less what they have been paid.
    //
    // What the divvy has received is what it holds, and what every member has been paid. So this
    // reads every member's account, as the block began: a claim writes only its own, and claims by
    // different members land in one block.
    fn owed_on(&self, terms: &Terms, member: &ContractAddress) -> (Account, Amounts) {
        let mut paid = [U256::ZERO; MAX_TOKENS];
        let mut own = None;
        for each in terms.members.iter() {
            let account = self.accounts.at(&each.address).get();
            for (total, claimed) in paid.iter_mut().zip(account.claimed.iter()) {
                *total = total.saturating_add(*claimed);
            }
            if each.address == *member {
                own = Some(account);
            }
        }
        let account = own.or_throw(DivvyError::NotMember);

        let divvy = get_current_address();
        let mut owed = Vec::with_capacity(terms.tokens.len());
        for (index, token) in terms.tokens.iter().enumerate() {
            // A token that cannot say what the divvy holds owes nothing now, and holds up no other.
            let held = token
                .client()
                .try_get_balance_of(&divvy)
                .unwrap_or(0)
                .max(0);
            let received = U256::from(held as u128).saturating_add(paid[index]);
            let due = U256::mul_div(
                received,
                U256::from_u64(account.fractions[index]),
                U256::from_u64(ONE),
            );
            // The fractions of a token sum to at most one, so what a member is due never exceeds
            // what they have been paid and what the divvy holds. The `min` keeps that obvious, and
            // keeps the amount within an `i128`.
            let unpaid = due.saturating_sub(account.claimed[index]);
            owed.push(u128::try_from(unpaid.min(U256::from(held as u128))).unwrap_or(0) as i128);
        }
        (account, VecM(owed))
    }
}

#[contract(throws(DivvyError), emits(Committed, Revealed, Settled, Claimed))]
impl Divvy {
    /// Start the divvy. Call it in the transaction that deploys the contract.
    ///
    /// There are 1 to [`MAX_MEMBERS`] members, at distinct addresses, each with at least one
    /// share; 1 to [`MAX_TOKENS`] distinct tokens, none of them this contract or the native token;
    /// and reports close after this block, and reveals after that.
    ///
    /// On a network that prices storage, send the contract's address [`storage_needed`] native
    /// tokens before deploying it.
    pub fn initialize(&mut self, terms: Terms) {
        ensure(
            self.terms.try_get().none_if_missing().is_none(),
            DivvyError::AlreadyInitialized,
        );
        ensure(Self::valid(&terms), DivvyError::InvalidTerms);
        self.terms.set_exclusive(&terms);
    }

    /// Commit to a report, before reports close: see [`commitment`]. A member may commit again,
    /// and the last commitment stands.
    pub fn commit(&mut self, commitment: SHA256Hash) {
        let terms = self.load();
        ensure(
            get_block_timepoint() < terms.reports_close,
            DivvyError::ReportsClosed,
        );
        let member = get_caller();
        Self::ensure_member(&terms, &member);
        self.commitments.at_mut(&member).set(&commitment);
        log_event(&Committed { member });
    }

    /// Reveal the report the caller committed to, and the salt, between the close of reports and
    /// the close of reveals.
    pub fn reveal(&mut self, report: Report, salt: SHA256Hash) {
        let terms = self.load();
        let now = get_block_timepoint();
        ensure(
            terms.reports_close <= now && now < terms.reveals_close,
            DivvyError::NotRevealing,
        );
        let member = get_caller();
        Self::ensure_member(&terms, &member);
        ensure(
            report.len() == terms.tokens.len() && report.iter().any(|value| *value > 0),
            DivvyError::InvalidReport,
        );
        let committed = self
            .commitments
            .at(&member)
            .try_get()
            .none_if_missing()
            .or_throw(DivvyError::NotCommitted);
        ensure(
            commitment(&get_current_address(), &member, &salt, &report) == committed,
            DivvyError::WrongReveal,
        );
        let mut entry = self.reports.at_mut(&member);
        ensure(
            entry.try_get().none_if_missing().is_none(),
            DivvyError::AlreadyRevealed,
        );
        // Exclusive, so that of two reveals in one block, which both found none, one lands.
        entry.set_exclusive(&report);
        log_event(&Revealed { member, report });
    }

    /// Once reveals close, clear the market and write each member's part of each token. Anyone
    /// may call it, once. Give it [`SETTLE_GAS`].
    ///
    /// Each member who revealed a report is a buyer, with their shares as their budget. A member
    /// who did not gets their pro-rata part of every token, and so does everybody of a token no
    /// buyer values. The buyers split the rest of each token.
    pub fn settle(&mut self) -> Outcome {
        let terms = self.load();
        ensure(
            get_block_timepoint() >= terms.reveals_close,
            DivvyError::RevealsOpen,
        );
        ensure(self.settled().is_none(), DivvyError::AlreadySettled);

        let tokens = terms.tokens.len();
        let mut market = Market::new(tokens);
        let mut buyer_of = [None; MAX_MEMBERS];
        let mut total_shares = 0u128;
        let mut buying_shares = 0u128;
        for (index, member) in terms.members.iter().enumerate() {
            total_shares += u128::from(member.shares);
            if let Some(report) = self.reports.at(&member.address).try_get().none_if_missing() {
                let mut values = [0; MAX_TOKENS];
                values[..tokens].copy_from_slice(&report);
                buyer_of[index] = Some(market.add(member.shares, &values));
                buying_shares += u128::from(member.shares);
            }
        }
        let rounds = if market.buyers() > 0 {
            market.clear()
        } else {
            0
        };

        for (index, member) in terms.members.iter().enumerate() {
            let pro_rata = (u128::from(member.shares) * u128::from(ONE) / total_shares) as u64;
            let fractions = (0..tokens).map(|token| match buyer_of[index] {
                // The buyers' part of the token, split by the market.
                Some(buyer) if market.price(token) > 0 => {
                    (u128::from(market.fraction(buyer, token)) * buying_shares / total_shares)
                        as u64
                }
                _ => pro_rata,
            });
            self.accounts.at_mut(&member.address).set(&Account {
                fractions: VecM(fractions.collect()),
                claimed: VecM(Vec::from_iter((0..tokens).map(|_| U256::ZERO))),
            });
        }

        // With no buyers, everybody is split pro-rata.
        let outcome = Outcome {
            buyers: market.buyers() as u32,
            rounds,
            worst_envy_ppm: market.worst_envy_ppm(),
            worst_share_ppm: if market.buyers() > 0 {
                market.worst_share_ppm()
            } else {
                PPM
            },
        };
        // Exclusive, so that of two settlements in one block, which both found none, one lands.
        self.outcome.set_exclusive(&outcome);
        log_event(&Settled {
            buyers: outcome.buyers,
            rounds: outcome.rounds,
            worst_envy_ppm: outcome.worst_envy_ppm,
            worst_share_ppm: outcome.worst_share_ppm,
        });
        outcome
    }

    /// Pay the caller, a member, what they are owed of each token: their part of everything the
    /// divvy has received of it, less what they have been paid. Returns what it paid of each.
    ///
    /// A token that refuses the transfer is skipped, and owes the member the same later.
    pub fn claim(&mut self) -> Amounts {
        let terms = self.load();
        ensure(self.settled().is_some(), DivvyError::NotSettled);
        let member = get_caller();
        Self::ensure_member(&terms, &member);
        let (mut account, mut paid) = self.owed_on(&terms, &member);

        // Record the payments before making them, so that a token that calls back into the divvy
        // finds nothing more owed. Exclusive, so that of two claims by one member in one block,
        // which both read the same account, one lands. Claims by different members write
        // different accounts.
        for (claimed, amount) in account.claimed.0.iter_mut().zip(paid.iter()) {
            *claimed += U256::from(*amount as u128);
        }
        self.accounts.at_mut(&member).set_exclusive(&account);

        let mut refused = false;
        for (index, token) in terms.tokens.iter().enumerate() {
            let amount = paid[index];
            if amount == 0 {
                continue;
            }
            if token.client().try_transfer(&member, amount).is_ok() {
                log_event(&Claimed {
                    member,
                    token: **token,
                    amount,
                });
            } else {
                account.claimed.0[index] -= U256::from(amount as u128);
                paid.0[index] = 0;
                refused = true;
            }
        }
        if refused {
            self.accounts.at_mut(&member).set_exclusive(&account);
        }
        paid
    }

    pub fn terms(&self) -> Terms {
        self.load()
    }

    /// A member's commitment, if they have made one.
    pub fn commitment_of(&self, member: ContractAddress) -> Option<SHA256Hash> {
        self.commitments.at(&member).try_get().none_if_missing()
    }

    /// A member's revealed report, if they have revealed one.
    pub fn report(&self, member: ContractAddress) -> Option<Report> {
        self.reports.at(&member).try_get().none_if_missing()
    }

    /// What settling found, once it has run.
    pub fn outcome(&self) -> Option<Outcome> {
        self.settled()
    }

    /// A member's part of each token and what they have been paid, once the divvy is settled.
    pub fn account(&self, member: ContractAddress) -> Option<Account> {
        self.accounts.at(&member).try_get().none_if_missing()
    }

    /// What a claim by `member` would pay of each token now. Nothing before settling.
    pub fn owed(&self, member: ContractAddress) -> Amounts {
        let terms = self.load();
        if self.settled().is_some() && terms.members.iter().any(|m| m.address == member) {
            self.owed_on(&terms, &member).1
        } else {
            VecM(terms.tokens.iter().map(|_| 0).collect())
        }
    }
}
