use crate::serum::{self, MAX_OPTIONS, Totals};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::storage::{Array, Balance, Map, NNInt, Node, Value};
use thruput_sdk::*;

/// The most panelists a survey can have. It bounds the arithmetic: with a bond under
/// [`MAX_BOND`], a stake fits in 128 bits.
pub const MAX_PANEL: u32 = 256;

/// The largest bond a survey can ask for, in native token units.
pub const MAX_BOND: i128 = 1 << 80;

/// The largest reward a survey can offer, in native token units.
pub const MAX_REWARD: i128 = 1 << 100;

pub type Question = heapless::String<200>;
pub type Label = heapless::String<40>;
pub type Options = VecM<Label, MAX_OPTIONS>;
pub type Panel = VecM<ContractAddress, MAX_PANEL>;
pub type Prediction = VecM<u32, MAX_OPTIONS>;

const OPTIONS: usize = MAX_OPTIONS as usize;

/// What a survey asks, what it costs to answer, and when.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Terms {
    pub question: Question,
    /// Two to eight answers, each named, no two alike.
    pub options: Options,
    /// Native tokens each panelist stakes when they commit, and is paid back from: their bond,
    /// plus or minus their truth serum stake. See [`serum::stake`].
    pub bond: i128,
    /// Native tokens the creator puts up, shared equally among those who reveal.
    pub reward: i128,
    /// Commitments are taken until here, and reveals from here.
    pub reveals_from: TimePoint,
    /// Reveals are taken until here. From here, the tally is final, and panelists claim.
    pub closes_at: TimePoint,
}

/// A survey, as stored.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Survey {
    pub creator: ContractAddress,
    pub panel_size: u32,
    pub terms: Terms,
}

/// A panelist's answer, and their prediction of how the panel answers: a share for each option,
/// in basis points. See [`serum::is_valid`].
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Response {
    pub answer: u32,
    pub prediction: Prediction,
}

/// Where a panelist is in a survey. One item for each panelist, from commit to claim.
#[contract_type]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub enum Entry {
    /// Committed to a response, sealed: see [`commitment`].
    Committed(SHA256Hash) = 0,
    /// Revealed it, and it counts.
    Revealed(Response) = 1,
    /// Revealed it, and was paid.
    Claimed(Response) = 2,
}

/// A survey's tally: how many committed and revealed, how many gave each answer, and the total
/// surprisal the panel's predictions gave each option. See [`serum::Totals`].
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct TallyView {
    pub committed: i128,
    pub revealed: i128,
    pub counts: [i128; OPTIONS],
    pub surprisal: [i128; OPTIONS],
}

/// The network's storage prices, in native tokens: `item` for each item stored, and `per_byte`
/// for each byte of a stored value. Read them from the network's cost model
/// (`baseDataItemCost` and `bytestringCostPerByte`) when the contract starts.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "riscv32"), derive(Debug))]
pub struct Prices {
    pub item: u64,
    pub per_byte: u32,
}

/// The most bytes a stored [`Survey`] takes: every text at its longest.
pub const SURVEY_BYTES: u32 = 600;

/// The most bytes a stored [`Entry`] takes: a commitment.
pub const ENTRY_BYTES: u32 = 33;

/// The bytes of a stored flag: a panel membership, or a reclaim.
pub const FLAG_BYTES: u32 = 1;

impl Prices {
    /// What storing one item of up to `bytes` bytes costs.
    pub fn item(&self, bytes: u32) -> i128 {
        i128::from(self.item) + i128::from(self.per_byte) * i128::from(bytes)
    }

    /// What a creator pays to store a survey with `options` options and `panel` panelists: the
    /// survey, a flag for each panelist, the tally's two counts and two sums for each option, and
    /// a flag for a reclaim.
    pub fn creation(&self, options: u32, panel: u32) -> i128 {
        let tally = 2 + 2 * i128::from(options);
        self.item(SURVEY_BYTES)
            + i128::from(panel) * self.item(FLAG_BYTES)
            + tally * self.item(0)
            + self.item(FLAG_BYTES)
    }

    /// What a panelist pays to store their entry, besides their bond.
    pub fn entry(&self) -> i128 {
        self.item(ENTRY_BYTES)
    }
}

