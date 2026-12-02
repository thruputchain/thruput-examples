use erc20::{ERC20Client, ERC20MetadataClient};
use qed::logic::{MAX_FORMULA, canonicalize};
use qed::*;
use sha2::{Digest, Sha256};
use std::panic::AssertUnwindSafe;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

const BOUNTY: i128 = 1_000;

// When storage is priced: the native tokens each party starts with.
const NATIVE: i128 = 100_000_000;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn expiry() -> TimePoint {
    start() + TimeSpan::from_hours(1)
}

fn addr(name: &str) -> ContractAddress {
    ContractAddress::named(name)
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

fn salt(prover: &str) -> SHA256Hash {
    SHA256Hash::new(Sha256::digest(prover.as_bytes()).into())
}

// A theorem's id, computed here as a client off the chain would: the SHA-256 of the formula in
// canonical form.
fn id(formula: &[u8]) -> TheoremId {
    let mut formula = formula.to_vec();
    canonicalize(&mut formula);
    SHA256Hash::new(Sha256::digest(&formula).into())
}

fn formula(symbols: &[u8]) -> Formula {
    BytesM(symbols.to_vec())
}

fn proof(cites: &[TheoremId], text: &str) -> Proof {
    Proof {
        cites: VecM(cites.to_vec()),
        text: BytesM(text.as_bytes().to_vec()),
    }
}

// A commitment, computed here as a client off the chain would, from the layout `commitment`
// documents. Every proof in these tests checks it against the contract's own.
fn commitment_of(library: &ContractAddress, prover: &str, proof: &Proof) -> SHA256Hash {
    let mut hasher = Sha256::new();
    hasher.update(COMMITMENT_DOMAIN);
    hasher.update(library.as_ref());
    hasher.update(addr(prover).as_ref());
    hasher.update(*salt(prover));
    hasher.update([proof.cites.len() as u8]);
    for cite in proof.cites.iter() {
        hasher.update(**cite);
    }
    hasher.update(&proof.text.0);
    SHA256Hash::new(hasher.finalize().into())
}

/////////////////////// The theorems //////////////////////////////////////////////////////////

fn a1() -> TheoremId {
    id(LUKASIEWICZ[0])
}

fn a2() -> TheoremId {
    id(LUKASIEWICZ[1])
}

fn a3() -> TheoremId {
    id(LUKASIEWICZ[2])
}

// Identity, p → p, from A1 and A2.
const IDENTITY: &[u8] = b"Cpp";

fn identity() -> Proof {
    proof(
        &[a1(), a2()],
        "use 1 CCpCCpppCCpCppCpp
         use 0 CpCCppp
         mp 2 1
         use 0 CpCpp
         mp 4 3",
    )
}

// The same proof with `q` for `p`. It proves `Cqq`, which is identity again.
fn identity_in_q() -> Proof {
    proof(
        &[a1(), a2()],
        "use 1 CCqCCqqqCCqCqqCqq
         use 0 CqCCqqq
         mp 2 1
         use 0 CqCqq
         mp 4 3",
    )
}

// A syllogism, (q → r) → ((p → q) → (p → r)), from A1 and A2. In canonical form it is
// `CCpqCCrpCrq`.
const SYLLOGISM: &[u8] = b"CCqrCCpqCpr";

fn syllogism() -> Proof {
    proof(
        &[a1(), a2()],
        "use 1 CCpCqrCCpqCpr
         use 0 CCCpCqrCCpqCprCCqrCCpCqrCCpqCpr
         mp 1 2
         use 1 CCCqrCCpCqrCCpqCprCCCqrCpCqrCCqrCCpqCpr
         mp 3 4
         use 0 CCqrCpCqr
         mp 6 5",
    )
}

// Double negation, ¬¬p → p, from the three axioms, the syllogism and identity.
//
// With ¬¬p as a hypothesis, A1 gives ¬¬¬¬p → ¬¬p, and A3 twice turns that into ¬p → ¬¬¬p and
// then ¬¬p → p. The syllogism chains the three implications into ¬¬p → (¬¬p → p), and A2 with
// identity merges the two ¬¬p into one.
const DOUBLE_NEGATION: &[u8] = b"CNNpp";

fn double_negation() -> Proof {
    proof(
        &[a1(), a2(), a3(), id(SYLLOGISM), id(IDENTITY)],
        "use 0 CNNpCNNNNpNNp
         use 2 CCNNNNpNNpCNpNNNp
         use 2 CCNpNNNpCNNpp
         use 3 CCCNNNNpNNpCNpNNNpCCNNpCNNNNpNNpCNNpCNpNNNp
         mp 2 4
         mp 1 5
         use 3 CCCNpNNNpCNNppCCNNpCNpNNNpCNNpCNNpp
         mp 3 7
         mp 6 8
         use 1 CCNNpCNNppCCNNpNNpCNNpp
         mp 9 10
         use 4 CNNpNNp
         mp 12 11",
    )
}

// Peirce's law, ((p → q) → p) → p: a tautology nobody proves in these tests.
const PEIRCE: &[u8] = b"CCCpqpp";

// Identity for the formula of `n` negations of p, citing identity: a distinct theorem for each
// `n`, so that a crowd can each prove one.
fn negated_identity(n: usize) -> (Vec<u8>, Proof) {
    let negated = format!("{}p", "N".repeat(n));
    let theorem = format!("C{negated}{negated}");
    let text = format!("use 0 {theorem}");
    (theorem.into_bytes(), proof(&[id(IDENTITY)], &text))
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
    _codes: [MockContract; 2],
    library: ContractAddress,
    currency: ContractAddress,
    terms: Terms,
}

impl Fixture {
    fn new(people: &[&str]) -> Self {
        Self::with(Storage::Free, people)
    }

    // A library on Łukasiewicz's axioms, started at `start()`. Each of `people` holds currency,
    // and grants the library allowances on it and, under priced storage, on the native token for
    // the item fee.
    fn with(storage: Storage, people: &[&str]) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let founder = addr("founder");
        let people: Vec<_> = people.iter().map(|p| addr(p)).collect();
        let item_fee = match storage {
            Storage::Free => 0,
            Storage::Priced => {
                // The native token pays for its own balance and allowance rows, like any token.
                for who in people.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
                    env.setup_grant_storage_tokens(who, NATIVE as i64);
                }
                let prices = env.get_current_cost_model().as_xdr();
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte)
            }
        };

        let code = register_mock_contract(&env);
        let token_code = erc20::register_mock_contract(&env);
        let native = ERC20Client::new(&ADDRESS_NATIVE_TOKEN);

        // The currency, a block before the library starts.
        env.advance_block_at(start() - TimeSpan::from_secs(1));
        let mut currency = founder;
        let holders = people.clone();
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                currency = deploy_contract(&sha256_static!("currency"), token_code.as_hash());
                if storage == Storage::Priced {
                    native.transfer(&currency, NATIVE / 10);
                }
                ERC20MetadataClient::new(&currency).initialize(&founder, None, None, Some(0));
                for holder in &holders {
                    ERC20Client::new(&currency).mint(holder, 100 * BOUNTY);
                }
            }))
        })
        .assert_success();

        let terms = Terms {
            currency: Address::new(currency),
            item_fee,
        };

        // Deploy and start the library in one transaction, so nobody can start it first.
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let mut library = founder;
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                library = deploy_contract(&sha256_static!("library"), code.as_hash());
                if storage == Storage::Priced {
                    // For the library's own items, with room to spare.
                    native.transfer(&library, NATIVE / 100);
                }
                LibraryClient::new(&library).initialize(terms, axioms(&LUKASIEWICZ));
            }))
        })
        .assert_success();
        env.advance_block();

        for who in &people {
            let (who, library) = (*who, library);
            env.transact(|tx| {
                tx.call(&who).run(move || {
                    ERC20Client::new(&currency).adjust_allowance(&library, 100 * BOUNTY);
                    if item_fee > 0 {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&library, NATIVE / 2);
                    }
                })
            })
            .assert_success();
        }
        env.advance_block();

        Self {
            env,
            _codes: [code, token_code],
            library,
            currency,
            terms,
        }
    }

    // Run `f` against the library as `caller`, in the current block, and require it to succeed.
    fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(LibraryClient) -> R,
    ) -> TransactResult {
        let library = self.library;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(LibraryClient::new(&library))))
        });
        result.assert_success();
        result
    }

    // Run `f` as `caller` in the current block, without committing it yet: several of these
    // execute before any commits, which is how a test puts them in one block.
    fn pending(
        &self,
        caller: &str,
        f: impl FnOnce(LibraryClient) + 'static,
    ) -> MockTransactionHandler {
        let library = self.library;
        let mut tx = self.env.transaction().build();
        tx.call(&addr(caller))
            .run(AssertUnwindSafe(move || f(LibraryClient::new(&library))))
            .assert_success();
        tx
    }

    // The `error` a call as `caller` throws.
    fn refused(&self, caller: &str, error: QedError, f: impl FnOnce(LibraryClient) -> CallError) {
        self.call(caller, |c| {
            assert_eq!(f(c).try_as::<QedError>(), Some(error));
        });
    }

    // Commit, as `prover`, to `proof`. Checks the commitment against the contract's.
    fn commit(&self, prover: &str, proof: &Proof) {
        let (library, salt, proof) = (self.library, salt(prover), proof.clone());
        let hash = commitment_of(&library, prover, &proof);
        let who = addr(prover);
        self.call(prover, move |c| {
            assert_eq!(commitment(&library, &who, &salt, &proof), hash);
            c.commit(hash)
        });
    }

    // Prove, as `prover`, what they committed to.
    fn proven(&self, prover: &str, proof: &Proof) -> TheoremId {
        let (proof, salt) = (proof.clone(), salt(prover));
        self.call(prover, move |c| c.prove(proof, salt))
            .assert_return_as::<TheoremId>()
    }

    // Commit to `proof` as `prover`, and prove it in the next block.
    fn prove(&self, prover: &str, proof: &Proof) -> TheoremId {
        self.commit(prover, proof);
        self.env.advance_block();
        let id = self.proven(prover, proof);
        self.env.advance_block();
        id
    }

    // The error proving `proof` as `prover` throws, once they have committed to it.
    fn prove_refused(&self, prover: &str, proof: &Proof, error: QedError) {
        let (proof, salt) = (proof.clone(), salt(prover));
        self.refused(prover, error, move |c| {
            c.try_prove(proof, salt).unwrap_err()
        });
    }

    // The error checking `proof` throws.
    fn check_refused(&self, proof: &Proof, error: QedError) {
        let proof = proof.clone();
        self.refused("viewer", error, move |c| c.try_check(proof).unwrap_err());
    }

    fn theorem(&self, id: TheoremId) -> Option<Theorem> {
        self.call("viewer", move |c| c.theorem(id))
            .assert_return_as::<Option<Theorem>>()
    }

    fn citations(&self, id: TheoremId) -> i128 {
        self.call("viewer", move |c| c.citations(id))
            .assert_return_as::<i128>()
    }

    fn offer(&self, sponsor: &str, symbols: &[u8], amount: i128, expiry: TimePoint) -> TheoremId {
        let formula = formula(symbols);
        let id = self
            .call(sponsor, move |c| c.offer(formula, amount, expiry))
            .assert_return_as::<TheoremId>();
        self.env.advance_block();
        id
    }

    fn offer_refused(&self, sponsor: &str, symbols: &[u8], amount: i128, error: QedError) {
        let formula = formula(symbols);
        self.refused(sponsor, error, move |c| {
            c.try_offer(formula, amount, expiry()).unwrap_err()
        });
    }

    fn bounty(&self, id: TheoremId, sponsor: &str) -> Option<Bounty> {
        let sponsor = addr(sponsor);
        self.call("viewer", move |c| c.bounty(id, sponsor))
            .assert_return_as::<Option<Bounty>>()
    }

    // Claim, as `caller`, `sponsor`'s bounty on `id`.
    fn claim(&self, caller: &str, id: TheoremId, sponsor: &str) -> i128 {
        let sponsor = addr(sponsor);
        let paid = self
            .call(caller, move |c| c.claim(id, sponsor))
            .assert_return_as::<i128>();
        self.env.advance_block();
        paid
    }

    fn claim_refused(&self, id: TheoremId, sponsor: &str, error: QedError) {
        let sponsor = addr(sponsor);
        self.refused("viewer", error, move |c| {
            c.try_claim(id, sponsor).unwrap_err()
        });
    }

    fn refund(&self, sponsor: &str, id: TheoremId) -> i128 {
        let paid = self
            .call(sponsor, move |c| c.refund(id))
            .assert_return_as::<i128>();
        self.env.advance_block();
        paid
    }

    fn refund_refused(&self, sponsor: &str, id: TheoremId, error: QedError) {
        self.refused(sponsor, error, move |c| c.try_refund(id).unwrap_err());
    }

    fn balance(&self, token: &ContractAddress, holder: &ContractAddress) -> i128 {
        let (token, holder) = (*token, *holder);
        self.call("viewer", move |_| {
            ERC20Client::new(&token).get_balance_of(&holder)
        })
        .assert_return_as::<i128>()
    }

    // How much currency `holder` has, past the 100 bounties' worth each of `people` started with.
    fn earned(&self, holder: &str) -> i128 {
        self.balance(&self.currency, &addr(holder)) - 100 * BOUNTY
    }

    fn native(&self, holder: &ContractAddress) -> i128 {
        self.balance(&ADDRESS_NATIVE_TOKEN, holder)
    }
}

