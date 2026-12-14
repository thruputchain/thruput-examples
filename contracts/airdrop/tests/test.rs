use airdrop::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;
use token::{TokenClient, TokenMetadataClient};

/// A reward token's clients: the test mints it and sets its metadata, and the airdrop transfers it.
type Token = (TokenClient, TokenMetadataClient);

struct Fixture {
    env: TestEnvironmentHandle,
    _code: MockContract,
    _token_code: MockContract,
    admin: ContractAddress,
    alice: ContractAddress,
    bob: ContractAddress,
    address: Address<AirdropClient>,
    tokens: [Address<Token>; 2],
}

impl Fixture {
    fn new(restricted: bool, second_balance: i128) -> Self {
        let env = TestEnvironment::no_cost();
        let code = register_mock_contract(&env);
        let token_code = token::register_mock_contract(&env);
        let admin = ContractAddress::named("admin");
        let alice = ContractAddress::named("alice");
        let bob = ContractAddress::named("bob");
        let mut address = Address::<AirdropClient>::default();
        let mut tokens = [Address::<Token>::default(); 2];
        env.transact(|tx| {
            tx.call(&admin).run(AssertUnwindSafe(|| {
                let token_hash = ContractHash::<Token>::of_mock(&token_code);
                address = ContractHash::of_mock(&code)
                    .deploy(&DeployNonce::new(sha256_static!("airdrop")));
                tokens[0] = token_hash.deploy(&DeployNonce::new(sha256_static!("first")));
                tokens[1] = token_hash.deploy(&DeployNonce::new(sha256_static!("second")));
                for (index, token) in tokens.iter().enumerate() {
                    token::MetadataInitClient::new(token).initialize(
                        &admin,
                        "Reward".try_into().unwrap(),
                        "RWD".try_into().unwrap(),
                        6,
                    );
                    token::TokenMintClient::new(token)
                        .mint(&address, if index == 0 { 1000 } else { second_balance });
                }
                address.client().initialize(
                    VecM(
                        tokens
                            .iter()
                            .map(|token| Reward {
                                token: token.narrow(),
                                amount: 100,
                            })
                            .collect(),
                    ),
                    VecM(if restricted { vec![alice] } else { vec![] }),
                );
            }))
        })
        .assert_success();
        env.advance_block();
        Self {
            env,
            _code: code,
            _token_code: token_code,
            admin,
            alice,
            bob,
            address,
            tokens,
        }
    }
    fn call(&self, caller: ContractAddress, action: impl FnOnce(AirdropClient)) {
        self.env
            .transact(|tx| {
                tx.call(&caller)
                    .run(AssertUnwindSafe(|| action(self.address.client())))
            })
            .assert_success();
        self.env.advance_block();
    }
}

#[test]
fn empty_allowlist_allows_each_wallet_once() {
    let f = Fixture::new(false, 1000);
    for recipient in [f.alice, f.bob] {
        f.call(recipient, |c| {
            assert!(c.eligible(&recipient));
            c.claim();
            assert!(c.has_claimed(&recipient));
            for token in f.tokens {
                assert_eq!(TokenClient::at(&token).get_balance_of(&recipient), 100);
            }
            assert_eq!(
                c.try_claim().unwrap_err().try_as(),
                Some(AirdropError::AlreadyClaimed)
            );
        });
    }
}

#[test]
fn allowlist_rejects_unqualified_wallet_without_consuming_claim() {
    let f = Fixture::new(true, 1000);
    f.call(f.bob, |c| {
        assert!(!c.eligible(&f.bob));
        assert_eq!(
            c.try_claim().unwrap_err().try_as(),
            Some(AirdropError::NotEligible)
        );
        assert!(!c.has_claimed(&f.bob));
    });
    f.call(f.alice, |c| c.claim());
}

#[test]
fn failed_transfer_rolls_back_all_rewards_and_claim_marker() {
    let f = Fixture::new(false, 0);
    f.call(f.alice, |c| {
        assert!(c.try_claim().is_err());
        assert!(!c.has_claimed(&f.alice));
        assert_eq!(TokenClient::at(&f.tokens[0]).get_balance_of(&f.alice), 0);
    });
    f.call(f.admin, |_| {
        token::TokenMintClient::new(&f.tokens[1]).mint(&f.address, 100)
    });
    f.call(f.alice, |c| c.claim());
}

#[test]
fn configuration_cannot_be_replaced() {
    let f = Fixture::new(false, 1000);
    f.call(f.admin, |c| {
        assert_eq!(
            c.try_initialize(VecM(vec![]), VecM(vec![]))
                .unwrap_err()
                .try_as(),
            Some(AirdropError::AlreadyInitialized)
        )
    });
}

#[test]
fn concurrent_duplicate_claims_cannot_both_commit() {
    let f = Fixture::new(false, 1000);
    let mut a = f.env.transaction().build();
    let mut b = f.env.transaction().build();
    a.call(&f.alice).run(|| f.address.client().claim());
    b.call(&f.alice).run(|| f.address.client().claim());
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert!(matches!(
        b.try_commit_transaction(),
        TryCommitResult::TxNonDeterministicError(_)
    ));
}

#[test]
fn concurrent_distinct_wallets_can_both_claim() {
    let f = Fixture::new(false, 1000);
    let mut a = f.env.transaction().build();
    let mut b = f.env.transaction().build();
    a.call(&f.alice).run(|| f.address.client().claim());
    b.call(&f.bob).run(|| f.address.client().claim());
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(b.try_commit_transaction(), TryCommitResult::Ok);
}

#[test]
fn invalid_rewards_do_not_initialize_the_contract() {
    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let admin = ContractAddress::named("admin");
    env.transact(|tx| {
        tx.call(&admin).run(AssertUnwindSafe(|| {
            let c = ContractHash::<AirdropClient>::of_mock(&code)
                .deploy(&DeployNonce::new(sha256_static!("invalid")))
                .client();
            let reward = Reward {
                token: ContractAddress::named("token").into(),
                amount: 1,
            };
            for rewards in [
                vec![],
                vec![Reward {
                    amount: 0,
                    ..reward.clone()
                }],
                vec![reward.clone(), reward.clone()],
            ] {
                assert_eq!(
                    c.try_initialize(VecM(rewards), VecM(vec![]))
                        .unwrap_err()
                        .try_as(),
                    Some(AirdropError::InvalidConfiguration)
                );
            }
            c.initialize(VecM(vec![reward]), VecM(vec![]));
            assert!(!c.config().restricted);
        }))
    })
    .assert_success();
}
