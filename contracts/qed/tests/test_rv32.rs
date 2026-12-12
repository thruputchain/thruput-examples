//! Proofs up to the largest the contract accepts, compiled to RV32 and run by the mock executor:
//! the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, so it measures what a proof costs at each of the
//! contract's limits, and shows that the largest fits in the guest's memory. Run it with
//! `thruput test -p qed`, after building `qed` and `erc20`.

use qed::logic::{IMPLIES, MAX_CITES, MAX_COMPARED, MAX_FORMULA, MAX_PROOF, MAX_STEPS, variable};
use qed::*;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

fn salt() -> SHA256Hash {
    SHA256Hash::from([7; 32])
}

// The guest's stack: 30 KiB of its 64, by default.
const STACK: u32 = 30 * 1024;

// What each call cost, in gas, and the deepest stack it reached, in bytes.
#[derive(Debug)]
struct Cost {
    gas: u64,
    stack: u32,
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and what it cost.
fn run<T: Send + 'static>(env: &TestEnvironmentHandle, who: &str, f: impl Fn() -> T) -> (T, Cost) {
    let f = std::panic::AssertUnwindSafe(f);
    let out = Arc::new(Mutex::new(None));
    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named(who)).run(|| {
            let before = stats::gas_remaining();
            let value = (*f)();
            let used = before - stats::gas_remaining();
            *Arc::clone(&out).lock().unwrap() = Some((value, used));
        })
    });
    result.assert_success();
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max()
        .unwrap_or(0);
    env.advance_block();
    let (value, gas) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, Cost { gas, stack })
}

// `pattern` with each variable replaced by the formula `parts` gives it.
fn instance(pattern: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    pattern
        .iter()
        .flat_map(|&symbol| match variable(symbol) {
            Some(var) => parts[var].to_vec(),
            None => vec![symbol],
        })
        .collect()
}

fn text(formula: &[u8]) -> &str {
    std::str::from_utf8(formula).unwrap()
}

// The five steps that prove `CXX` for a formula `X`, as in the identity proof, numbered from
// `first`: A1 is cite 0 and A2 cite 1.
fn identity_steps(x: &[u8], first: usize) -> String {
    let xx = [&[IMPLIES][..], x, x].concat();
    format!(
        "use 1 {}\nuse 0 {}\nmp {} {}\nuse 0 {}\nmp {} {}\n",
        text(&instance(LUKASIEWICZ[1], &[x, &xx, x])),
        text(&instance(LUKASIEWICZ[0], &[x, &xx])),
        first + 1,
        first,
        text(&instance(LUKASIEWICZ[0], &[x, x])),
        first + 3,
        first + 2,
    )
}

// A formula of `len` symbols, using all eleven variables: an implication chain through them, then
// negations of the last.
fn with_every_variable(len: usize) -> Vec<u8> {
    let mut formula = Vec::new();
    for var in b'p'..b'z' {
        formula.extend([IMPLIES, var]);
    }
    formula.extend(std::iter::repeat_n(b'N', len - formula.len() - 1));
    formula.push(b'z');
    formula
}

struct Library {
    env: TestEnvironmentHandle,
    address: ContractAddress,
}

impl Library {
    // A library on Łukasiewicz's axioms, on the RV32 artifacts, with storage free.
    fn new() -> Self {
        let env = TestEnvironment::no_cost();
        env.advance_block_at(start());
        env.set_block_time_step(Some(TimeSpan::from_secs(1)));
        let token_code =
            env.setup_create_contract(&load_rv32_contract("../../target/thruput/erc20.rv32a"));
        let code = env.setup_create_contract(&load_rv32_contract("../../target/thruput/qed.rv32a"));
        let (address, _) = run(&env, "founder", || {
            let founder = ContractAddress::named("founder");
            let token = deploy_contract(&sha256_static!("currency"), &token_code);
            ERC20Client::new(&token).initialize(&founder);
            ERC20Client::new(&token).mint(&founder, 1_000);
            let library = deploy_contract(&sha256_static!("library"), &code);
            let terms = Terms {
                currency: Address::new(token),
                item_fee: 0,
            };
            let axioms = LUKASIEWICZ.map(|axiom| BytesM(axiom.to_vec()));
            LibraryClient::new(&library).initialize(terms, VecM(axioms.to_vec()));
            ERC20Client::new(&token).adjust_allowance(&library, 1_000);
            library
        });
        Self { env, address }
    }

