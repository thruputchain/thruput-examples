//! What the tests share: members and their keys, a signer written apart from the contract, on
//! `curve25519-dalek`, as a client off the chain would sign, and a chorus to sign for.
#![allow(dead_code)]

use chorus::ring::{self, Point};
use chorus::*;
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT;
use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use erc20::{ERC20Client, ERC20MetadataClient};
use sha2::{Digest, Sha256, Sha512};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

/// What the treasury starts with.
pub const TREASURY: i128 = 1_000_000;

/// The currency each person holds, and lets the chorus take.
pub const PURSE: i128 = 1_000_000;

/// When storage is priced: the native tokens each party starts with.
pub const NATIVE: i128 = 100_000_000;

pub fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

pub fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

/// When the chorus starts.
pub fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

/// A scalar hashed from `seed`.
pub fn scalar(seed: &[u8]) -> Scalar {
    Scalar::from_bytes_mod_order_wide(&Sha512::digest(seed).into())
}

pub fn sha256(bytes: &[u8]) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(bytes).into())
}

fn decompress(bytes: &Point) -> RistrettoPoint {
    CompressedRistretto(*bytes).decompress().expect("a point")
}

/// A member's secret key, and the public key the organizer enrolls.
///
/// Test-only: the secret key is hashed from the member's name, so anyone can work it out. A wallet
/// draws it at random, and keeps it.
#[derive(Clone)]
pub struct Member {
    pub secret: Scalar,
    pub key: Point,
}

impl Member {
    pub fn new(name: &str) -> Self {
        let secret = scalar(name.as_bytes());
        let key = (secret * RISTRETTO_BASEPOINT_POINT).compress().to_bytes();
        Self { secret, key }
    }

    /// This member's tag on a motion whose base is `base`: `x·H`.
    pub fn tag(&self, base: &Point) -> Point {
        (self.secret * decompress(base)).compress().to_bytes()
    }
}

pub fn members(n: usize) -> Vec<Member> {
    names("member", n)
        .iter()
        .map(|name| Member::new(name))
        .collect()
}

/// What the signer's secret scalars are hashed under, before the secret key.
const NONCE_DOMAIN: &[u8] = b"thruput-examples/chorus/nonce";

/// What an approval's ring is hashed under: everything `ring::prefix_preimage` binds it to.
#[derive(Clone, Copy)]
pub struct Context {
    pub network: SHA256Hash,
    pub chorus: ContractAddress,
    pub motion: MotionId,
}

/// Sign an approval of `context.motion`, as the member at `index` of `keys`, with `secret`.
///
/// The scalars a signature draws, `a` and every `s[i]` but the signer's, must stay secret: anyone
/// who learned `a` could solve `s[p] = a - c[p]·x` for the key. So each is hashed from the secret
/// key, everything the approval is bound to, and `fresh`, randomness the wallet adds: Ed25519's way
/// of drawing a nonce, hedged. They stay secret however predictable `fresh` is, and the tests fix
/// it, to sign the same approval twice or two different ones.
///
/// Written from the description in `ring`'s docs, on `curve25519-dalek`, and not from the
/// contract's code: every approval in these tests is a check that the two agree.
pub fn sign(
    context: &Context,
    base: &Point,
    keys: &[Point],
    index: usize,
    secret: &Scalar,
    fresh: &[u8],
) -> Approval {
    let n = keys.len();
    let g = RISTRETTO_BASEPOINT_POINT;
    let h = decompress(base);
    let ring: Vec<RistrettoPoint> = keys.iter().map(decompress).collect();
    let tag = secret * h;
    let tag_bytes = tag.compress().to_bytes();
    let prefix = sha256(&ring::prefix_preimage(
        &context.network,
        &context.chorus,
        &context.motion,
        n as u32,
        &tag_bytes,
    ));
    let step = |left: RistrettoPoint, right: RistrettoPoint| {
        let digest = Sha256::digest(ring::step_preimage(
            &prefix,
            &left.compress().to_bytes(),
            &right.compress().to_bytes(),
        ));
        Scalar::from_canonical_bytes(ring::challenge(&digest.into())).unwrap()
    };
    let ring_bytes = keys.concat();
    let draw = |i: usize| {
        scalar(
            &[
                NONCE_DOMAIN,
                secret.as_bytes(),
                &*prefix,
                &ring_bytes,
                fresh,
                &i.to_be_bytes(),
            ]
            .concat(),
        )
    };

    let mut c = vec![Scalar::ZERO; n];
    let mut s = vec![Scalar::ZERO; n];
    let a = draw(n);
    c[(index + 1) % n] = step(a * g, a * h);
    let mut i = (index + 1) % n;
    while i != index {
        s[i] = draw(i);
        c[(i + 1) % n] = step(s[i] * g + c[i] * ring[i], s[i] * h + c[i] * tag);
        i = (i + 1) % n;
    }
    s[index] = a - c[index] * secret;

    Approval {
        tag: tag_bytes,
        first_challenge: c[0].to_bytes(),
        responses: s.iter().map(Scalar::to_bytes).collect(),
    }
}

