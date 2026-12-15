//! A crossword to test against, natively or as the RV32 artifact, and what a client does off
//! chain: building the dictionary's tree, and checking that a grid is a crossword.

#![allow(dead_code)]

use crossword::dictionary::{Proof, WORD_DOMAIN};
use crossword::grid::*;
use crossword::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use thruput_erc20_if::ERC20Client;
use thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN;
use thruput_sdk::*;

/// The native tokens each player starts with.
pub const NATIVE: i128 = 1_000_000_000_000;

pub fn addr(name: &str) -> ContractAddress {
    <ContractAddress as Named>::named(name)
}

pub fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}{i}")).collect()
}

pub fn grid(width: u32, height: u32) -> Grid {
    Grid { width, height }
}

pub fn word(letters: &str) -> Word {
    Word::try_from(letters).unwrap()
}

pub fn across(x: u32, y: u32, letters: &str) -> Placement {
    Placement {
        x,
        y,
        direction: Direction::Across,
        word: word(letters),
    }
}

pub fn down(x: u32, y: u32, letters: &str) -> Placement {
    Placement {
        x,
        y,
        direction: Direction::Down,
        word: word(letters),
    }
}

/////////////////////// The dictionary, as a client builds it /////////////////////////////////////

fn leaf(word: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(WORD_DOMAIN)
        .chain_update(word.as_bytes())
        .finalize()
        .into()
}

fn node(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    Sha256::new()
        .chain_update(low)
        .chain_update(high)
        .finalize()
        .into()
}

/// A dictionary's Merkle tree, built off chain from its word list.
pub struct Dictionary {
    // Each level of the tree, from the leaves up. A node without a sibling moves up unchanged.
    levels: Vec<Vec<[u8; 32]>>,
    index: HashMap<String, usize>,
}

impl Dictionary {
    pub fn new(words: &[&str]) -> Self {
        let index: HashMap<String, usize> = words
            .iter()
            .enumerate()
            .map(|(i, w)| (w.to_string(), i))
            .collect();
        assert_eq!(index.len(), words.len(), "a word listed twice");
        let mut levels = vec![words.iter().map(|w| leaf(w)).collect::<Vec<_>>()];
        while levels.last().unwrap().len() > 1 {
            let next = levels
                .last()
                .unwrap()
                .chunks(2)
                .map(|pair| match pair {
                    [a, b] => node(a, b),
                    [a] => *a,
                    _ => unreachable!(),
                })
                .collect();
            levels.push(next);
        }
        Self { levels, index }
    }

    /// The same words, in a tree `levels` deeper: as though each were one of 2^`levels` times as
    /// many. Every proof is that much longer, which is what the costliest placement measures.
    pub fn deepened(mut self, levels: usize) -> Self {
        for level in 0..levels {
            let root = self.levels.last().unwrap()[0];
            let filler = Sha256::digest(level.to_be_bytes()).into();
            // A node above the root, whose other child is filler.
            self.levels.last_mut().unwrap().push(filler);
            self.levels.push(vec![node(&root, &filler)]);
        }
        self
    }

    pub fn root(&self) -> SHA256Hash {
        SHA256Hash::new(self.levels.last().unwrap()[0])
    }

    /// The proof for `word`, which must be in the dictionary.
    pub fn proof(&self, word: &str) -> Proof {
        let mut at = self.index[word];
        let mut siblings = Vec::new();
        for level in &self.levels[..self.levels.len() - 1] {
            if let Some(sibling) = level.get(at ^ 1) {
                siblings.push(SHA256Hash::new(*sibling));
            }
            at /= 2;
        }
        Proof::try_from(siblings).unwrap()
    }

    pub fn contains(&self, word: &str) -> bool {
        self.index.contains_key(word)
    }
}

/// The words most tests play with.
pub const WORDS: &[&str] = &[
    "thruput",
    "crowd",
    "block",
    "chain",
    "write",
    "skew",
    "cross",
    "word",
    "grid",
    "letter",
    "merge",
    "clash",
    "runtime",
    "snapshot",
    "commit",
    "tx",
    "at",
    "to",
    "it",
    "on",
    "no",
    "cat",
    "cats",
    "car",
    "art",
    "tar",
    "rat",
    "hat",
    "hut",
    "nut",
    "net",
    "ten",
    "tin",
    "pin",
    "pit",
    "ape",
    "pea",
    "eat",
    "tea",
    "ate",
    "toe",
    "hot",
    "pot",
    "top",
    "opt",
    "pun",
    "run",
    "urn",
    "huts",
    "torn",
    "characterization",
    "internationalism",
];

/////////////////////// The fixture ///////////////////////////////////////////////////////////////

/// Whether storage is free, as in most of the tests, or priced as the network prices it, with
/// every placement paying the item fee for what it stores.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    Free,
    Priced,
}