    fn client(&self) -> LibraryClient {
        LibraryClient::new(&self.address)
    }

    fn id(&self, formula: &[u8]) -> TheoremId {
        let formula = BytesM(formula.to_vec());
        run(&self.env, "viewer", || self.client().id_of(formula.clone())).0
    }

    // Commit to `proof` and prove it in the next block. Returns the cost of the proof.
    fn prove(&self, cites: &[TheoremId], text: &str) -> Cost {
        let proof = Proof {
            cites: VecM(cites.to_vec()),
            text: BytesM(text.as_bytes().to_vec()),
        };
        let prover = ContractAddress::named("prover");
        let hash = run(&self.env, "prover", || {
            commitment(&self.address, &prover, &salt(), &proof)
        })
        .0;
        run(&self.env, "prover", || self.client().commit(hash));
        let (_, cost) = run(&self.env, "prover", || {
            self.client().prove(proof.clone(), salt())
        });
        assert!(cost.gas <= PROVE_GAS, "{} > {PROVE_GAS}", cost.gas);
        assert!(cost.stack <= STACK, "{} > {STACK}", cost.stack);
        cost
    }
}

/// The proofs of the native tests: identity, a syllogism, and double negation, which cites both.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_example_proofs_rv32() {
    let library = Library::new();
    let [a1, a2, a3] = LUKASIEWICZ.map(|axiom| library.id(axiom));
    let identity = library.prove(
        &[a1, a2],
        "use 1 CCpCCpppCCpCppCpp use 0 CpCCppp mp 2 1 use 0 CpCpp mp 4 3",
    );
    let syllogism = library.prove(
        &[a1, a2],
        "use 1 CCpCqrCCpqCpr use 0 CCCpCqrCCpqCprCCqrCCpCqrCCpqCpr mp 1 2 \
         use 1 CCCqrCCpCqrCCpqCprCCCqrCpCqrCCqrCCpqCpr mp 3 4 use 0 CCqrCpCqr mp 6 5",
    );
    let cites = [a1, a2, a3, library.id(b"CCqrCCpqCpr"), library.id(b"Cpp")];
    let double_negation = library.prove(
        &cites,
        "use 0 CNNpCNNNNpNNp use 2 CCNNNNpNNpCNpNNNp use 2 CCNpNNNpCNNpp \
         use 3 CCCNNNNpNNpCNpNNNpCCNNpCNNNNpNNpCNNpCNpNNNp mp 2 4 mp 1 5 \
         use 3 CCCNpNNNpCNNppCCNNpCNpNNNpCNNpCNNpp mp 3 7 mp 6 8 \
         use 1 CCNNpCNNppCCNNpNNpCNNpp mp 9 10 use 4 CNNpNNp mp 12 11",
    );
    println!("identity: {identity:?}");
    println!("syllogism: {syllogism:?}");
    println!("double negation: {double_negation:?}");
}

