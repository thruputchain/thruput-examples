use std::collections::HashSet;

mod sale;
pub use sale::*;

pub use nft_launchpad::*;
use thruput_erc20_if::ERC20Client;
use thruput_erc165_if::ERC165Client;
use thruput_erc721_if::{ERC721Client, ERC721MetadataClient, MintEvent, TokenId, TokenMetadata};
use thruput_sdk::storage::{Keypath, Value};
pub use thruput_sdk::*;

pub const CREATOR: ContractAddress = ContractAddress::new([1; 32]);
pub const TREASURY: ContractAddress = ContractAddress::new([2; 32]);
pub const ALICE: ContractAddress = ContractAddress::new([3; 32]);
pub const BOB: ContractAddress = ContractAddress::new([4; 32]);
pub const CAROL: ContractAddress = ContractAddress::new([5; 32]);
const CONTROL: ContractAddress = ContractAddress::new([6; 32]);
pub const SALE_NONCE: DeployNonce = DeployNonce::new(sha256_static!("collection"));
pub const PAYMENT_NONCE: DeployNonce = DeployNonce::new(sha256_static!("payment"));
const STORAGE_FUNDING: i64 = 1_000_000_000;

pub const STANDARD: u32 = 0;
pub const GOLD: u32 = 1;
pub const PRESALE: Terms = Terms {
    opens_at: 4_000_000_000,
    price: 50,
    wallet_limit: 1,
};
pub const PUBLIC: Terms = Terms {
    opens_at: PRESALE.opens_at + 60,
    price: 100,
    wallet_limit: 3,
};
const END: u64 = PUBLIC.opens_at + 60;
pub const FUNDS: i128 = 1_000;

pub type Collection = (
    LaunchpadClient,
    ERC721Client,
    ERC721MetadataClient,
    ERC165Client,
);
pub type Code = fn(&TestEnvironmentHandle) -> ContractHash<Collection>;

pub fn config(payment: Address<ERC20Client>, supply: u32) -> Config {
    Config {
        name: "Genesis".try_into().unwrap(),
        symbol: "GEN".try_into().unwrap(),
        supply,
        payment,
        treasury: TREASURY,
        presale: Some(PRESALE),
        public: PUBLIC,
        closes_at: END,
    }
}

pub fn editions(standard: u32, gold: u32) -> Editions {
    VecM(vec![
        Edition {
            name: "Standard".try_into().unwrap(),
            uri: "ipfs://example/standard.json".try_into().unwrap(),
            supply: standard,
        },
        Edition {
            name: "Gold".try_into().unwrap(),
            uri: "ipfs://example/gold.json".try_into().unwrap(),
            supply: gold,
        },
    ])
}

pub struct Fixture {
    pub env: TestEnvironmentHandle,
    pub sale: Address<Collection>,
    pub payment: Address<ERC20Client>,
}

fn at(seconds: u64) -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(seconds)
}

pub fn funded_contracts(
    env: &TestEnvironmentHandle,
    code: Code,
) -> (ContractHash<Collection>, ContractHash<ERC20Client>) {
    let collection = code(env);
    let token = ContractHash::<ERC20Client>::of_mock(&erc20::register_mock_contract(env));
    // Each contract pays for the records it writes, starting at initialization.
    env.setup_grant_storage_tokens(&CREATOR, STORAGE_FUNDING);
    let targets = env.transact(|tx| {
        tx.call(&CREATOR).run(|| {
            [
                *collection.deploy_address(&SALE_NONCE),
                *token.deploy_address(&PAYMENT_NONCE),
            ]
        })
    });
    targets.assert_success();
    for address in targets.assert_return_as::<[ContractAddress; 2]>() {
        env.setup_grant_storage_tokens(&address, STORAGE_FUNDING);
    }
    (collection, token)
}

impl Fixture {
    pub fn new(code: Code, supply: u32, gold: u32, buyers: &[ContractAddress]) -> Self {
        let env = TestEnvironment::new(None);
        let start = at(PRESALE.opens_at - 1);
        env.advance_block_at(start);
        let (collection, token) = funded_contracts(&env, code);
        let init = env.transact(|tx| {
            tx.call(&CREATOR).run(|| {
                let payment = token.deploy(&PAYMENT_NONCE);
                payment.client().initialize(&CREATOR);
                let sale = collection.deploy(&SALE_NONCE);
                LaunchpadClient::at(&sale).initialize(
                    config(payment, supply),
                    editions(supply, gold),
                    VecM(vec![ALICE]),
                );
                (sale, payment)
            })
        });
        init.assert_success();
        let (sale, payment): (Address<Collection>, Address<ERC20Client>) = init.assert_return_as();
        init.assert_emitted::<Launched>(&sale, |event| event.payload().supply == supply);
        env.advance_block_at(start);
        let t = Self { env, sale, payment };
        for buyer in buyers {
            t.tx(CREATOR, |_, _, token| token.mint(buyer, FUNDS))
                .assert_success();
            t.tx(*buyer, |_, _, token| token.adjust_allowance(&sale, FUNDS))
                .assert_success();
        }
        t.env.advance_block_at(start);
        t
    }