fn axioms(symbols: &[&[u8]]) -> VecM<Formula, MAX_AXIOMS> {
    VecM(symbols.iter().map(|axiom| formula(axiom)).collect())
}

// The codes of the conflicts that kept a transaction out of its block.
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

/////////////////////// Proving ///////////////////////////////////////////////////////////////////

// Alice proves identity from two axioms. The library records it, with her as its author, and
// counts a citation of each axiom.
#[test]
fn a_proof_adds_its_theorem() {
    let f = Fixture::new(&["alice"]);
    assert_eq!(f.theorem(id(IDENTITY)), None);

    f.commit("alice", &identity());
    f.env.advance_block();
    let (proof, salt) = (identity(), salt("alice"));
    let result = f.call("alice", move |c| c.prove(proof, salt));
    assert_eq!(result.assert_return_as::<TheoremId>(), id(IDENTITY));
    let proven = result.filter_events::<Proven>(&f.library);
    assert_eq!(proven.len(), 1);
    assert_eq!(&proven[0].payload().formula.0[..], IDENTITY);
    f.env.advance_block();

    let theorem = f.theorem(id(IDENTITY)).unwrap();
    assert_eq!(&theorem.formula.0[..], IDENTITY);
    assert_eq!(theorem.author, addr("alice"));
    assert!(theorem.proven_at > start());
    assert_eq!((f.citations(a1()), f.citations(a2())), (1, 1));
    assert_eq!(f.citations(a3()), 0);
}