#[contract_exception]
pub enum HunchError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    /// The question or an option is blank, two options are alike, there are fewer than two
    /// options, the bond or reward is out of range, or the times are not in order, starting after
    /// now.
    InvalidTerms = 3,
    /// The panel is empty, or names someone twice.
    InvalidPanel = 4,
    NoSuchSurvey = 5,
    /// The caller is not on the survey's panel.
    NotOnPanel = 6,
    /// The survey no longer takes commitments.
    CommitsClosed = 7,
    /// The caller has committed to this survey already.
    AlreadyCommitted = 8,
    /// The survey does not take reveals now.
    NotRevealing = 9,
    /// The caller has no commitment waiting to be revealed.
    NotCommitted = 10,
    /// The response and salt are not what the caller committed to.
    WrongReveal = 11,
    /// The answer is not one of the options, or the prediction does not give each option at
    /// least one basis point and all of them `BASIS`.
    InvalidResponse = 12,
    /// The survey is still taking reveals.
    NotClosed = 13,
    /// The caller has no revealed response to claim for.
    NotRevealed = 14,
    /// Only the survey's creator reclaims.
    NotCreator = 15,
    /// Somebody revealed, so the pot is theirs; or it was reclaimed already.
    NothingToReclaim = 16,
}

#[derive(Event, Clone, Debug)]
pub struct SurveyCreated {
    #[topic]
    pub id: u64,
    #[topic]
    pub creator: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct Committed {
    #[topic]
    pub id: u64,
    #[topic]
    pub panelist: ContractAddress,
}

#[derive(Event, Clone, Debug)]
pub struct Revealed {
    #[topic]
    pub id: u64,
    #[topic]
    pub panelist: ContractAddress,
    pub answer: u32,
}

#[derive(Event, Clone, Debug)]
pub struct Claimed {
    #[topic]
    pub id: u64,
    #[topic]
    pub panelist: ContractAddress,
    pub payout: i128,
}

#[derive(Event, Clone, Debug)]
pub struct Reclaimed {
    #[topic]
    pub id: u64,
    pub amount: i128,
}

/// Tags a commitment.
pub const COMMITMENT_DOMAIN: &[u8] = b"thruput-examples/hunch/commitment";

/// What a panelist commits to: SHA-256 of [`COMMITMENT_DOMAIN`], then the contract's address,
/// the survey as 8 big-endian bytes, the panelist's address, the answer, the number of shares in
/// the prediction and each share, as 4 big-endian bytes each, and the salt.
///
/// The commitment names its panelist, so nobody can copy another's and reveal it as their own.
/// The salt must be 32 random bytes, kept until the reveal: the answers are few, and anyone could
/// try them all against a commitment without one.
pub fn commitment(
    hunch: &ContractAddress,
    id: u64,
    panelist: &ContractAddress,
    response: &Response,
    salt: &SHA256Hash,
) -> SHA256Hash {
    // A prediction has at most `OPTIONS` shares: `Prediction` is bounded to that many.
    let count = response.prediction.len();
    let mut shares = [0u8; 4 * OPTIONS];
    for (i, share) in response.prediction.iter().enumerate() {
        shares[4 * i..4 * (i + 1)].copy_from_slice(&share.to_be_bytes());
    }
    sha256(&[
        COMMITMENT_DOMAIN,
        hunch.as_ref(),
        &id.to_be_bytes(),
        panelist.as_ref(),
        &response.answer.to_be_bytes(),
        &(response.prediction.len() as u32).to_be_bytes(),
        &shares[..4 * count],
        &**salt,
    ])
}

// SHA-256 of `parts`, one after another: the runtime's in the guest, and the `sha2` crate's on the
// host, so a client off the chain computes the same commitment.
fn sha256(parts: &[&[u8]]) -> SHA256Hash {
    #[cfg(target_arch = "riscv32")]
    {
        let mut hasher = thruput_sdk::Hasher::new();
        for part in parts {
            hasher.update(part);
        }
        hasher.finish()
    }
    #[cfg(not(target_arch = "riscv32"))]
    {
        use sha2::Digest;
        let mut hasher = sha2::Sha256::new();
        for part in parts {
            hasher.update(part);
        }
        SHA256Hash::from(<[u8; 32]>::from(hasher.finalize()))
    }
}

// A survey's tally. Reveals only add to it, and additions merge, so a whole panel can reveal in
// one block.
#[thruput_sdk::storage]
pub struct Tally {
    committed: Balance,
    revealed: Balance,
    counts: Array<Balance, OPTIONS>,
    surprisal: Array<Balance, OPTIONS>,
}

/// Surveys that find the panel's surprisingly popular answer, and pay honest answers.
///
/// A creator asks a panel a question with a few answers, and puts up a reward. Each panelist
/// commits to an answer and a prediction of how the panel will answer, staking a bond. Then each
/// reveals. The answer more popular than the panel predicted is the survey's verdict, and the
/// bonds are paid back plus or minus each panelist's truth serum score: see [`serum`].
#[thruput_sdk::storage]
pub struct Hunch {
    prices: Value<Prices>,
    // Creation is deliberately serialized, as in Voting. Panelists never write this counter.
    survey_count: NNInt,
    surveys: Map<u64, Value<Survey>>,
    panels: Map<u64, Map<ContractAddress, Value<bool>>>,
    entries: Map<u64, Map<ContractAddress, Value<Entry>>>,
    tallies: Map<u64, Node<Tally>>,
    reclaimed: Map<u64, Value<bool>>,
}

impl Hunch {
    fn load_prices(&self) -> Prices {
        self.prices
            .try_get()
            .none_if_missing()
            .or_throw(HunchError::NotInitialized)
    }