    pub fn block(&self, seconds: u64) {
        self.env.advance_block_at(at(seconds));
    }

    pub fn tx<R: WriteXDR>(
        &self,
        who: ContractAddress,
        f: impl FnOnce(LaunchpadClient, ERC721Client, ERC20Client) -> R + std::panic::UnwindSafe,
    ) -> TransactResult {
        let (sale, payment) = (self.sale, self.payment);
        self.env.transact(|tx| {
            tx.call(&who).run(move || {
                f(
                    LaunchpadClient::at(&sale),
                    ERC721Client::at(&sale),
                    payment.client(),
                )
            })
        })
    }
}

pub fn lifecycle(code: Code) {
    let t = Fixture::new(code, 10, 2, &[ALICE, BOB]);
    let sale = t.sale;
    t.tx(ALICE, |c, _, _| {
        assert_eq!(c.phase(), Phase::Upcoming);
        assert_eq!(
            c.try_mint(GOLD, 0, PRESALE.price).unwrap_err().try_as(),
            Some(SaleError::NotOpen)
        );
        assert_eq!(c.edition_count(), 2);
        assert_eq!(c.edition(GOLD).name, "Gold");
        assert!(ERC165Client::supports_address(&sale));
    })
    .assert_success();

    t.block(PRESALE.opens_at);
    t.tx(BOB, |c, _, _| {
        assert!(!c.eligible(&BOB));
        assert_eq!(
            c.try_mint(GOLD, 0, PRESALE.price).unwrap_err().try_as(),
            Some(SaleError::NotAllowlisted)
        );
    })
    .assert_success();
    let mint = t.tx(ALICE, |c, _, _| {
        assert_eq!(c.phase(), Phase::Presale(PRESALE));
        assert!(c.eligible(&ALICE));
        assert_eq!(
            c.try_mint(GOLD, 1, PRESALE.price).unwrap_err().try_as(),
            Some(SaleError::SlotOutOfRange)
        );
        let id = c.token_id(&ALICE, 0);
        assert_eq!(c.mint(GOLD, 0, PUBLIC.price), id);
        assert_eq!(
            c.try_mint(STANDARD, 0, PRESALE.price).unwrap_err().try_as(),
            Some(SaleError::SlotUsed)
        );
        id
    });
    mint.assert_success();
    let id = mint.assert_return_as::<TokenId>();
    mint.assert_emitted::<Purchased>(&sale, |e| {
        e.payload().token_id == id && e.payload().price == PRESALE.price
    });
    mint.assert_emitted::<MintEvent>(&sale, |e| e.payload().token_id == id);

    t.block(PUBLIC.opens_at);
    t.tx(BOB, |c, _, _| {
        assert_eq!(c.phase(), Phase::Public(PUBLIC));
        assert!(c.eligible(&BOB));
        assert_eq!(
            c.try_mint(STANDARD, 0, PRESALE.price).unwrap_err().try_as(),
            Some(SaleError::PriceAboveMaximum)
        );
        c.mint(STANDARD, 0, PUBLIC.price);
    })
    .assert_success();
    t.tx(ALICE, |_, nft, _| nft.transfer_from(&ALICE, &CAROL, &id))
        .assert_success();
    t.block(END - 1);
    t.tx(ALICE, |c, nft, _| {
        assert_eq!(nft.balance_of(&ALICE), 0);
        assert_eq!(
            c.try_mint(STANDARD, 0, PUBLIC.price).unwrap_err().try_as(),
            Some(SaleError::SlotUsed)
        );
        c.mint(STANDARD, 1, PUBLIC.price);
    })
    .assert_success();
    t.block(END);
    t.tx(BOB, |c, nft, token| {
        assert_eq!(c.phase(), Phase::Closed);
        assert_eq!(
            c.try_mint(STANDARD, 1, PUBLIC.price).unwrap_err().try_as(),
            Some(SaleError::NotOpen)
        );
        assert_eq!(
            token.get_balance_of(&TREASURY),
            PRESALE.price + 2 * PUBLIC.price
        );
        assert_eq!(c.remaining(), 7);
        assert_eq!(nft.owner_of(&id), CAROL);
        let metadata = ERC721MetadataClient::at(&sale);
        assert_eq!(metadata.name(), "Genesis");
        assert_eq!(metadata.symbol(), "GEN");
        assert_eq!(
            metadata.token_metadata(&id),
            TokenMetadata::Uri(c.edition(GOLD).uri)
        );
    })
    .assert_success();
}