/// A proof at every limit at once: the longest text, citing the most theorems, each of the longest
/// formula, and proving a theorem of the longest formula. This is what a proof costs at most, and
/// it shows that the text, the cited formulas and the table of steps fit in the guest's memory.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_largest_proof_fits_the_guest_rv32() {
    let library = Library::new();
    let [a1, a2] = [LUKASIEWICZ[0], LUKASIEWICZ[1]].map(|axiom| library.id(axiom));
    let identity = library.id(b"Cpp");
    library.prove(
        &[a1, a2],
        "use 1 CCpCCpppCCpCppCpp use 0 CpCCppp mp 2 1 use 0 CpCpp mp 4 3",
    );

    // Fourteen theorems of 255 symbols, `CXX` for a long `X`, each an instance of identity.
    let mut cites = vec![a1, a2];
    let mut cited = Vec::new();
    for k in 1..=MAX_CITES - 2 {
        let x = [&b"N".repeat(k)[..], &with_every_variable(127 - k)].concat();
        let theorem = [&[IMPLIES][..], &x, &x].concat();
        assert_eq!(theorem.len(), MAX_FORMULA - 1);
        library.prove(&[identity], &format!("use 0 {}", text(&theorem)));
        cites.push(library.id(&theorem));
        cited.push(theorem);
    }

    // Use each of them, then fill the text with identity proofs for long formulas, the last of
    // which is the theorem: `CXX` with `X` of 127 symbols, all eleven variables.
    let mut proof: String = cited
        .iter()
        .enumerate()
        .map(|(k, theorem)| format!("use {} {}\n", k + 2, text(theorem)))
        .collect();
    let mut steps = cited.len();
    let x = with_every_variable(127);
    loop {
        let more = identity_steps(&[&b"NN"[..], &x].concat(), steps + 1);
        let last = identity_steps(&x, steps + 1 + 5);
        if proof.len() + more.len() + last.len() > MAX_PROOF {
            break;
        }
        proof += &more;
        steps += 5;
    }
    proof += &identity_steps(&x, steps + 1);
    let filler = MAX_PROOF - proof.len();
    proof += &" ".repeat(filler);
    assert_eq!(proof.len(), MAX_PROOF);

    let cost = library.prove(&cites, &proof);
    println!("the largest proof: {cost:?}");
}

/// The most steps a proof may have: 102 identity proofs and two more steps, in short formulas.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_most_steps_fit_the_guest_rv32() {
    let library = Library::new();
    let [a1, a2] = [LUKASIEWICZ[0], LUKASIEWICZ[1]].map(|axiom| library.id(axiom));
    let mut proof = String::new();
    let mut steps = 0;
    while steps + 5 <= MAX_STEPS - 2 {
        proof += &identity_steps(b"p", steps + 1);
        steps += 5;
    }
    // A1 for the last two, which makes the theorem new: Np → (q → Np).
    proof += "use 0 CNpCpNp use 0 CNpCqNp";
    steps += 2;
    assert_eq!(steps, MAX_STEPS);
    assert!(proof.len() <= MAX_PROOF);
    let cost = library.prove(&[a1, a2], &proof);
    println!("the most steps: {cost:?} in {} bytes", proof.len());
}

/// The most comparing a proof can make. An `mp` compares its first step's formula with the start
/// of its second's, so a long formula used again and again is compared again each time, up to
/// `MAX_COMPARED` bytes in all. Here `A` is an instance of A1 of 1,533 symbols, and `CACqA`
/// another, which together take most of the text, and 42 steps of `mp 1 2` each compare all of
/// `A`: 64,386 bytes.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_most_comparing_fits_the_guest_rv32() {
    let library = Library::new();
    let a1 = library.id(LUKASIEWICZ[0]);
    let t = [&b"N".repeat(764)[..], b"p"].concat();
    let a = instance(LUKASIEWICZ[0], &[&t, b"p"]);
    let caqa = instance(LUKASIEWICZ[0], &[&a, b"q"]);
    let mps = MAX_COMPARED / a.len();
    assert_eq!((a.len(), mps), (1_533, 42));
    let mut proof = format!("use 0 {}\nuse 0 {}\n", text(&a), text(&caqa));
    proof += &"mp 1 2\n".repeat(mps);
    proof += "use 0 CNpCqNp";
    assert!(proof.len() <= MAX_PROOF);
    let cost = library.prove(&[a1], &proof);
    println!(
        "the most comparing: {cost:?}, {} bytes compared, in {} bytes",
        a.len() * mps,
        proof.len()
    );
}

/// Offering a bounty checks the formula's truth table. The longest takes the most: a tautology of
/// 255 symbols, `CXX`, with all eleven variables, true in all 2,048 rows.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_largest_offer_fits_the_guest_rv32() {
    let library = Library::new();
    let x = with_every_variable(127);
    let formula = BytesM([&[IMPLIES][..], &x, &x].concat());
    let (_, cost) = run(&library.env, "founder", || {
        library
            .client()
            .offer(formula.clone(), 1, start() + TimeSpan::from_hours(1))
    });
    println!("the largest offer: {cost:?}");
    assert!(cost.gas <= OFFER_GAS, "{} > {OFFER_GAS}", cost.gas);
    assert!(cost.stack <= STACK, "{} > {STACK}", cost.stack);
}