// The axioms are theorems from the start, with no author.
#[test]
fn the_axioms_are_theorems_from_the_start() {
    let f = Fixture::new(&[]);
    let ids = f
        .call("viewer", |c| c.axioms())
        .assert_return_as::<VecM<TheoremId, MAX_AXIOMS>>();
    assert_eq!(ids.0, vec![a1(), a2(), a3()]);
    for (axiom, symbols) in ids.iter().zip(LUKASIEWICZ) {
        let theorem = f.theorem(*axiom).unwrap();
        assert_eq!(&theorem.formula.0[..], symbols);
        assert_eq!(theorem.author, ContractAddress::default());
    }
}

// The library grows by citing itself. Alice proves identity and Bob a syllogism, each from the
// axioms. A sponsor offers a bounty on double negation. Carol proves it in thirteen steps, citing
// Alice's and Bob's theorems, and the bounty is hers. Dave claims it for her, which pays her, not
// him.
#[test]
fn a_library_builds_on_its_own_theorems() {
    let f = Fixture::new(&["alice", "bob", "carol", "dave", "sponsor"]);
    let bounty = f.offer("sponsor", DOUBLE_NEGATION, BOUNTY, expiry());
    assert_eq!(bounty, id(DOUBLE_NEGATION));
    assert_eq!(f.earned("sponsor"), -BOUNTY);

    assert_eq!(f.prove("alice", &identity()), id(IDENTITY));
    assert_eq!(f.prove("bob", &syllogism()), id(SYLLOGISM));
    // Double negation cites the two before it could be proven: they must be in the library.
    assert_eq!(f.prove("carol", &double_negation()), bounty);
    assert_eq!(f.theorem(bounty).unwrap().author, addr("carol"));

    let result = f.call("dave", move |c| c.claim(bounty, addr("sponsor")));
    assert_eq!(result.assert_return_as::<i128>(), BOUNTY);
    let paid = result.filter_events::<Paid>(&f.library);
    assert_eq!(paid[0].payload().author, addr("carol"));
    f.env.advance_block();
    assert_eq!(f.earned("carol"), BOUNTY);
    assert_eq!(f.earned("dave"), 0);
    assert_eq!(f.bounty(bounty, "sponsor"), None);

    // Identity and the syllogism were cited once each, and the axioms by all three proofs.
    assert_eq!(f.citations(id(IDENTITY)), 1);
    assert_eq!(f.citations(id(SYLLOGISM)), 1);
    assert_eq!(f.citations(a1()), 3);
    assert_eq!(f.citations(a3()), 1);
}