/// Whether storage is free, as in most of the tests, or priced as the network prices it, with
/// every call paying for what it stores.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    Free,
    Priced,
}

/// Whether the chorus runs as the native mock, as in most of the tests, or as the RV32 artifact
/// `thruput build` produced.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Native,
    Rv32,
}

fn artifact(name: &str) -> PathBuf {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target"));
    workspace.join(target).join("thruput").join(name)
}

/// Who the fixture's motions pay.
pub const PAYEE: &str = "payee";

pub struct Fixture {
    pub env: TestEnvironmentHandle,
    // The mock contracts' registrations, held so the codes stay registered while the fixture
    // lives.
    _codes: Vec<MockContract>,
    pub chorus: ContractAddress,
    pub currency: ContractAddress,
    pub terms: Terms,
    pub network: SHA256Hash,
    pub members: Vec<Member>,
}

impl Fixture {
    /// A chorus of `size` members needing `quorum` approvals, natively and with storage free, its
    /// roll enrolled and its treasury funded. "proposer" and "relayer" hold currency.
    pub fn new(size: usize, quorum: u32) -> Self {
        Self::with(Storage::Free, Code::Native, size, quorum, &[])
    }

    /// A chorus of `size` members needing `quorum` approvals, its roll enrolled and its treasury
    /// funded by "funder". "proposer", "relayer" and each of `people` hold currency and let the
    /// chorus take it, and, under priced storage, its item fees in native tokens.
    pub fn with(storage: Storage, code: Code, size: usize, quorum: u32, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let organizer = addr("organizer");
        let funder = addr("funder");
        let accounts: Vec<_> = ["proposer", "relayer"]
            .iter()
            .chain(people)
            .map(|p| addr(p))
            .collect();
        let item_fee = match storage {
            Storage::Free => ItemFee {
                base: 0,
                per_byte: 0,
            },
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in accounts
                    .iter()
                    .chain([&organizer, &funder, &ADDRESS_NATIVE_TOKEN])
                {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                ItemFee {
                    base: i128::from(prices.base_data_item_cost),
                    per_byte: i128::from(prices.bytestring_cost_per_byte),
                }
            }
        };

        let token_code = erc20::register_mock_contract(&env);
        // The chorus's code, and what an instance of it pays for its code: nothing for the mock.
        let cost_model = env.get_current_cost_model();
        let (codes, code_hash, code_cost) = match code {
            Code::Native => {
                let mock = register_mock_contract(&env);
                let hash = *mock.as_hash();
                (vec![token_code, mock], hash, 0)
            }
            Code::Rv32 => {
                let path = artifact("chorus.rv32a");
                let bytes = std::fs::metadata(&path).unwrap().len() as usize;
                (
                    vec![token_code],
                    env.setup_create_contract(&load_rv32_contract(&path)),
                    cost_model.contract_deployment_cost(bytes),
                )
            }
        };
        let token_hash = *codes[0].as_hash();
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The currency, a block before the chorus starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut currency = ContractAddress::default();
        let holders: Vec<_> = accounts.iter().chain([&funder]).copied().collect();
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), &token_hash);
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE / 10);
                }
                ERC20MetadataClient::new(&currency).initialize(&organizer, None, None, Some(0));
                for holder in &holders {
                    ERC20Client::new(&currency).mint(holder, PURSE + TREASURY);
                }
            }))
        })
        .assert_success();

        let terms = Terms {
            organizer,
            currency: Address::new(currency),
            quorum,
            item_fee,
        };

        // Deploy and start the chorus in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut chorus = ContractAddress::default();
        let mut network = SHA256Hash::default();
        env.transact(|tx| {
            tx.call(&organizer).run(AssertUnwindSafe(|| {
                chorus = deploy_contract(&sha256_static!("chorus"), &code_hash);
                if storage == Storage::Priced {
                    // For the chorus's own four items, with room to spare, and its code.
                    native.transfer(&chorus, NATIVE / 100 + code_cost);
                    native.adjust_allowance(&chorus, NATIVE / 2);
                }
                ChorusClient::new(&chorus).initialize(terms);
                network = get_network_hash().into_inner();
            }))
        })
        .assert_success();
        env.advance_block();

        // Everyone lets the chorus take currency, and native tokens for item fees.
        for who in accounts.iter().chain([&funder]) {
            let who = *who;
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&currency).adjust_allowance(&chorus, PURSE + TREASURY);
                    if storage == Storage::Priced {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&chorus, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        let fixture = Self {
            env,
            _codes: codes,
            chorus,
            currency,
            terms,
            network,
            members: members(size),
        };
        // A block apiece: each enrollment reads the roll's size as its block began.
        for batch in fixture.members.chunks(64) {
            let keys: Vec<Point> = batch.iter().map(|m| m.key).collect();
            fixture.call("organizer", move |c| c.enroll(keys));
            fixture.next();
        }
        fixture.call("funder", |c| c.fund(TREASURY));
        fixture.next();
        fixture
    }

    /// Move to the next block, where the last block's writes can be read.
    pub fn next(&self) {
        self.env.advance_block();
    }

    /// Run `f` against the chorus as `caller`, in the current block, and require it to succeed.
    pub fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(ChorusClient) -> R,
    ) -> TransactResult {
        let chorus = self.chorus;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(ChorusClient::new(&chorus))))
        });
        result.assert_success();
        result
    }

    /// Require the call `f` makes as `caller`, and returns the error of, to have thrown `error`.
    pub fn refused(
        &self,
        caller: &str,
        error: ChorusError,
        f: impl FnOnce(ChorusClient) -> CallError,
    ) {
        self.call(caller, move |c| {
            let thrown = f(c);
            assert_eq!(thrown.try_as::<ChorusError>(), Some(error), "{thrown:?}");
        });
    }

    /// Run `f` as `caller` in the current block, without committing it yet: several of these
    /// execute before any commits, which is how a test puts them in one block.
    pub fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(ChorusClient) + 'static,
    ) -> MockTransactionHandler {
        let chorus = self.chorus;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(ChorusClient::new(&chorus))))
            .assert_success();
        tx
    }

    /// A proposal to pay [`PAYEE`] `amount`, tipping `tip` an approval, open for an hour.
    pub fn proposal(&self, amount: i128, tip: i128) -> Proposal {
        Proposal {
            to: addr(PAYEE),
            amount,
            tip,
            closes: self.now() + TimeSpan::from_secs(3_600),
            memo: sha256(b"for the logo"),
        }
    }

    /// The current block's timepoint.
    pub fn now(&self) -> TimePoint {
        self.call("viewer", |_| get_block_timepoint())
            .assert_return_as()
    }

    /// Propose `proposal` as "proposer", and move to the next block.
    pub fn propose(&self, proposal: Proposal) -> MotionId {
        let id = self
            .call("proposer", move |c| c.propose(proposal))
            .assert_return_as();
        self.next();
        id
    }

    pub fn motion(&self, id: MotionId) -> Motion {
        self.call("viewer", move |c| c.motion(id))
            .assert_return_as::<Option<Motion>>()
            .expect("a motion")
    }

    /// Motion `id`'s ring, read a page at a time, as a client builds it.
    pub fn ring(&self, id: MotionId) -> Vec<Point> {
        let ring = self.motion(id).ring;
        (0..ring.div_ceil(PAGE_KEYS))
            .flat_map(|index| {
                self.call("viewer", move |c| c.page(index))
                    .assert_return_as::<Page>()
                    .keys
            })
            .take(ring as usize)
            .collect()
    }

    pub fn context(&self, id: MotionId) -> Context {
        Context {
            network: self.network,
            chorus: self.chorus,
            motion: id,
        }
    }

    /// An approval of motion `id` by member `index`.
    pub fn sign(&self, id: MotionId, index: usize) -> Approval {
        let base = self.motion(id).base;
        let ring = self.ring(id);
        sign(
            &self.context(id),
            &base,
            &ring,
            index,
            &self.members[index].secret,
            format!("member-{index}").as_bytes(),
        )
    }

    /// Send `approval` of motion `id` as `sender`, and return the tip.
    pub fn approve(&self, sender: &str, id: MotionId, approval: Approval) -> i128 {
        self.call(sender, move |c| c.approve(id, approval))
            .assert_return_as()
    }

    /// Approve motion `id` by each of `indices`, sent by "relayer" in one block, then move on.
    pub fn approve_all(&self, id: MotionId, indices: impl IntoIterator<Item = usize>) {
        for index in indices {
            let approval = self.sign(id, index);
            self.approve("relayer", id, approval);
        }
        self.next();
    }

    pub fn approvals(&self, id: MotionId) -> u32 {
        self.call("viewer", move |c| c.approvals(id))
            .assert_return_as()
    }

    pub fn escrow(&self, id: MotionId) -> i128 {
        self.call("viewer", move |c| c.escrow(id))
            .assert_return_as()
    }

    pub fn treasury(&self) -> i128 {
        self.call("viewer", |c| c.treasury()).assert_return_as()
    }

    pub fn roll(&self) -> Roll {
        self.call("viewer", |c| c.roll()).assert_return_as()
    }

    /// `who`'s balance of the currency.
    pub fn balance(&self, who: &str) -> i128 {
        self.balance_of(&addr(who))
    }

    pub fn balance_of(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        let currency = self.currency;
        self.call("viewer", move |_| {
            ERC20Client::new(&currency).get_balance_of(&holder)
        })
        .assert_return_as()
    }

    /// `holder`'s balance of the native token.
    pub fn native(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        self.call("viewer", move |_| {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&holder)
        })
        .assert_return_as()
    }
}

/// Commit transactions built with [`Fixture::pending`], in order.
pub fn commit_all(mut txs: Vec<MockTransactionHandler>) -> Vec<TryCommitResult> {
    let results = txs
        .iter_mut()
        .map(|tx| tx.try_commit_transaction())
        .collect();
    drop(txs);
    results
}

pub fn admitted(results: &[TryCommitResult]) -> usize {
    results
        .iter()
        .filter(|r| **r == TryCommitResult::Ok)
        .count()
}