    fn load(&self, id: u64) -> Survey {
        self.surveys
            .at(&id)
            .try_get()
            .none_if_missing()
            .or_throw(HunchError::NoSuchSurvey)
    }

    fn entry_of(&self, id: u64, panelist: &ContractAddress) -> Option<Entry> {
        self.entries
            .at(&id)
            .at(panelist)
            .try_get()
            .none_if_missing()
    }

    fn valid(terms: &Terms) -> bool {
        let options = &terms.options;
        !terms.question.trim().is_empty()
            && (2..=OPTIONS).contains(&options.len())
            && options.iter().enumerate().all(|(i, label)| {
                !label.trim().is_empty()
                    && !options[..i]
                        .iter()
                        .any(|other| other.trim() == label.trim())
            })
            && 0 < terms.bond
            && terms.bond <= MAX_BOND
            && 0 <= terms.reward
            && terms.reward <= MAX_REWARD
            && get_block_timepoint() < terms.reveals_from
            && terms.reveals_from < terms.closes_at
    }

    fn tally_of(&self, id: u64) -> TallyView {
        let tally = self.tallies.at(&id);
        TallyView {
            committed: tally.committed.get(),
            revealed: tally.revealed.get(),
            counts: core::array::from_fn(|k| tally.counts.at(k as u32).get()),
            surprisal: core::array::from_fn(|k| tally.surprisal.at(k as u32).get()),
        }
    }

    fn totals(survey: &Survey, tally: &TallyView) -> Totals {
        Totals {
            options: survey.terms.options.len(),
            counts: tally.counts,
            surprisal: tally.surprisal,
        }
    }

    // What `response` is paid once the survey has closed: the bond back, plus or minus the stake,
    // plus an equal share of the reward and of the bonds nobody revealed against.
    fn payout_of(survey: &Survey, tally: &TallyView, response: &Response) -> i128 {
        let bond = survey.terms.bond;
        let totals = Self::totals(survey, tally);
        let stake = serum::stake(bond, &totals, response.answer, &response.prediction);
        let forfeited = (tally.committed - tally.revealed) * bond;
        let share = (survey.terms.reward + forfeited) / tally.revealed;
        bond + stake + share
    }

    fn closed(survey: &Survey) -> bool {
        survey.terms.closes_at <= get_block_timepoint()
    }

    // Take `amount` native tokens from `payer`, on an allowance.
    fn collect(payer: &ContractAddress, amount: i128) {
        if amount > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer_from(
                payer,
                &get_current_address(),
                amount,
            );
        }
    }

    fn pay(payee: &ContractAddress, amount: i128) {
        if amount > 0 {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(payee, amount);
        }
    }
}

