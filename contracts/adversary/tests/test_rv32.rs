//! Bounties on models up to the largest the contract accepts, compiled to RV32 and run by the mock
//! executor: the same path as on chain.
//!
//! `cargo test` runs the contract natively. This runs the artifact `thruput build` produced, in
//! the guest's 64 KiB and under its gas meter, so it measures what a claim costs on the largest
//! model, and shows that the model runs in the guest's memory, a chunk at a time. Run it with
//! `thruput test -p adversary`, after building `adversary` and `erc20`.

use adversary::model::{self, CHUNK, Chunk, Layer, MAX_INPUTS, MAX_LAYERS, MAX_WIDTH, Model};
use adversary::*;
use std::sync::{Arc, Mutex};
use thruput_erc20_if::ERC20Client;
use thruput_sdk::*;

fn start() -> TimePoint {
    TimePoint::UNIX_EPOCH + TimeSpan::from_secs(4_000_000_000)
}

// A small deterministic generator (SplitMix64), so every run measures the same models.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

// Run `f` as `who` in a transaction of its own, require it to succeed, and return what it
// returned and the gas it took.
fn run<T: Send + 'static>(
    env: &TestEnvironmentHandle,
    who: &str,
    f: impl Fn() -> T,
) -> (T, u64, Option<u32>) {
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
    // The deepest stack any call to the bounty reached.
    let stack = result
        .rv32_stack_usage_records()
        .iter()
        .filter_map(|record| record.bytes_used())
        .max();
    env.advance_block();
    let (value, used) = Arc::into_inner(out).unwrap().into_inner().unwrap().unwrap();
    (value, used, stack)
}

// A model of the given widths, with random weights and biases.
struct Network {
    model: Model,
    weights: Vec<u8>,
    biases: Vec<Vec<i32>>,
}

impl Network {
    fn random(rng: &mut Rng, inputs: u32, widths: &[u32]) -> Self {
        let last = widths.len() - 1;
        let model = Model {
            inputs,
            layers: VecM(
                widths
                    .iter()
                    .enumerate()
                    .map(|(index, &outputs)| Layer {
                        outputs,
                        shift: if index == last { 0 } else { 10 },
                    })
                    .collect(),
            ),
        };
        let weights = rng.bytes(model.weights() as usize);
        let biases = widths
            .iter()
            .map(|&outputs| {
                (0..outputs)
                    .map(|_| (rng.next() % (1 << 17)) as i32 - (1 << 16))
                    .collect()
            })
            .collect();
        Self {
            model,
            weights,
            biases,
        }
    }

    // The model of the native tests, which says which half of an 8 × 8 image is brighter.
    fn halves() -> Self {
        let top: Vec<u8> = (0..64).map(|i| u8::from(i < 32)).collect();
        let bottom: Vec<u8> = (0..64).map(|i| u8::from(i >= 32)).collect();
        Self {
            model: Model {
                inputs: 64,
                layers: VecM(vec![
                    Layer {
                        outputs: 2,
                        shift: 5,
                    },
                    Layer {
                        outputs: 2,
                        shift: 0,
                    },
                ]),
            },
            weights: [top, bottom, vec![1, 0, 0, 1]].concat(),
            biases: vec![vec![0, 0], vec![0, 0]],
        }
    }

    // The class the model gives `input`, natively, as the contract computes it.
    fn classify(&self, input: &[u8]) -> u32 {
        let chunks: Vec<Chunk> = self
            .weights
            .chunks(CHUNK)
            .map(|piece| {
                let mut chunk = [0; CHUNK];
                chunk[..piece.len()].copy_from_slice(piece);
                chunk
            })
            .collect();
        model::classify(
            &self.model,
            input,
            |chunk| chunks[chunk as usize],
            |layer| VecM(self.biases[layer as usize].clone()),
        )
    }
}

// Two inputs the model puts in different classes, and the first one's class. The inputs are
// noise over a random brightness, so that a model whose classes depend on brightness shows them.
fn two_classes(network: &Network, rng: &mut Rng) -> (Vec<u8>, u32, Vec<u8>) {
    let pixels = network.model.inputs as usize;
    let mut draw = || -> Vec<u8> {
        let level = rng.next() as u8;
        let noise = (rng.next() % 256) as u8;
        rng.bytes(pixels)
            .into_iter()
            .map(|byte| level.saturating_add(byte % noise.max(1)))
            .collect()
    };
    let reference = draw();
    let label = network.classify(&reference);
    for _ in 0..10_000 {
        let input = draw();
        if network.classify(&input) != label {
            return (reference, label, input);
        }
    }
    panic!("the model put 10,000 inputs in class {label}");
}

// What each step of a bounty cost, in gas, and the deepest stack its calls reached, in bytes.
#[derive(Debug, Default)]
struct Costs {
    upload: u64,
    add_point: u64,
    claim: u64,
    stack: u32,
}

