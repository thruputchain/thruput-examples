mod common;

use common::*;
use erc20::ERC20Client;
use ferry_relay::bitcoin::RawHeader;
use ferry_relay::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

// The chain's clock: well after the test chains' blocks, which may be at most two hours ahead of it.
const NOW: u32 = ORIGIN + 30_000_000;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn hash(header: &RawHeader) -> SHA256Hash {
    sha256d(header)
}

/////////////////////// The fixture /////////////////////////////////////////////////////////////

// Whether storage is free, as in most of these tests, or priced as the network prices it, with
// every call that stores something paying the item fee.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Free,
    Priced,
}

struct Fixture {
    env: TestEnvironmentHandle,
    _code: MockContract,
    relay: ContractAddress,
    config: Config,
}

impl Fixture {
    fn new(rules: Rules, checkpoint: Checkpoint) -> Self {
        Self::with(Storage::Free, rules, checkpoint)
    }

    // A relay started at `checkpoint`, with the chain's clock at `NOW`. Under priced storage, the
    // relayers "alice" and "bob" hold native tokens and grant the relay an allowance on them.
    fn with(storage: Storage, rules: Rules, checkpoint: Checkpoint) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let relayers = [addr("alice"), addr("bob")];
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                for who in relayers.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };
        let config = Config {
            rules,
            checkpoint,
            item_fee,
        };

        let code = register_mock_contract(&env);
        env.advance_block_at(TimePoint::UNIX_EPOCH + TimeSpan::from_secs(NOW.into()));
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        // Deploy and start the relay in one transaction, so nobody can start it first.
        let mut relay = founder;
        let started = config.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                relay = deploy_contract(&sha256_static!("relay"), code.as_hash());
                if storage == Storage::Priced {
                    // For the relay's own items, with room to spare.
                    ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&relay, NATIVE / 100);
                }
                RelayClient::new(&relay).initialize(started);
            }))
        })
        .assert_success();
        env.advance_block();

        if item_fee > 0 {
            for who in relayers {
                env.transact(|tx| {
                    tx.call(&who).run(move || {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN).adjust_allowance(&relay, NATIVE / 2)
                    })
                })
                .assert_success();
            }
            env.advance_block();
        }

        Self {
            env,
            _code: code,
            relay,
            config,
        }
    }

    // Run `f` against the relay as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(&self, caller: &str, f: impl FnOnce(RelayClient) -> R) -> TransactResult {
        let relay = self.relay;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(RelayClient::new(&relay))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(RelayClient) + 'static,
    ) -> MockTransactionHandler {
        let relay = self.relay;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(RelayClient::new(&relay))))
            .assert_success();
        tx
    }

    // Submit `headers` as `who`, and move to the next block.
    fn submit_as(&self, who: &str, headers: &[RawHeader]) -> Tip {
        let headers = VecM(headers.to_vec());
        let tip = self
            .call(who, move |c| c.submit(headers))
            .assert_return_as::<Tip>();
        self.env.advance_block();
        tip
    }

    // Submit `headers`, in batches as large as the relay takes.
    fn submit(&self, headers: &[RawHeader]) -> Tip {
        let mut tip = None;
        for batch in headers.chunks(MAX_BATCH as usize) {
            tip = Some(self.submit_as("alice", batch));
        }
        tip.unwrap()
    }

    // The error submitting `headers` throws.
    fn refused(&self, headers: &[RawHeader], error: RelayError) {
        let headers = VecM(headers.to_vec());
        self.call("alice", move |c| {
            let refused = c.try_submit(headers).unwrap_err();
            assert_eq!(refused.try_as::<RelayError>(), Some(error));
        });
    }

    fn tip(&self) -> Tip {
        self.call("viewer", |c| c.tip()).assert_return_as::<Tip>()
    }

    // The current block's time, in seconds.
    fn now(&self) -> u32 {
        let now = self
            .call("viewer", |_| get_block_timepoint())
            .assert_return_as::<TimePoint>();
        (now - TimePoint::UNIX_EPOCH).as_secs() as u32
    }

    fn block(&self, hash: SHA256Hash) -> Option<Block> {
        self.call("viewer", move |c| c.block(hash))
            .assert_return_as::<Option<Block>>()
    }

    fn best(&self, height: u32) -> Option<SHA256Hash> {
        self.call("viewer", move |c| c.best(height))
            .assert_return_as::<Option<SHA256Hash>>()
    }

    fn confirmations(&self, header: &RawHeader) -> u32 {
        let hash = hash(header);
        self.call("viewer", move |c| c.confirmations(hash))
            .assert_return_as::<u32>()
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        let holder = *holder;
        self.call("viewer", move |_| {
            ERC20Client::new(&ADDRESS_NATIVE_TOKEN).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // The test chain's checkpoint header.
    fn checkpoint(&self) -> RawHeader {
        self.config.checkpoint.header
    }
}

fn conflicts(result: TryCommitResult) -> Vec<DbConflictCode> {
    match result {
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticAll {
            conflicts,
        }) => conflicts.iter().map(|c| c.code).collect(),
        TryCommitResult::TxNonDeterministicError(DbConflictResult::kDbDiagnosticFirst {
            first,
        }) => vec![first.code],
        other => panic!("expected a conflict, got {other:?}"),
    }
}

// A relay on a test chain with a fixed target, from a checkpoint at height 0.
fn test_chain() -> Fixture {
    Fixture::new(regtest(), test_checkpoint(0))
}

/////////////////////// Bitcoin's own blocks /////////////////////////////////////////////////////

// From the genesis block, under mainnet's rules, the relay takes Bitcoin's next five blocks, each
// with the work of 2^32 + 2^16 + 1 hashes.
#[test]
fn follows_bitcoins_first_blocks() {
    let f = Fixture::new(mainnet(), genesis());
    let headers: Vec<_> = MAINNET.iter().map(|h| header_from_hex(h)).collect();
    let tip = f.submit(&headers[1..]);

    assert_eq!(tip.hash, displayed(MAINNET_HASHES[5]));
    assert_eq!(tip.height, 5);
    assert_eq!(tip.work, U256::from_u64(5 * 0x1_0001_0001));
    assert_eq!(f.tip(), tip);
    for (height, header) in headers.iter().enumerate() {
        assert_eq!(f.best(height as u32), Some(hash(header)));
        assert_eq!(f.confirmations(header), 6 - height as u32);
    }
    assert_eq!(f.best(6), None);
}

// The genesis block's one transaction is its Merkle root: an empty branch proves it.
#[test]
fn proves_the_genesis_coinbase_and_its_depth() {
    let f = Fixture::new(mainnet(), genesis());
    let headers: Vec<_> = MAINNET.iter().map(|h| header_from_hex(h)).collect();
    f.submit(&headers[1..]);
    let proof = TxProof {
        block: displayed(MAINNET_HASHES[0]),
        branch: VecM(vec![]),
        index: 0,
    };
    let txid = displayed(GENESIS_TXID);
    let depth = f
        .call("viewer", move |c| c.verify_tx(txid, proof))
        .assert_return_as::<u32>();
    assert_eq!(depth, 6);
}

#[test]
fn a_mainnet_header_with_another_nonce_has_too_little_work() {
    let f = Fixture::new(mainnet(), genesis());
    let mut forged = header_from_hex(MAINNET[1]);
    forged[76] ^= 1;
    f.refused(&[forged], RelayError::InsufficientWork);
}

/////////////////////// What a header must be ////////////////////////////////////////////////////

#[test]
fn a_header_must_meet_its_target() {
    let f = test_chain();
    let parent = f.checkpoint();
    let missed = mine_badly(&hash(&parent), &filler_root("x", 1), ORIGIN + 600, EASY);
    f.refused(&[missed], RelayError::InsufficientWork);
}

#[test]
fn each_header_must_name_the_one_before_it() {
    let f = test_chain();
    let parent = f.checkpoint();
    let chain = extend(&parent, 2, 600, "a");
    let stray = extend(&parent, 2, 700, "b");
    f.refused(&[chain[0], stray[1]], RelayError::NotLinked);
    f.refused(&[chain[1]], RelayError::UnknownParent);
    f.refused(&[], RelayError::EmptyBatch);
    f.submit(&chain);
}

// On a chain with a fixed target, a header must carry it, even if it did more work.
#[test]
fn a_header_must_carry_the_target_its_height_has() {
    let f = test_chain();
    let parent = f.checkpoint();
    let harder = mine(
        &hash(&parent),
        &filler_root("x", 1),
        ORIGIN + 600,
        0x201fffff,
    );
    f.refused(&[harder], RelayError::WrongTarget);
}

// A header's time must be later than the median of the eleven before it.
#[test]
fn a_header_must_be_later_than_the_median_time_past() {
    let f = test_chain();
    let chain = extend(&f.checkpoint(), 10, 600, "a");
    let tip = chain.last().unwrap();
    // The checkpoint and these ten are 600 seconds apart: their median is the sixth.
    let median = ORIGIN + 5 * 600;
    let early = mine(&hash(tip), &filler_root("x", 11), median, EASY);
    let on_time = mine(&hash(tip), &filler_root("x", 11), median + 1, EASY);
    f.refused(&[chain.clone(), vec![early]].concat(), RelayError::TooEarly);
    f.submit(&chain);
    f.refused(&[early], RelayError::TooEarly);
    f.submit(&[on_time]);
}

// A header may be at most two hours ahead of the chain's clock.
#[test]
fn a_header_may_be_two_hours_ahead_and_no_more() {
    let f = test_chain();
    let parent = hash(&f.checkpoint());
    // The calls below share a block, and its time.
    let now = f.now();
    let ahead = mine(&parent, &filler_root("x", 1), now + 2 * 60 * 60 + 1, EASY);
    f.refused(&[ahead], RelayError::TooFarAhead);
    let ahead = mine(&parent, &filler_root("x", 1), now + 2 * 60 * 60, EASY);
    let headers = VecM(vec![ahead]);
    f.call("alice", move |c| c.submit(headers));
}

/////////////////////// The retarget ////////////////////////////////////////////////////////////

// A period of one-minute blocks takes 2015 minutes, under a quarter of two weeks, so the next
// target is a quarter of the last: the most it can fall. A period of one-hour blocks takes more
// than four times two weeks, and the target rises fourfold.
#[test]
fn the_target_changes_every_2016_blocks() {
    let f = Fixture::new(retargeting(), test_checkpoint(0));
    let fast = extend(&f.checkpoint(), 2015, 60, "fast");
    let tip = f.submit(&fast);
    assert_eq!(tip.height, 2015);

    let last = fast.last().unwrap();
    let time = time_of(last) + 60;
    let unchanged = mine(&hash(last), &filler_root("x", 2016), time, EASY);
    f.refused(&[unchanged], RelayError::WrongTarget);
    let quarter = mine(&hash(last), &filler_root("x", 2016), time, 0x201fffff);
    let tip = f.submit(&[quarter]);
    // Four times the work of each block before it.
    assert_eq!(tip.work, U256::from_u32(2015 * 2 + 8));

    let slow = extend(&quarter, 2015, 60 * 60, "slow");
    f.submit(&slow);
    let last = slow.last().unwrap();
    let time = time_of(last) + 60 * 60;
    let unchanged = mine(&hash(last), &filler_root("x", 4032), time, 0x201fffff);
    f.refused(&[unchanged], RelayError::WrongTarget);
    // Four times a quarter, less what the compact form rounded away.
    let eased = mine(&hash(last), &filler_root("x", 4032), time, 0x207ffffc);
    assert_eq!(f.submit(&[eased]).height, 4032);
}

// A checkpoint in the middle of a period brings the time its period began, for the retarget at
// its end.
#[test]
fn a_checkpoint_mid_period_brings_its_periods_start() {
    let f = Fixture::new(retargeting(), test_checkpoint(2010));
    // The checkpoint's period began 2010 minutes before it, and five more one-minute blocks end
    // it: 2015 minutes.
    let rest = extend(&f.checkpoint(), 5, 60, "rest");
    f.submit(&rest);
    let last = rest.last().unwrap();
    let time = time_of(last) + 60;
    let unchanged = mine(&hash(last), &filler_root("x", 2016), time, EASY);
    f.refused(&[unchanged], RelayError::WrongTarget);
    let quarter = mine(&hash(last), &filler_root("x", 2016), time, 0x201fffff);
    assert_eq!(f.submit(&[quarter]).height, 2016);
}

/////////////////////// Forks ////////////////////////////////////////////////////////////////////

// A branch with more work replaces the blocks of the best chain above where it forks. The
// replaced blocks stay known, with no confirmations.
#[test]
fn a_branch_with_more_work_reorganizes_the_chain() {
    let f = test_chain();
    let a = extend(&f.checkpoint(), 5, 600, "a");
    f.submit(&a);
    let b = extend(&a[1], 4, 700, "b");
    let tip = f.submit(&b);
    assert_eq!((tip.hash, tip.height), (hash(&b[3]), 6));

    assert_eq!(f.confirmations(&a[1]), 5);
    for replaced in &a[2..] {
        assert_eq!(f.confirmations(replaced), 0);
        assert!(f.block(hash(replaced)).is_some());
    }
    assert_eq!(f.best(3), Some(hash(&b[0])));
    assert_eq!(f.confirmations(&b[0]), 4);

    // The first branch can come back, with more work again.
    let a_again = [a[2..].to_vec(), extend(&a[4], 2, 600, "a")].concat();
    assert_eq!(f.submit(&a_again).height, 7);
    assert_eq!(f.confirmations(&a[2]), 5);
    assert_eq!(f.confirmations(&b[0]), 0);
}

// Of two branches with equal work, the first the relay saw stays the best.
#[test]
fn the_first_branch_seen_keeps_a_tie() {
    let f = test_chain();
    let a = extend(&f.checkpoint(), 5, 600, "a");
    f.submit(&a);
    let b = extend(&a[1], 3, 700, "b");
    f.refused(&b, RelayError::NotMoreWork);
    f.refused(&a, RelayError::NotMoreWork);
}

// A branch with less work is stored nowhere, so it cannot be built on piece by piece: it comes
// whole, once it has more work than the best chain.
#[test]
fn a_branch_with_less_work_stores_nothing() {
    let f = test_chain();
    let a = extend(&f.checkpoint(), 5, 600, "a");
    f.submit(&a);
    let b = extend(&a[1], 4, 700, "b");
    f.refused(&b[..2], RelayError::NotMoreWork);
    assert_eq!(f.block(hash(&b[0])), None);
    f.refused(&b[2..], RelayError::UnknownParent);
    f.submit(&b);
}

/////////////////////// Proofs ///////////////////////////////////////////////////////////////////

// A block of five transactions, with three blocks on top: each transaction's branch proves it,
// four blocks deep. A wrong position, a wrong branch or an unknown block proves nothing.
#[test]
fn proves_each_transaction_of_a_block_and_its_depth() {
    let f = test_chain();
    let txids: Vec<_> = (0..5u8).map(|i| sha256d(&[i])).collect();
    let (root, branches) = merkle_tree(&txids);
    let parent = f.checkpoint();
    let block = mine(&hash(&parent), &root, ORIGIN + 600, EASY);
    let on_top = extend(&block, 3, 600, "top");
    f.submit(&[vec![block], on_top].concat());

    let proof = |branch: &Vec<SHA256Hash>, index: u32| TxProof {
        block: hash(&block),
        branch: VecM(branch.clone()),
        index,
    };
    for (i, (txid, branch)) in txids.iter().zip(&branches).enumerate() {
        let (txid, proof) = (*txid, proof(branch, i as u32));
        let depth = f
            .call("viewer", move |c| c.verify_tx(txid, proof))
            .assert_return_as::<u32>();
        assert_eq!(depth, 4);
    }

    let refused = |txid: SHA256Hash, proof: TxProof, error: RelayError| {
        f.call("viewer", move |c| {
            let refused = c.try_verify_tx(txid, proof).unwrap_err();
            assert_eq!(refused.try_as::<RelayError>(), Some(error));
        });
    };
    refused(txids[2], proof(&branches[2], 3), RelayError::BadProof);
    refused(txids[2], proof(&branches[3], 2), RelayError::BadProof);
    refused(
        sha256d(b"elsewhere"),
        proof(&branches[2], 2),
        RelayError::BadProof,
    );
    let mut unknown = proof(&branches[2], 2);
    unknown.block = sha256d(b"no block");
    refused(txids[2], unknown, RelayError::UnknownBlock);
}

// A proof in a block a reorganization replaced shows no confirmations.
#[test]
fn a_replaced_block_proves_no_depth() {
    let f = test_chain();
    let txid = sha256d(b"payment");
    let block = mine(&hash(&f.checkpoint()), &txid, ORIGIN + 600, EASY);
    f.submit(&[block]);
    let proof = TxProof {
        block: hash(&block),
        branch: VecM(vec![]),
        index: 0,
    };
    let depth = |proof: TxProof| {
        f.call("viewer", move |c| c.verify_tx(txid, proof))
            .assert_return_as::<u32>()
    };
    assert_eq!(depth(proof.clone()), 1);
    f.submit(&extend(&f.checkpoint(), 2, 700, "b"));
    assert_eq!(depth(proof), 0);
}

/////////////////////// Blocks of Thruput ////////////////////////////////////////////////////////

// Two relayers who submit the same headers in one block write the same bytes, which merge: both
// land.
#[test]
fn the_same_batch_twice_in_one_block_lands_twice() {
    let f = test_chain();
    let chain = extend(&f.checkpoint(), 6, 600, "a");
    let (one, two) = (VecM(chain.clone()), VecM(chain.clone()));
    let mut alice = f.pending("alice", move |c| {
        c.submit(one);
    });
    let mut bob = f.pending("bob", move |c| {
        c.submit(two);
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(bob.try_commit_transaction(), TryCommitResult::Ok);
    drop((alice, bob));
    f.env.advance_block();
    assert_eq!(f.tip().hash, hash(&chain[5]));
}

// Two batches that end at different tips conflict, and one lands.
#[test]
fn batches_that_disagree_conflict() {
    let f = test_chain();
    let chain = extend(&f.checkpoint(), 6, 600, "a");
    let (short, long) = (VecM(chain[..4].to_vec()), VecM(chain.clone()));
    let mut alice = f.pending("alice", move |c| {
        c.submit(short);
    });
    let mut bob = f.pending("bob", move |c| {
        c.submit(long);
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert!(!conflicts(bob.try_commit_transaction()).is_empty());
    drop((alice, bob));
    f.env.advance_block();
    assert_eq!(f.tip().height, 4);
}

// A proof reads the relay as its block began, and conflicts with no batch in the block.
#[test]
fn a_proof_and_a_batch_share_a_block() {
    let f = test_chain();
    let txid = sha256d(b"payment");
    let block = mine(&hash(&f.checkpoint()), &txid, ORIGIN + 600, EASY);
    f.submit(&[block]);
    let more = VecM(extend(&block, 3, 600, "a"));
    let proof = TxProof {
        block: hash(&block),
        branch: VecM(vec![]),
        index: 0,
    };
    let mut relayer = f.pending("alice", move |c| {
        c.submit(more);
    });
    let mut prover = f.pending("bob", move |c| {
        assert_eq!(c.verify_tx(txid, proof), 1);
    });
    assert_eq!(relayer.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(prover.try_commit_transaction(), TryCommitResult::Ok);
    drop((relayer, prover));
    f.env.advance_block();
    assert_eq!(f.confirmations(&block), 4);
}

/////////////////////// Starting ////////////////////////////////////////////////////////////////

#[test]
fn a_relay_starts_once_and_needs_a_sound_checkpoint() {
    let f = test_chain();
    let refused = |config: Config, error: RelayError| {
        f.call("founder", move |c| {
            let refused = c.try_initialize(config).unwrap_err();
            assert_eq!(refused.try_as::<RelayError>(), Some(error));
        });
    };
    refused(f.config.clone(), RelayError::AlreadyInitialized);

    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let fresh = |config: Config| {
        let code = &code;
        env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                let relay = deploy_contract(&sha256_static!("fresh"), code.as_hash());
                let refused = RelayClient::new(&relay).try_initialize(config).unwrap_err();
                assert_eq!(
                    refused.try_as::<RelayError>(),
                    Some(RelayError::InvalidConfig)
                );
            }))
        })
        .assert_success();
    };
    let sound = Config {
        rules: retargeting(),
        checkpoint: test_checkpoint(2010),
        item_fee: 0,
    };

    // Ten times before a checkpoint at 2010, not nine.
    let mut short = sound.clone();
    short.checkpoint.previous.0.remove(0);
    fresh(short);
    // A period start that disagrees with the times the checkpoint brings.
    let mut late = sound.clone();
    late.checkpoint = test_checkpoint(2020);
    late.checkpoint.period_start += 1;
    fresh(late);
    // At the start of a period, the checkpoint is its first block.
    let mut first = sound.clone();
    first.checkpoint = test_checkpoint(2016);
    first.checkpoint.period_start -= 1;
    fresh(first);
    // A limit that encodes no target.
    let mut limitless = sound.clone();
    limitless.rules.pow_limit = 0x04923456;
    fresh(limitless);
    let mut negative = sound;
    negative.item_fee = -1;
    fresh(negative);
}

/////////////////////// Storage //////////////////////////////////////////////////////////////////

#[test]
fn the_largest_item_fits_the_fee() {
    let block = Block {
        height: u32::MAX,
        time: u32::MAX,
        bits: u32::MAX,
        merkle_root: SHA256Hash::new([0xff; 32]),
        work: U256::MAX,
    };
    assert_eq!(encode_xdr(&block).unwrap().len(), MAX_ITEM_BYTES as usize);
    let tip = Tip {
        hash: SHA256Hash::new([0xff; 32]),
        height: u32::MAX,
        work: U256::MAX,
    };
    assert!(encode_xdr(&tip).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// With storage priced, a relayer pays for the two items each header stores, and the relay's own
// native balance never falls.
#[test]
fn relayers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, regtest(), test_checkpoint(0));
    let fee = f.config.item_fee;
    assert!(fee > 0);
    let (relay, alice) = (f.native(&f.relay), f.native(&addr("alice")));
    f.submit(&extend(&f.checkpoint(), 7, 600, "a"));
    assert_eq!(alice - f.native(&addr("alice")), 2 * 7 * fee);
    assert!(f.native(&f.relay) >= relay);
}