pub fn wallet_slots(code: Code) {
    let supply = 10;
    let gold = 5;
    let t = Fixture::new(code, supply, gold, &[ALICE]);
    t.block(PUBLIC.opens_at);
    for slot in 0..PUBLIC.wallet_limit {
        t.tx(ALICE, |c, _, _| c.mint(GOLD, slot, PUBLIC.price))
            .assert_success();
    }
    for edition in [GOLD, STANDARD] {
        t.tx(ALICE, |c, _, _| c.mint(edition, 0, PUBLIC.price))
            .assert_commit_failed_nondeterministically();
    }
    t.block(PUBLIC.opens_at);
    t.tx(ALICE, |c, nft, token| {
        assert_eq!(
            c.try_mint(STANDARD, PUBLIC.wallet_limit, PUBLIC.price)
                .unwrap_err()
                .try_as(),
            Some(SaleError::SlotOutOfRange)
        );
        assert_eq!(nft.balance_of(&ALICE), u64::from(PUBLIC.wallet_limit));
        assert_eq!(c.remaining(), supply - PUBLIC.wallet_limit);
        assert_eq!(c.edition_remaining(GOLD), gold - PUBLIC.wallet_limit);
        assert_eq!(
            token.get_balance_of(&TREASURY),
            i128::from(PUBLIC.wallet_limit) * PUBLIC.price
        );
    })
    .assert_success();
}

pub fn orders(standard: usize, gold: usize) -> Vec<(ContractAddress, u32)> {
    (0..standard + gold)
        .map(|i| {
            let buyer = ContractAddress::named(&format!("buyer-{i}"));
            (buyer, if i < gold { GOLD } else { STANDARD })
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub enum MintPath {
    SharedCounter,
    WalletSlots,
}

/// One order per wallet. All orders execute on the same snapshot.
/// Returns (total tokens minted, Gold tokens minted).
pub fn rush(
    code: Code,
    supply: u32,
    gold: u32,
    orders: &[(ContractAddress, u32)],
    mode: MintPath,
) -> (u32, u32) {
    let buyers: Vec<_> = orders.iter().map(|&(buyer, _)| buyer).collect();
    let t = Fixture::new(code, supply, gold, &buyers);
    if matches!(mode, MintPath::SharedCounter) {
        t.env.setup_grant_storage_tokens(&CONTROL, STORAGE_FUNDING);
    }
    let sale = t.sale;
    t.block(PUBLIC.opens_at);
    let mut winners = HashSet::new();
    let mut gold_sold = 0;
    for &(buyer, edition) in orders {
        let r = t.env.transact(|tx| {
            tx.call(&buyer)
                .run_continuable(|frame| {
                    LaunchpadClient::at(&sale).mint(edition, 0, PUBLIC.price);
                    // Only the control adds a shared, exclusive next-ID write.
                    if matches!(mode, MintPath::SharedCounter) {
                        frame
                            .child_call(&CONTROL)
                            .run(|| {
                                let mut counter: Value<u32> = Keypath::default().into();
                                let next = counter.try_get().none_if_missing().unwrap_or(0);
                                counter.set_exclusive(&(next + 1));
                            })
                            .assert_success();
                    }
                    FrameAction::Close
                })
                .finish()
        });
        if r.is_success() {
            let purchases = r.filter_events::<Purchased>(&sale);
            assert_eq!(purchases.len(), 1);
            assert!(winners.insert(purchases[0].payload().token_id));
            gold_sold += u32::from(edition == GOLD);
        } else {
            r.assert_commit_failed_nondeterministically();
        }
    }
    t.block(PUBLIC.opens_at);
    let sold = winners.len() as u32;
    println!(
        "{mode:?}: {sold}/{} committed, {gold_sold} Gold",
        orders.len()
    );
    t.tx(CREATOR, |c, _, token| {
        assert_eq!(c.remaining(), supply - sold);
        assert_eq!(c.edition_remaining(STANDARD), supply - (sold - gold_sold));
        assert_eq!(c.edition_remaining(GOLD), gold - gold_sold);
        assert_eq!(
            token.get_balance_of(&TREASURY),
            i128::from(sold) * PUBLIC.price
        );
        assert_eq!(token.get_balance_of(&sale), 0);
    })
    .assert_success();
    for &(buyer, edition) in orders {
        t.tx(buyer, |c, nft, token| {
            let id = c.token_id(&buyer, 0);
            let won = winners.contains(&id);
            assert_eq!(
                c.token(&id),
                won.then_some(Token {
                    owner: buyer,
                    edition
                })
            );
            assert_eq!(nft.balance_of(&buyer), u64::from(won));
            let left = if won { FUNDS - PUBLIC.price } else { FUNDS };
            assert_eq!(token.get_balance_of(&buyer), left);
            assert_eq!(token.allowance(&buyer, &sale), left);
        })
        .assert_success();
    }
    (sold, gold_sold)
}

pub fn contention(code: Code) {
    let supply = 64;
    let gold = 8;
    let mut orders = orders(supply as usize, 16);
    assert_eq!(
        rush(code, supply, gold, &orders, MintPath::SharedCounter),
        (1, 1)
    );
    assert_eq!(
        rush(code, supply, gold, &orders, MintPath::WalletSlots),
        (supply, gold)
    );
    orders.reverse();
    assert_eq!(
        rush(code, supply, gold, &orders, MintPath::WalletSlots),
        (supply, 0)
    );
}