#[contract(
    throws(HunchError, thruput_erc20_if::ERC20Error),
    emits(SurveyCreated, Committed, Revealed, Claimed, Reclaimed)
)]
impl Hunch {
    /// Start the contract with the network's storage prices. Call it in the transaction that
    /// deploys the contract.
    pub fn initialize(&mut self, prices: Prices) {
        ensure(
            self.prices.try_get().none_if_missing().is_none(),
            HunchError::AlreadyInitialized,
        );
        self.prices.set_exclusive(&prices);
        // The counter is the contract's own item: written here, so the deployer pays for it, and
        // surveys pay only for what each adds.
        self.survey_count.set(0);
    }

    /// Ask `panel` a question, and return the survey's id. The caller puts up the reward and
    /// pays for what the survey stores, in native tokens, on an allowance: see
    /// [`Prices::creation`].
    pub fn create(&mut self, terms: Terms, panel: Panel) -> u64 {
        let prices = self.load_prices();
        ensure(Self::valid(&terms), HunchError::InvalidTerms);
        ensure(!panel.is_empty(), HunchError::InvalidPanel);

        let id = self.count();
        self.survey_count.set(i128::from(id) + 1);
        let creator = get_caller();
        let mut members = self.panels.at_mut(&id);
        for member in panel.iter() {
            let mut slot = members.at_mut(member);
            ensure(
                slot.try_get().none_if_missing().is_none(),
                HunchError::InvalidPanel,
            );
            slot.set_exclusive(&true);
        }
        let options = terms.options.len() as u32;
        let panel_size = panel.len() as u32;
        let reward = terms.reward;
        self.surveys.at_mut(&id).set_exclusive(&Survey {
            creator,
            panel_size,
            terms,
        });

        Self::collect(&creator, reward + prices.creation(options, panel_size));
        log_event(&SurveyCreated { id, creator });
        id
    }

    /// Commit to a response, sealed: see [`commitment`]. Only panelists commit, once each, before
    /// the reveals begin. The caller stakes the bond and pays for their entry, in native tokens,
    /// on an allowance.
    pub fn commit(&mut self, id: u64, sealed: SHA256Hash) {
        let survey = self.load(id);
        ensure(
            get_block_timepoint() < survey.terms.reveals_from,
            HunchError::CommitsClosed,
        );
        let panelist = get_caller();
        ensure(self.is_on_panel(id, panelist), HunchError::NotOnPanel);
        ensure(
            self.entry_of(id, &panelist).is_none(),
            HunchError::AlreadyCommitted,
        );
        // Exclusive, so that of two commitments from one panelist in one block, one lands.
        self.entries
            .at_mut(&id)
            .at_mut(&panelist)
            .set_exclusive(&Entry::Committed(sealed));

        let prices = self.load_prices();
        Self::collect(&panelist, survey.terms.bond + prices.entry());
        self.tallies.at_mut(&id).committed.lazy_increase(1);
        log_event(&Committed { id, panelist });
    }

    /// Reveal the response the caller committed to, with its salt. It counts in the tally from
    /// the next block.
    pub fn reveal(&mut self, id: u64, response: Response, salt: SHA256Hash) {
        let survey = self.load(id);
        let now = get_block_timepoint();
        ensure(
            survey.terms.reveals_from <= now && now < survey.terms.closes_at,
            HunchError::NotRevealing,
        );
        let panelist = get_caller();
        let Some(Entry::Committed(sealed)) = self.entry_of(id, &panelist) else {
            throw(HunchError::NotCommitted)
        };
        ensure(
            sealed == commitment(&get_current_address(), id, &panelist, &response, &salt),
            HunchError::WrongReveal,
        );
        ensure(
            serum::is_valid(
                survey.terms.options.len(),
                response.answer,
                &response.prediction,
            ),
            HunchError::InvalidResponse,
        );
        let answer = response.answer;
        // Exclusive, so that of two reveals in one block, one lands, and the response counts
        // once.
        self.entries
            .at_mut(&id)
            .at_mut(&panelist)
            .set_exclusive(&Entry::Revealed(response.clone()));

        // Additions merge: any number of reveals in a block add to the same tally.
        let mut tally = self.tallies.at_mut(&id);
        tally.revealed.lazy_increase(1);
        tally.counts.at_mut(answer).lazy_increase(1);
        for (k, &share) in response.prediction.iter().enumerate() {
            tally
                .surprisal
                .at_mut(k as u32)
                .lazy_increase(serum::surprisal(share));
        }
        log_event(&Revealed {
            id,
            panelist,
            answer,
        });
    }