// Run a bounty on `network` from start to a claim, on the RV32 artifacts.
fn bounty(network: &Network, rng: &mut Rng) -> Costs {
    let env = TestEnvironment::no_cost();
    env.advance_block_at(start());
    env.set_block_time_step(Some(TimeSpan::from_secs(1)));
    let token_code =
        env.setup_create_contract(&load_rv32_contract("../../target/thruput/erc20.rv32a"));
    let code =
        env.setup_create_contract(&load_rv32_contract("../../target/thruput/adversary.rv32a"));
    let mut costs = Costs::default();
    let mut deepest = |stack: Option<u32>| costs.stack = costs.stack.max(stack.unwrap_or(0));

    let terms = Terms {
        model: network.model.clone(),
        // Anything goes: a claim may be any input at all, so random search finds one.
        epsilon: 255,
        max_changed: network.model.inputs,
        prize: Prize {
            token: Address::new(ContractAddress::default()),
            amount: 1,
        },
        deadline: start() + TimeSpan::from_hours(1),
        commit_fee: 0,
    };
    let ((bounty, token), _, stack) = run(&env, "publisher", || {
        let publisher = ContractAddress::named("publisher");
        let token = deploy_contract(&sha256_static!("prize"), &token_code);
        ERC20Client::new(&token).initialize(&publisher);
        ERC20Client::new(&token).mint(&publisher, 1);
        let bounty = deploy_contract(&sha256_static!("bounty"), &code);
        let mut terms = terms.clone();
        terms.prize.token = Address::new(token);
        AdversaryClient::new(&bounty).initialize(terms);
        ERC20Client::new(&token).adjust_allowance(&bounty, 1);
        (bounty, token)
    });
    deepest(stack);
    let client = move || AdversaryClient::new(&bounty);

    let upload = MAX_UPLOAD as usize;
    for (index, piece) in network.weights.chunks(upload).enumerate() {
        let first = (index * upload / CHUNK) as u32;
        let (_, used, stack) = run(&env, "publisher", || {
            client().upload(first, BytesM(piece.to_vec()))
        });
        costs.upload = costs.upload.max(used);
        deepest(stack);
    }
    for (layer, biases) in network.biases.iter().enumerate() {
        run(&env, "publisher", || {
            client().set_biases(layer as u32, VecM(biases.clone()))
        });
    }

    // A point, and an input the model puts in another class.
    let (reference, label, input) = two_classes(network, rng);
    let (_, used, stack) = run(&env, "publisher", || {
        client().add_point(BytesM(reference.clone()), label)
    });
    costs.add_point = used;
    deepest(stack);
    run(&env, "publisher", || client().open());

    let entry = Entry {
        bounty,
        claimant: ContractAddress::named("claimant"),
        point: 0,
        input: BytesM(input.clone()),
        salt: SHA256Hash::from([7; 32]),
    };
    run(&env, "claimant", || client().commit(commitment(&entry)));
    let (class, used, stack) = run(&env, "claimant", || {
        client().claim(0, BytesM(input.clone()), SHA256Hash::from([7; 32]))
    });
    assert_eq!(class, network.classify(&input));
    costs.claim = used;
    deepest(stack);
    let (paid, _, _) = run(&env, "viewer", || {
        ERC20Client::new(&token).get_balance_of(&ContractAddress::named("claimant"))
    });
    assert_eq!(paid, 1);
    costs
}

/// The largest model the contract accepts: 784 inputs, then four layers of 128, 149,504 weights in
/// 150 chunks. A claim reads every chunk and does every multiplication, so this is what a claim
/// costs at most.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn the_largest_model_fits_the_guest_rv32() {
    let mut rng = Rng(1);
    let widths = [MAX_WIDTH; MAX_LAYERS as usize];
    let network = Network::random(&mut rng, MAX_INPUTS, &widths);
    assert_eq!(network.model.chunks(), model::MAX_CHUNKS);
    let costs = bounty(&network, &mut rng);
    println!("the largest model: {costs:?}");
    assert!(costs.claim <= CLAIM_GAS, "{} > {CLAIM_GAS}", costs.claim);
    assert!(
        costs.add_point <= CLAIM_GAS,
        "{} > {CLAIM_GAS}",
        costs.add_point
    );
}

/// Smaller models cost in proportion to their weights: an MNIST-sized one with a hidden layer of
/// 64, and the two-halves model of the native tests.
#[test]
#[ignore = "requires RV32 build — run via `thruput test`"]
fn smaller_models_cost_less_rv32() {
    let mut rng = Rng(2);
    let mnist = Network::random(&mut rng, 784, &[64, 10]);
    for (name, network) in [("784 → 64 → 10", mnist), ("64 → 2 → 2", Network::halves())] {
        let costs = bounty(&network, &mut rng);
        println!("{name}: {costs:?}");
        assert!(costs.claim <= CLAIM_GAS);
    }
}