/// Whether the crossword runs as the native mock, as in most of the tests, or as the RV32
/// artifact `thruput build` produced.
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

pub struct Fixture {
    pub env: TestEnvironmentHandle,
    _code: Option<MockContract>,
    pub crossword: ContractAddress,
    pub terms: Terms,
    pub dictionary: Dictionary,
}

impl Fixture {
    /// A crossword on `grid` and [`WORDS`], natively and with storage free, seeded with `seed` by
    /// "founder".
    pub fn new(grid: Grid, seed: Placement) -> Self {
        Self::with(
            Storage::Free,
            Code::Native,
            grid,
            Dictionary::new(WORDS),
            seed,
            &[],
        )
    }

    /// A crossword on `dictionary`, seeded with `seed`. Under priced storage, each of `players`
    /// holds native tokens and lets the crossword take its item fees.
    pub fn with(
        storage: Storage,
        code: Code,
        grid: Grid,
        dictionary: Dictionary,
        seed: Placement,
        players: &[&str],
    ) -> Self {
        let env = match storage {
            Storage::Free => TestEnvironment::no_cost(),
            Storage::Priced => TestEnvironment::default(),
        };
        let mut terms = Terms {
            grid,
            dictionary: dictionary.root(),
            item_fee: 0,
        };
        let founder = addr("founder");
        let players: Vec<_> = players.iter().map(|p| addr(p)).collect();
        if storage == Storage::Priced {
            // The native token pays for its own balance and allowance rows, like any token.
            for who in players.iter().chain([&founder, &ADDRESS_NATIVE_TOKEN]) {
                env.setup_grant_storage_tokens(who, NATIVE as i64);
            }
            let prices = env.get_current_cost_model().as_xdr();
            terms.item_fee =
                item_fee_needed(prices.base_data_item_cost, prices.bytestring_cost_per_byte);
        }
        let prices = env.get_current_cost_model();

        // The crossword's code, and the bytes a deployment of it pays for: none for the mock.
        let (mock, code_hash, code_bytes) = match code {
            Code::Native => {
                let mock = register_mock_contract(&env);
                let hash = *mock.as_hash();
                (Some(mock), hash, None)
            }
            Code::Rv32 => {
                let path = artifact("crossword.rv32a");
                let bytes = std::fs::metadata(&path).unwrap().len() as usize;
                (
                    None,
                    env.setup_create_contract(&load_rv32_contract(&path)),
                    Some(bytes),
                )
            }
        };

        // Deploy and start the crossword in one transaction, so nobody can start it first.
        let mut crossword = founder;
        let proof = dictionary.proof(std::str::from_utf8(seed.word.as_slice()).unwrap());
        let started = terms;
        env.transact(|tx| {
            tx.call(&founder).run(AssertUnwindSafe(|| {
                crossword = deploy_contract(&sha256_static!("crossword"), &code_hash);
                if storage == Storage::Priced {
                    // For the terms and the seed's items: the founder pays for those. An
                    // instance of the RV32 artifact pays for its code too, from its own tokens.
                    let code = code_bytes.map_or(0, |bytes| prices.contract_deployment_cost(bytes));
                    let items = started.item_fee * i128::from(MAX_ITEMS + 1);
                    ERC20Client::new(&ADDRESS_NATIVE_TOKEN).transfer(&crossword, items + code);
                }
                CrosswordClient::new(&crossword).initialize(started, seed, proof);
            }))
        })
        .assert_success();
        env.advance_block();

        if storage == Storage::Priced {
            for who in &players {
                let who = *who;
                env.transact(|tx| {
                    tx.call(&who).run(move || {
                        ERC20Client::new(&ADDRESS_NATIVE_TOKEN)
                            .adjust_allowance(&crossword, NATIVE / 2);
                    })
                })
                .assert_success();
            }
            env.advance_block();
        }

        Self {
            env,
            _code: mock,
            crossword,
            terms,
            dictionary,
        }
    }

    /// Move to the next block, where the last block's writes can be read.
    pub fn next(&self) {
        self.env.advance_block();
    }

    /// Run `f` against the crossword as `caller`, in the current block, and require it to
    /// succeed.
    pub fn call<R: WriteXDR>(
        &self,
        caller: &str,
        f: impl FnOnce(CrosswordClient) -> R,
    ) -> TransactResult {
        let crossword = self.crossword;
        let result = self.env.transact(|tx| {
            tx.call(&addr(caller))
                .run(AssertUnwindSafe(|| f(CrosswordClient::new(&crossword))))
        });
        result.assert_success();
        result
    }

    fn proof(&self, placement: &Placement) -> Proof {
        let letters = std::str::from_utf8(placement.word.as_slice()).unwrap();
        if self.dictionary.contains(letters) {
            self.dictionary.proof(letters)
        } else {
            Proof::default()
        }
    }