// Theorems are kept in canonical form, with their variables renamed in order of appearance. Bob's
// syllogism is stored as `CCpqCCrpCrq`. Identity in `q` is identity, so once Alice has proven it
// in `p`, Bob's proof in `q` proves nothing new.
#[test]
fn a_theorem_is_kept_in_canonical_form() {
    let f = Fixture::new(&["alice", "bob"]);
    f.prove("bob", &syllogism());
    let theorem = f.theorem(id(SYLLOGISM)).unwrap();
    assert_eq!(&theorem.formula.0[..], b"CCpqCCrpCrq");

    f.prove("alice", &identity());
    f.commit("bob", &identity_in_q());
    f.env.advance_block();
    f.prove_refused("bob", &identity_in_q(), QedError::AlreadyProven);

    // A client computes an id off the chain, and gets what the contract computes.
    for symbols in [&b"Cqq"[..], b"Cpp", SYLLOGISM, PEIRCE] {
        let theirs = f
            .call("viewer", move |c| c.id_of(formula(symbols)))
            .assert_return_as::<TheoremId>();
        assert_eq!(theirs, id(symbols));
    }
    assert_eq!(id(b"Cqq"), id(IDENTITY));
}

// A proof reads the commitments as they stood when its block began. A commitment in the same
// block is not there yet, even one made earlier in the same transaction, and a proof with no
// commitment at all is refused.
#[test]
fn a_proof_needs_a_commitment_from_an_earlier_block() {
    let f = Fixture::new(&["alice"]);
    f.prove_refused("alice", &identity(), QedError::NotCommitted);

    let hash = commitment_of(&f.library, "alice", &identity());
    let mut both = f.pending("alice", move |c| {
        c.commit(hash);
        let error = c.try_prove(identity(), salt("alice")).unwrap_err();
        assert_eq!(error.try_as::<QedError>(), Some(QedError::NotCommitted));
    });
    let mut proving = f.pending("alice", move |c| {
        let error = c.try_prove(identity(), salt("alice")).unwrap_err();
        assert_eq!(error.try_as::<QedError>(), Some(QedError::NotCommitted));
    });
    assert_eq!(both.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(proving.try_commit_transaction(), TryCommitResult::Ok);
    drop((both, proving));
    f.env.advance_block();

    assert_eq!(f.proven("alice", &identity()), id(IDENTITY));
}

// Mallory watches for proofs, and copies Alice's as it is revealed: the proof, the salt, even the
// commitment. None of it helps, because Alice's commitment names Alice. Committing Alice's hash
// again does not stop Alice, whose proof reads it as the block began. By the time Mallory could
// commit to the proof in her own name and prove it a block later, the theorem is Alice's.
#[test]
fn a_copied_proof_proves_nothing_for_the_copier() {
    let f = Fixture::new(&["alice", "mallory", "sponsor"]);
    let bounty = f.offer("sponsor", IDENTITY, BOUNTY, expiry());
    let alices = commitment_of(&f.library, "alice", &identity());
    f.call("alice", move |c| c.commit(alices));
    // Mallory commits Alice's very hash too, in case it helps.
    f.call("mallory", move |c| c.commit(alices));
    f.env.advance_block();

    // In the block of Alice's proof, Mallory commits Alice's hash again, to make it look new. She
    // submits the proof as her own, with Alice's salt; and in one transaction, commits to it in her
    // own name and proves it.
    let mut refreshing = f.pending("mallory", move |c| c.commit(alices));
    let mut copying = f.pending("mallory", move |c| {
        let error = c.try_prove(identity(), salt("alice")).unwrap_err();
        assert_eq!(error.try_as::<QedError>(), Some(QedError::NotCommitted));
    });
    let mut proving = f.pending("alice", move |c| {
        c.prove(identity(), salt("alice"));
    });
    let hers = commitment_of(&f.library, "mallory", &identity());
    let mut racing = f.pending("mallory", move |c| {
        c.commit(hers);
        let error = c.try_prove(identity(), salt("mallory")).unwrap_err();
        assert_eq!(error.try_as::<QedError>(), Some(QedError::NotCommitted));
    });
    assert_eq!(refreshing.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(copying.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(racing.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(proving.try_commit_transaction(), TryCommitResult::Ok);
    drop((refreshing, copying, racing, proving));
    f.env.advance_block();

    // With her commitment in place, Mallory proves it in the next block. Alice was first.
    f.prove_refused("mallory", &identity(), QedError::AlreadyProven);
    assert_eq!(f.claim("mallory", bounty, "sponsor"), BOUNTY);
    assert_eq!(f.earned("alice"), BOUNTY);
    assert_eq!(f.earned("mallory"), 0);
}

// The contract checks every step, and refuses a proof with the reason it fails. A prover can learn
// it without committing, by simulating `check`.
#[test]
fn a_flawed_proof_is_refused_with_the_reason() {
    let f = Fixture::new(&["alice"]);
    let long = format!("{}p", "N".repeat(200));
    let cases = [
        (proof(&[a1()], "use 0"), QedError::Syntax),
        (proof(&[a1()], "use 0 CpCq"), QedError::NotAFormula),
        (proof(&[a1()], "use 1 CpCqp"), QedError::NoSuchCite),
        (proof(&[a1()], "use 0 CpCqp mp 1 2"), QedError::NoSuchStep),
        (proof(&[a1()], "use 0 CpCqq"), QedError::NotAnInstance),
        (
            proof(&[a1()], "use 0 CpCqp use 0 CqCpq mp 1 2"),
            QedError::NotModusPonens,
        ),
        (proof(&[a1(), a2()], "use 0 CpCqp"), QedError::UnusedCite),
        (
            proof(&[a1(), a1()], "use 0 CpCqp use 1 CqCpq"),
            QedError::RepeatedCite,
        ),
        (proof(&[id(IDENTITY)], "use 0 Cqq"), QedError::NoSuchTheorem),
        (
            proof(&[a1()], "use 0 CpCqp ".repeat(513).trim()),
            QedError::TooLong,
        ),
        // A formula in a proof may be as long as the proof, but a theorem has at most 256
        // symbols, and this one has 405.
        (
            proof(&[a1()], &format!("use 0 C{long}Cq{long}")),
            QedError::TooLong,
        ),
    ];
    for (proof, error) in cases {
        f.check_refused(&proof, error);
    }

    // A proof that checks returns its theorem, in canonical form.
    let checked = f
        .call("viewer", |c| c.check(syllogism()))
        .assert_return_as::<Formula>();
    assert_eq!(&checked.0[..], b"CCpqCCrpCrq");

    // Proving a flawed proof is refused the same way, and leaves nothing behind.
    let flawed = proof(&[a1()], "use 0 CpCqq");
    f.commit("alice", &flawed);
    f.env.advance_block();
    f.prove_refused("alice", &flawed, QedError::NotAnInstance);
    assert_eq!(f.citations(a1()), 0);
}

// A theorem is set exclusively, so two proofs of one theorem in one block cannot both commit: the
// first is its author, and the second conflicts. After that, a proof of it is refused.
#[test]
fn two_proofs_of_one_theorem_in_one_block_conflict() {
    let f = Fixture::new(&["alice", "bob"]);
    f.commit("alice", &identity());
    f.commit("bob", &identity_in_q());
    f.env.advance_block();

    let mut alice = f.pending("alice", |c| {
        c.prove(identity(), salt("alice"));
    });
    let mut bob = f.pending("bob", |c| {
        c.prove(identity_in_q(), salt("bob"));
    });
    assert_eq!(alice.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(bob.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((alice, bob));
    f.env.advance_block();

    assert_eq!(f.theorem(id(IDENTITY)).unwrap().author, addr("alice"));
    // Only the proof that landed counted its citations.
    assert_eq!(f.citations(a1()), 1);
    f.prove_refused("bob", &identity_in_q(), QedError::AlreadyProven);
}

// Thirty provers each prove a different theorem, every one of them citing identity, all in one
// block. Each writes only its own theorem, and adds one to identity's citations, and additions
// merge: all thirty land. It holds with storage priced, each prover paying the item fee into the
// library's native balance while the deposits come out of it.
#[test]
fn a_crowd_citing_one_theorem_lands_in_one_block() {
    for storage in [Storage::Free, Storage::Priced] {
        let crowd = names("prover", 30);
        let people: Vec<&str> = crowd.iter().map(String::as_str).chain(["alice"]).collect();
        let f = Fixture::with(storage, &people);
        f.prove("alice", &identity());

        for (n, prover) in crowd.iter().enumerate() {
            f.commit(prover, &negated_identity(n + 1).1);
        }
        f.env.advance_block();
        let mut txs: Vec<_> = crowd
            .iter()
            .enumerate()
            .map(|(n, prover)| {
                let salt = salt(prover);
                f.pending(prover, move |c| {
                    c.prove(negated_identity(n + 1).1, salt);
                })
            })
            .collect();
        for tx in &mut txs {
            assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
        }
        drop(txs);
        f.env.advance_block();

        assert_eq!(f.citations(id(IDENTITY)), 30);
        for (n, prover) in crowd.iter().enumerate() {
            let theorem = f.theorem(id(&negated_identity(n + 1).0)).unwrap();
            assert_eq!(theorem.author, addr(prover));
        }
    }
}

/////////////////////// Bounties //////////////////////////////////////////////////////////////////

// A bounty is only for a formula that a proof could win: a tautology, not yet a theorem. Since
// every theorem is a tautology, nobody could ever prove anything else.
#[test]
fn a_bounty_must_be_for_a_formula_a_proof_could_win() {
    let f = Fixture::new(&["alice", "sponsor"]);
    f.prove("alice", &identity());

    // p → q, and (p → q) → p, are false when p is true and q false.
    f.offer_refused("sponsor", b"Cpq", BOUNTY, QedError::NotATautology);
    f.offer_refused("sponsor", b"CCpqp", BOUNTY, QedError::NotATautology);
    // An axiom, under other names, and Alice's theorem.
    f.offer_refused("sponsor", b"CqCpq", BOUNTY, QedError::AlreadyProven);
    f.offer_refused("sponsor", b"Crr", BOUNTY, QedError::AlreadyProven);
    f.offer_refused("sponsor", b"Cp", BOUNTY, QedError::NotAFormula);
    f.offer_refused("sponsor", PEIRCE, 0, QedError::InvalidBounty);
    let past = start();
    let peirce = formula(PEIRCE);
    f.refused("sponsor", QedError::InvalidBounty, move |c| {
        c.try_offer(peirce, BOUNTY, past).unwrap_err()
    });

    // One bounty per sponsor on a formula: under other names it is the same formula.
    f.offer("sponsor", PEIRCE, BOUNTY, expiry());
    f.offer_refused("sponsor", b"CCCqpqq", BOUNTY, QedError::AlreadyOffered);
    assert_eq!(f.earned("sponsor"), -BOUNTY);
}

// Three sponsors offer on double negation in one block. Each writes only their own bounty, so all
// three land, and whoever proves it can claim all three.
#[test]
fn sponsors_offer_on_one_formula_together() {
    let sponsors = names("sponsor", 3);
    let people: Vec<&str> = sponsors
        .iter()
        .map(String::as_str)
        .chain(["alice", "bob", "carol"])
        .collect();
    let f = Fixture::new(&people);
    let mut txs: Vec<_> = sponsors
        .iter()
        .enumerate()
        .map(|(n, _)| {
            let amount = BOUNTY * (n as i128 + 1);
            f.pending(&sponsors[n], move |c| {
                c.offer(formula(DOUBLE_NEGATION), amount, expiry());
            })
        })
        .collect();
    for tx in &mut txs {
        assert_eq!(tx.try_commit_transaction(), TryCommitResult::Ok);
    }
    drop(txs);
    f.env.advance_block();

    f.prove("alice", &identity());
    f.prove("bob", &syllogism());
    let theorem = f.prove("carol", &double_negation());
    for sponsor in &sponsors {
        f.claim("carol", theorem, sponsor);
    }
    assert_eq!(f.earned("carol"), 6 * BOUNTY);
}

// A bounty is deleted exclusively, so two claims of it in one block cannot both commit: it pays
// once. After that, a claim is refused.
#[test]
fn a_bounty_pays_once() {
    let f = Fixture::new(&["alice", "sponsor", "other"]);
    let bounty = f.offer("sponsor", IDENTITY, BOUNTY, expiry());
    // Another sponsor's bounty, so that the library holds enough to pay twice.
    f.offer("other", IDENTITY, BOUNTY, expiry());
    f.prove("alice", &identity());

    let claim = move |c: LibraryClient| {
        c.claim(bounty, addr("sponsor"));
    };
    let mut a = f.pending("alice", claim);
    let mut b = f.pending("viewer", claim);
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert!(conflicts(b.try_commit_transaction()).contains(&DbConflictCode::ExclusiveLockDenied));
    drop((a, b));
    f.env.advance_block();

    assert_eq!(f.earned("alice"), BOUNTY);
    f.claim_refused(bounty, "sponsor", QedError::NoSuchBounty);
    assert_eq!(f.claim("alice", bounty, "other"), BOUNTY);
    assert_eq!(f.earned("alice"), 2 * BOUNTY);
}

// Claims of different bounties write different records, and each takes its amount out of the
// library's one balance of the currency. Both read the balance as the block began, and the token
// checks the total when they commit, so both land in one block, and the library ends with
// nothing.
#[test]
fn claims_of_different_bounties_land_together() {
    let f = Fixture::new(&["alice", "bob", "first", "second"]);
    let identity_bounty = f.offer("first", IDENTITY, BOUNTY, expiry());
    let syllogism_bounty = f.offer("second", SYLLOGISM, BOUNTY, expiry());
    f.prove("alice", &identity());
    f.prove("bob", &syllogism());

    let mut a = f.pending("alice", move |c| {
        c.claim(identity_bounty, addr("first"));
    });
    let mut b = f.pending("bob", move |c| {
        c.claim(syllogism_bounty, addr("second"));
    });
    assert_eq!(a.try_commit_transaction(), TryCommitResult::Ok);
    assert_eq!(b.try_commit_transaction(), TryCommitResult::Ok);
    drop((a, b));
    f.env.advance_block();

    assert_eq!((f.earned("alice"), f.earned("bob")), (BOUNTY, BOUNTY));
    assert_eq!(f.balance(&f.currency, &f.library), 0);
}

// Nobody proves Peirce's law. Until the bounty expires, it can neither be claimed nor refunded;
// after, the sponsor takes it back, once.
#[test]
fn a_bounty_nobody_wins_goes_back_to_its_sponsor() {
    let f = Fixture::new(&["sponsor"]);
    let bounty = f.offer("sponsor", PEIRCE, BOUNTY, expiry());
    f.claim_refused(bounty, "sponsor", QedError::NotProven);
    f.refund_refused("sponsor", bounty, QedError::NotExpired);
    f.refund_refused("viewer", bounty, QedError::NoSuchBounty);

    f.env.advance_block_at(expiry());
    let result = f.call("sponsor", move |c| c.refund(bounty));
    assert_eq!(result.assert_return_as::<i128>(), BOUNTY);
    assert_eq!(result.filter_events::<Refunded>(&f.library).len(), 1);
    f.env.advance_block();
    assert_eq!(f.earned("sponsor"), 0);
    f.refund_refused("sponsor", bounty, QedError::NoSuchBounty);
    f.claim_refused(bounty, "sponsor", QedError::NoSuchBounty);
}

// What decides a bounty is when its theorem was proven: before the expiry, it belongs to the
// prover, even if they claim it after; at or after, it goes back to the sponsor.
#[test]
fn a_bounty_belongs_to_a_proof_before_it_expires() {
    let f = Fixture::new(&["alice", "bob", "early", "late"]);
    let early = f.offer("early", IDENTITY, BOUNTY, expiry());
    let late = f.offer("late", SYLLOGISM, BOUNTY, expiry());

    f.prove("alice", &identity());
    f.env.advance_block_at(expiry());
    f.prove("bob", &syllogism());

    f.refund_refused("early", early, QedError::Claimable);
    assert_eq!(f.claim("viewer", early, "early"), BOUNTY);
    assert_eq!(f.earned("alice"), BOUNTY);

    f.claim_refused(late, "late", QedError::NotProven);
    assert_eq!(f.refund("late", late), BOUNTY);
    assert_eq!(f.earned("bob"), 0);
    assert_eq!(f.earned("late"), 0);
}

/////////////////////// Starting a library ////////////////////////////////////////////////////////

// A library's axioms must be tautologies, so nothing it proves can be false. Otherwise its
// founder could rig it, with an axiom that proves anything, to win every bounty offered in it.
#[test]
fn a_library_starts_on_sound_axioms() {
    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    env.advance_block_at(start());
    let currency = Address::new(addr("currency"));
    let terms = Terms {
        currency,
        item_fee: 0,
    };
    let refused = |name: &'static str, terms: Terms, axioms: VecM<Formula, MAX_AXIOMS>, error| {
        env.transact(|tx| {
            tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
                let nonce = SHA256Hash::new(Sha256::digest(name).into());
                let library = deploy_contract(&nonce, code.as_hash());
                let error_seen = LibraryClient::new(&library)
                    .try_initialize(terms, axioms)
                    .unwrap_err()
                    .try_as::<QedError>();
                assert_eq!(error_seen, Some(error), "{name}");
            }))
        })
        .assert_success();
    };
    // p → q is false when p is true and q false.
    refused(
        "false",
        terms,
        axioms(&[LUKASIEWICZ[0], b"Cpq"]),
        QedError::InvalidTerms,
    );
    refused("none", terms, axioms(&[]), QedError::InvalidTerms);
    refused("not one", terms, axioms(&[b"Cp"]), QedError::InvalidTerms);
    // The same axiom twice, under other names.
    refused(
        "twice",
        terms,
        axioms(&[b"CpCqp", b"CqCpq"]),
        QedError::InvalidTerms,
    );
    let native = Terms {
        currency: Address::new(ADDRESS_NATIVE_TOKEN),
        item_fee: 0,
    };
    refused(
        "native",
        native,
        axioms(&LUKASIEWICZ),
        QedError::InvalidTerms,
    );
    let negative = Terms {
        currency,
        item_fee: -1,
    };
    refused(
        "negative",
        negative,
        axioms(&LUKASIEWICZ),
        QedError::InvalidTerms,
    );

    // Meredith's single axiom implies Łukasiewicz's three, so a library on it alone can prove
    // every tautology too, though the proofs are longer. It starts once.
    let meredith: &[u8] = b"CCCCCpqCNrNsrtCCtpCsp";
    env.transact(|tx| {
        tx.call(&addr("founder")).run(AssertUnwindSafe(|| {
            let library = deploy_contract(&sha256_static!("meredith"), code.as_hash());
            let client = LibraryClient::new(&library);
            client.initialize(terms, axioms(&[meredith]));
            let error = client
                .try_initialize(terms, axioms(&[meredith]))
                .unwrap_err();
            assert_eq!(
                error.try_as::<QedError>(),
                Some(QedError::AlreadyInitialized)
            );
        }))
    })
    .assert_success();
}

/////////////////////// Fees //////////////////////////////////////////////////////////////////////

// The largest item the library stores fits what the item fee pays for: a theorem of 256 symbols.
#[test]
fn the_largest_item_fits_the_fee() {
    let longest = Theorem {
        formula: BytesM(vec![b'p'; MAX_FORMULA]),
        author: addr("alice"),
        proven_at: expiry(),
    };
    assert_eq!(encode_xdr(&longest).unwrap().len(), MAX_ITEM_BYTES as usize);
    let bounty = Bounty {
        formula: BytesM(vec![b'p'; MAX_FORMULA]),
        amount: i128::MAX,
        expiry: expiry(),
    };
    assert!(encode_xdr(&bounty).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// With storage priced, every call that stores something pays for it. The library's native balance
// never falls below what it had once it started: callers' item fees cover their commitments,
// theorems, citation counts and bounties, and a caller pays the fee once for each.
#[test]
fn callers_pay_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, &["alice", "bob", "carol", "sponsor"]);
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let library = f.native(&f.library);
    let before = |who: &str| f.native(&addr(who));
    let (alice, carol, sponsor) = (before("alice"), before("carol"), before("sponsor"));

    f.offer("sponsor", DOUBLE_NEGATION, BOUNTY, expiry());
    f.prove("alice", &identity());
    f.prove("bob", &syllogism());
    let theorem = f.prove("carol", &double_negation());
    assert!(f.native(&f.library) >= library);

    // A commitment, and a theorem citing two: four items for Alice. A commitment, and a theorem
    // citing five: seven for Carol. A bounty for the sponsor.
    assert_eq!(alice - f.native(&addr("alice")), 4 * fee);
    assert_eq!(carol - f.native(&addr("carol")), 7 * fee);
    assert_eq!(sponsor - f.native(&addr("sponsor")), fee);

    // Claiming deletes, and stores nothing.
    let before_claim = f.native(&f.library);
    f.claim("carol", theorem, "sponsor");
    assert!(f.native(&f.library) >= before_claim);
}