    /// Once the survey has closed, pay the caller for their revealed response, and return what
    /// was paid: see [`HunchClient::payout`].
    pub fn claim(&mut self, id: u64) -> i128 {
        let survey = self.load(id);
        ensure(Self::closed(&survey), HunchError::NotClosed);
        let panelist = get_caller();
        let Some(Entry::Revealed(response)) = self.entry_of(id, &panelist) else {
            throw(HunchError::NotRevealed)
        };
        // Exclusive, so that of two claims in one block, one lands.
        self.entries
            .at_mut(&id)
            .at_mut(&panelist)
            .set_exclusive(&Entry::Claimed(response.clone()));

        let payout = Self::payout_of(&survey, &self.tally_of(id), &response);
        Self::pay(&panelist, payout);
        log_event(&Claimed {
            id,
            panelist,
            payout,
        });
        payout
    }

    /// Once a survey nobody revealed in has closed, return its reward and any bonds to its
    /// creator, and return the amount. Where anyone revealed, the pot is theirs.
    pub fn reclaim(&mut self, id: u64) -> i128 {
        let survey = self.load(id);
        ensure(Self::closed(&survey), HunchError::NotClosed);
        ensure(survey.creator == get_caller(), HunchError::NotCreator);
        let tally = self.tally_of(id);
        let mut flag = self.reclaimed.at_mut(&id);
        ensure(
            tally.revealed == 0 && flag.try_get().none_if_missing().is_none(),
            HunchError::NothingToReclaim,
        );
        // Exclusive, so that of two reclaims in one block, one lands.
        flag.set_exclusive(&true);
        let amount = survey.terms.reward + tally.committed * survey.terms.bond;
        Self::pay(&survey.creator, amount);
        log_event(&Reclaimed { id, amount });
        amount
    }

    pub fn prices(&self) -> Prices {
        self.load_prices()
    }

    /// How many surveys there are. Their ids run from zero.
    pub fn count(&self) -> u64 {
        self.survey_count.try_get().none_if_missing().unwrap_or(0) as u64
    }

    pub fn survey(&self, id: u64) -> Survey {
        self.load(id)
    }

    pub fn is_on_panel(&self, id: u64, who: ContractAddress) -> bool {
        self.panels
            .at(&id)
            .at(&who)
            .try_get()
            .none_if_missing()
            .is_some()
    }

    /// Where `panelist` is in the survey, or `None` if they have not committed.
    pub fn entry(&self, id: u64, panelist: ContractAddress) -> Option<Entry> {
        self.entry_of(id, &panelist)
    }

    /// The tally as of this block's start. While reveals are open, anyone can watch it.
    pub fn tally(&self, id: u64) -> TallyView {
        self.load(id);
        self.tally_of(id)
    }

    /// The survey's surprisingly popular answer, once it has closed: the option that was more
    /// popular than the panel predicted, by the most. `None` if nobody revealed, or if two
    /// options tie.
    pub fn verdict(&self, id: u64) -> Option<u32> {
        let survey = self.load(id);
        ensure(Self::closed(&survey), HunchError::NotClosed);
        Self::totals(&survey, &self.tally_of(id)).surprisingly_popular()
    }

    /// What [`claim`](HunchClient::claim) pays, or paid, `panelist`, once the survey has closed.
    pub fn payout(&self, id: u64, panelist: ContractAddress) -> i128 {
        let survey = self.load(id);
        ensure(Self::closed(&survey), HunchError::NotClosed);
        let (Some(Entry::Revealed(response)) | Some(Entry::Claimed(response))) =
            self.entry_of(id, &panelist)
        else {
            throw(HunchError::NotRevealed)
        };
        Self::payout_of(&survey, &self.tally_of(id), &response)
    }
}