    /// Place a word as `player`, with its proof, and return its points.
    pub fn place(&self, player: &str, placement: Placement) -> u32 {
        let proof = self.proof(&placement);
        self.call(player, move |c| c.place(placement, proof))
            .assert_return_as()
    }

    /// Require placing a word as `player` to throw `error`.
    pub fn refused(&self, player: &str, placement: Placement, error: CrosswordError) {
        let proof = self.proof(&placement);
        self.call(player, move |c| {
            let thrown = c.try_place(placement, proof).unwrap_err();
            assert_eq!(thrown.try_as::<CrosswordError>(), Some(error));
        });
    }

    /// Place a word as `player` in the current block, without committing it yet: several of these
    /// execute before any commits, which is how a test puts them in one block.
    pub fn pending(&self, player: &str, placement: Placement) -> MockTransactionHandler {
        let crossword = self.crossword;
        let proof = self.proof(&placement);
        let mut tx = self.env.transaction().build();
        tx.call(&addr(player))
            .run(AssertUnwindSafe(move || {
                CrosswordClient::new(&crossword).place(placement, proof);
            }))
            .assert_success();
        tx
    }

    pub fn quote(&self, player: &str, placement: Placement) -> Quote {
        let proof = self.proof(&placement);
        self.call(player, move |c| c.quote(placement, proof))
            .assert_return_as()
    }

    pub fn score(&self, player: &str) -> u64 {
        let player = addr(player);
        self.call("viewer", move |c| c.score(player))
            .assert_return_as()
    }

    pub fn entry(&self, letters: &str) -> Option<Entry> {
        let word = word(letters);
        self.call("viewer", move |c| c.entry(word))
            .assert_return_as()
    }

    /// Every square, row by row, as of this block's start.
    pub fn squares(&self) -> Vec<Square> {
        let Grid { width, height } = self.terms.grid;
        let crossword = self.crossword;
        let mut squares = Vec::new();
        self.env
            .transact(|tx| {
                tx.call(&addr("viewer")).run(AssertUnwindSafe(|| {
                    let client = CrosswordClient::new(&crossword);
                    for y in 0..height {
                        for x in 0..width {
                            squares.push(client.square(x, y));
                        }
                    }
                }))
            })
            .assert_success();
        squares
    }

    /// The grid as text: a row a line, `.` for an empty square and `#` for a block.
    pub fn picture(&self) -> String {
        picture(self.terms.grid, &self.squares())
    }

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

pub fn picture(grid: Grid, squares: &[Square]) -> String {
    squares
        .chunks(grid.width as usize)
        .map(|row| {
            row.iter()
                .map(|square| match square.content {
                    EMPTY => '.',
                    BLOCK => '#',
                    _ => square.letter().unwrap(),
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/////////////////////// Checking a grid ///////////////////////////////////////////////////////////

/// Require `squares` to be a crossword of the words in `placed`: each word's letters are where it
/// was placed, with nothing extending it, every run of two or more letters across or down is one
/// of the words, and no word is on the grid twice.
pub fn assert_crossword(grid: Grid, squares: &[Square], placed: &[Placement]) {
    let at = |x: u32, y: u32| squares[grid.index(x, y) as usize].content;
    let letter =
        |x: u32, y: u32| grid.inside(x, y) && squares[grid.index(x, y) as usize].letter().is_some();

    let mut words = HashSet::new();
    let mut spans = HashSet::new();
    for p in placed {
        assert!(words.insert(p.word.clone()), "{:?} placed twice", p.word);
        let (dx, dy) = step(p.direction);
        for (k, l) in p.word.iter().enumerate() {
            let k = k as u32;
            assert_eq!(at(p.x + dx * k, p.y + dy * k), u32::from(*l), "{p:?}");
        }
        spans.insert((p.x, p.y, p.direction, p.word.len() as u32));
    }

    // Every maximal run of two or more letters, in each direction, is a placed word's span.
    for direction in [Direction::Across, Direction::Down] {
        let (dx, dy) = step(direction);
        for y in 0..grid.height {
            for x in 0..grid.width {
                let starts = letter(x, y) && !(x >= dx && y >= dy && letter(x - dx, y - dy));
                if !starts {
                    continue;
                }
                let mut len = 1;
                while letter(x + dx * len, y + dy * len) {
                    len += 1;
                }
                if len >= 2 {
                    assert!(
                        spans.contains(&(x, y, direction, len)),
                        "a run of {len} at ({x}, {y}) {direction:?} is no placed word:\n{}",
                        picture(grid, squares)
                    );
                }
            }
        }
    }
}

pub fn step(direction: Direction) -> (u32, u32) {
    match direction {
        Direction::Across => (1, 0),
        Direction::Down => (0, 1),
    }
}

/////////////////////// Randomness for tests //////////////////////////////////////////////////////

/// A small, seeded generator: the tests that use it are the same on every run.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}
