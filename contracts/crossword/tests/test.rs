mod common;

use common::*;
use crossword::grid::*;
use crossword::*;
use thruput_sdk::*;

// A 12 by 9 grid seeded with "thruput" across row 5, from column 2. Its letters' columns:
// t 2, h 3, r 4, u 5, p 6, u 7, t 8.
fn seeded() -> Fixture {
    Fixture::new(12, 9, across(2, 5, "thruput"))
}

fn rows(picture: &str) -> String {
    picture
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/////////////////////// Placing a word ////////////////////////////////////////////////////////////

// The seed goes on with a block at each end.
#[test]
fn the_seed_starts_the_grid() {
    let f = seeded();
    assert_eq!(
        f.picture(),
        rows(
            "
            ............
            ............
            ............
            ............
            ............
            .#thruput#..
            ............
            ............
            ............"
        )
    );
    assert_eq!(f.entry("thruput").unwrap().player, addr("founder"));
    assert_eq!(f.score("founder"), 0);
}

// A word that crosses a letter goes on, and scores a point for each of its letters.
#[test]
fn a_word_crosses_a_letter_and_scores_its_letters() {
    let f = seeded();
    assert_eq!(f.place("alice", down(3, 5, "hut")), 3);
    f.next();
    assert_eq!(f.score("alice"), 3);
    let entry = f.entry("hut").unwrap();
    assert_eq!((entry.player, entry.x, entry.y), (addr("alice"), 3, 5));
    assert_eq!(
        f.picture(),
        rows(
            "
            ............
            ............
            ............
            ............
            ...#........
            .#thruput#..
            ...u........
            ...t........
            ...#........"
        )
    );
}

#[test]
fn a_word_must_be_in_the_dictionary() {
    let f = seeded();
    // Not in it, so no proof leads to the root.
    f.refused("alice", down(3, 5, "hix"), CrosswordError::NotInDictionary);
    // In it, but proved with another word's proof.
    let proof = f.dictionary.proof("hat");
    let crossword = f.crossword;
    f.call("alice", move |_| {
        let thrown = CrosswordClient::new(&crossword)
            .try_place(down(3, 5, "hut"), proof)
            .unwrap_err();
        assert_eq!(
            thrown.try_as::<CrosswordError>(),
            Some(CrosswordError::NotInDictionary)
        );
    });
}

#[test]
fn a_word_is_lowercase_letters() {
    let f = seeded();
    f.refused("alice", down(3, 5, "h"), CrosswordError::BadWord);
    f.refused("alice", down(3, 5, "hUt"), CrosswordError::BadWord);
    f.refused("alice", down(3, 5, "h-t"), CrosswordError::BadWord);
}

#[test]
fn a_word_stays_on_the_grid() {
    let f = seeded();
    f.refused(
        "alice",
        down(3, 5, "characterization"),
        CrosswordError::OffTheGrid,
    );
    f.refused("alice", across(10, 0, "hut"), CrosswordError::OffTheGrid);
}

// Every word after the seed crosses a letter already on the grid.
#[test]
fn a_word_must_cross_a_letter() {
    let f = seeded();
    f.refused("alice", across(0, 0, "hut"), CrosswordError::Unconnected);
}

#[test]
fn a_word_goes_on_once() {
    let f = seeded();
    f.place("alice", down(3, 5, "hut"));
    f.next();
    f.refused("bob", down(7, 4, "hut"), CrosswordError::AlreadyPlaced);
}

#[test]
fn a_crossing_letter_must_agree() {
    let f = seeded();
    f.refused("alice", down(3, 5, "pit"), CrosswordError::Mismatch);
}

// Nothing goes on a block, so nothing extends a word.
#[test]
fn nothing_extends_a_word() {
    let f = seeded();
    // "at" down column 1 would put its "t" on the block before "thruput".
    f.refused("alice", down(1, 4, "at"), CrosswordError::Blocked);
}

// A new letter may not stand beside another without a word that joins them.
#[test]
fn letters_do_not_touch() {
    let f = seeded();
    f.place("alice", down(3, 5, "hut"));
    f.next();
    // "run" down column 4 would sit beside "hut": "uu" and "tn" across, which are no words.
    f.refused("bob", down(4, 5, "run"), CrosswordError::Touches);
}

// A joined edge is never joined again, so no word runs along another.
#[test]
fn a_word_does_not_run_along_another() {
    let f = seeded();
    f.place("alice", down(3, 5, "hut"));
    f.next();
    f.refused("bob", down(3, 5, "huts"), CrosswordError::Overlaps);
}

// A quote says what a placement would score and store, and throws as the placement would.
#[test]
fn a_quote_matches_the_placement() {
    let f = seeded();
    // "hut" stores its new letters "u" and "t", the squares left of them, which it cuts, and the
    // block below it. The block above it goes on a square the seed already wrote, cutting it from
    // the "h". With its entry and alice's first score, 7 items.
    let quote = f.quote("alice", down(3, 5, "hut"));
    assert_eq!((quote.points, quote.items, quote.fee), (3, 7, 0));
    f.place("alice", down(3, 5, "hut"));
    f.next();
    // Alice has a score now, so her next word of the same shape stores one less.
    let quote = f.quote("alice", down(6, 5, "pun"));
    assert_eq!(quote.items, 6);

    let crossword = f.crossword;
    let proof = f.dictionary.proof("hat");
    f.call("bob", move |_| {
        let thrown = CrosswordClient::new(&crossword)
            .try_quote(across(0, 0, "hat"), proof)
            .unwrap_err();
        assert_eq!(
            thrown.try_as::<CrosswordError>(),
            Some(CrosswordError::Unconnected)
        );
    });
}

/////////////////////// Many words in one block ///////////////////////////////////////////////////

// Words in different parts of the grid write different squares, so they land together, in either
// order.
#[test]
fn words_apart_land_in_one_block() {
    for reversed in [false, true] {
        let f = seeded();
        let mut words = vec![
            ("alice", down(3, 5, "hut")),
            ("bob", down(6, 5, "pun")),
            ("carol", down(8, 3, "art")),
        ];
        if reversed {
            words.reverse();
        }
        let txs = words.into_iter().map(|(p, w)| f.pending(p, w)).collect();
        assert_eq!(admitted(&commit_all(txs)), 3);
        f.next();
        assert_eq!(
            f.picture(),
            rows(
                "
                ............
                ............
                ........#...
                ........a...
                ...#..#.r...
                .#thruput#..
                ...u..u.#...
                ...t..n.....
                ...#..#....."
            )
        );
    }
}

// Two words that each fit the grid as the block began, but not together: "hut" and "run" side by
// side. Each cuts the edge between them by writing the other's square differently, so the runtime
// lets one land, whichever commits first. The other is refused from the next block.
#[test]
fn words_side_by_side_clash_and_one_lands() {
    for (first, second) in [("alice", "bob"), ("bob", "alice")] {
        let f = seeded();
        let word = |player: &str| match player {
            "alice" => down(3, 5, "hut"),
            _ => down(4, 5, "run"),
        };
        let results = commit_all(vec![
            f.pending(first, word(first)),
            f.pending(second, word(second)),
        ]);
        assert_eq!(results[0], TryCommitResult::Ok);
        assert_ne!(results[1], TryCommitResult::Ok);
        f.next();
        assert_eq!(f.score(first), 3);
        assert_eq!(f.score(second), 0);
        f.refused(second, word(second), CrosswordError::Touches);
        assert_crossword(
            f.terms.grid,
            &f.squares(),
            &[across(2, 5, "thruput"), word(first)],
        );
    }
}

// Two words that agree on every square they share both land: "at" and "on" across row 7, with one
// square between them, both write the same block there.
#[test]
fn words_that_share_a_block_both_land() {
    let f = seeded();
    f.place("alice", down(3, 5, "hut"));
    f.place("alice", down(6, 5, "pun"));
    f.next();

    let txs = vec![
        f.pending("bob", across(2, 7, "at")),
        f.pending("carol", across(5, 7, "on")),
    ];
    assert_eq!(admitted(&commit_all(txs)), 2);
    f.next();
    assert_eq!(
        f.picture(),
        rows(
            "
            ............
            ............
            ............
            ............
            ...#..#.....
            .#thruput#..
            ...u..u.....
            .#at#on#....
            ...#..#....."
        )
    );
}

// A player who sends one placement twice in one block, as a client that retries might, writes
// the same entry and squares twice, alike. The entry is written exclusively, so one lands, and the
// word scores once. Two players placing one word write different entries, so they clash anyway.
#[test]
fn a_word_placed_twice_in_one_block_lands_once() {
    let f = seeded();
    let txs = vec![
        f.pending("alice", down(3, 5, "hut")),
        f.pending("alice", down(3, 5, "hut")),
    ];
    assert_eq!(admitted(&commit_all(txs)), 1);
    f.next();
    assert_eq!(f.score("alice"), 3);

    let txs = vec![
        f.pending("alice", down(6, 5, "pun")),
        f.pending("bob", down(6, 5, "pun")),
    ];
    assert_eq!(admitted(&commit_all(txs)), 1);
    f.next();
    assert_eq!(f.score("alice") + f.score("bob"), 6);
}

// Two words that would cross at a square neither found a letter in write it differently, so one
// lands. The other crosses it from the next block.
#[test]
fn a_new_crossing_waits_a_block() {
    let f = seeded();
    f.place("alice", down(6, 5, "pun"));
    f.next();

    // "torn" crosses the "n" of "pun", and "hut" the "h" of "thruput": they meet at (3, 7), where
    // both put a "t".
    let txs = vec![
        f.pending("bob", across(3, 7, "torn")),
        f.pending("carol", down(3, 5, "hut")),
    ];
    assert_eq!(admitted(&commit_all(txs)), 1);
    f.next();
    assert_eq!(f.place("carol", down(3, 5, "hut")), 3);
    f.next();
    assert_eq!(
        f.picture(),
        rows(
            "
            ............
            ............
            ............
            ............
            ...#..#.....
            .#thruput#..
            ...u..u.....
            ..#torn#....
            ...#..#....."
        )
    );
}

// A player's placements in one block both add to their score.
#[test]
fn a_players_scores_in_one_block_add_up() {
    let f = seeded();
    let txs = vec![
        f.pending("alice", down(3, 5, "hut")),
        f.pending("alice", down(6, 5, "pun")),
    ];
    assert_eq!(admitted(&commit_all(txs)), 2);
    f.next();
    assert_eq!(f.score("alice"), 6);
}

/////////////////////// A crowd ///////////////////////////////////////////////////////////////////

// More words for the crowd to play with: short ones, which cross often.
const CROWD_WORDS: &[&str] = &[
    "ace",
    "act",
    "add",
    "age",
    "aid",
    "aim",
    "air",
    "all",
    "and",
    "ant",
    "any",
    "ape",
    "arc",
    "are",
    "arm",
    "art",
    "ash",
    "ask",
    "ate",
    "bad",
    "bag",
    "ban",
    "bar",
    "bat",
    "bed",
    "bee",
    "bet",
    "bid",
    "big",
    "bin",
    "bit",
    "bog",
    "bow",
    "box",
    "boy",
    "bud",
    "bug",
    "bun",
    "bus",
    "but",
    "buy",
    "cab",
    "can",
    "cap",
    "car",
    "cat",
    "cod",
    "cog",
    "con",
    "cot",
    "cow",
    "cry",
    "cub",
    "cup",
    "cut",
    "dab",
    "dam",
    "den",
    "dew",
    "did",
    "die",
    "dig",
    "dim",
    "dip",
    "doe",
    "dog",
    "dot",
    "dry",
    "due",
    "dug",
    "ear",
    "eat",
    "egg",
    "ego",
    "elf",
    "elm",
    "end",
    "era",
    "eve",
    "eye",
    "fan",
    "far",
    "fat",
    "fed",
    "fee",
    "few",
    "fig",
    "fin",
    "fit",
    "fix",
    "fly",
    "foe",
    "fog",
    "for",
    "fox",
    "fry",
    "fun",
    "fur",
    "gap",
    "gas",
    "gel",
    "gem",
    "get",
    "gin",
    "god",
    "got",
    "gum",
    "gun",
    "gut",
    "guy",
    "ham",
    "hat",
    "hen",
    "her",
    "hid",
    "him",
    "hip",
    "his",
    "hit",
    "hog",
    "hop",
    "hot",
    "how",
    "hub",
    "hue",
    "hug",
    "hut",
    "ice",
    "ill",
    "ink",
    "inn",
    "ion",
    "ivy",
    "jab",
    "jam",
    "jar",
    "jaw",
    "jet",
    "jog",
    "joy",
    "keg",
    "key",
    "kid",
    "kin",
    "kit",
    "lab",
    "lad",
    "lag",
    "lap",
    "law",
    "lay",
    "led",
    "leg",
    "let",
    "lid",
    "lie",
    "lip",
    "lit",
    "log",
    "lot",
    "low",
    "mad",
    "map",
    "mat",
    "men",
    "met",
    "mix",
    "mob",
    "mop",
    "mud",
    "mug",
    "nap",
    "net",
    "new",
    "nod",
    "nor",
    "not",
    "now",
    "nut",
    "oak",
    "oar",
    "oat",
    "odd",
    "off",
    "oil",
    "old",
    "one",
    "opt",
    "orb",
    "ore",
    "our",
    "out",
    "owl",
    "own",
    "pad",
    "pan",
    "pat",
    "paw",
    "pay",
    "pea",
    "peg",
    "pen",
    "pet",
    "pie",
    "pig",
    "pin",
    "pit",
    "pod",
    "pop",
    "pot",
    "pro",
    "pub",
    "pun",
    "pup",
    "put",
    "rag",
    "ram",
    "ran",
    "rap",
    "rat",
    "raw",
    "ray",
    "red",
    "rib",
    "rid",
    "rig",
    "rim",
    "rip",
    "rob",
    "rod",
    "rot",
    "row",
    "rub",
    "rug",
    "run",
    "rut",
    "sad",
    "sag",
    "sat",
    "saw",
    "say",
    "sea",
    "set",
    "sew",
    "she",
    "shy",
    "sin",
    "sip",
    "sir",
    "sit",
    "six",
    "ski",
    "sky",
    "sly",
    "sob",
    "son",
    "soy",
    "spa",
    "spy",
    "sub",
    "sum",
    "sun",
    "tab",
    "tag",
    "tan",
    "tap",
    "tar",
    "tax",
    "tea",
    "ten",
    "the",
    "tie",
    "tin",
    "tip",
    "toe",
    "ton",
    "too",
    "top",
    "toy",
    "try",
    "tub",
    "tug",
    "two",
    "urn",
    "use",
    "van",
    "vat",
    "vet",
    "via",
    "vow",
    "wad",
    "wag",
    "war",
    "was",
    "wax",
    "way",
    "web",
    "wed",
    "wet",
    "who",
    "why",
    "wig",
    "win",
    "wit",
    "woe",
    "won",
    "wow",
    "yak",
    "yam",
    "yes",
    "yet",
    "you",
    "zap",
    "zip",
    "zoo",
    "crossword",
    "able",
    "acre",
    "also",
    "area",
    "army",
    "away",
    "baby",
    "back",
    "ball",
    "band",
    "bank",
    "base",
    "bath",
    "bear",
    "beat",
    "been",
    "bell",
    "belt",
    "best",
    "bird",
    "blow",
    "blue",
    "boat",
    "body",
    "bone",
    "book",
    "born",
    "both",
    "bowl",
    "burn",
    "busy",
    "cake",
    "call",
    "calm",
    "came",
    "camp",
    "card",
    "care",
    "case",
    "cash",
    "cast",
    "cell",
    "chat",
    "chip",
    "city",
    "club",
    "coal",
    "coat",
    "code",
    "cold",
    "come",
    "cook",
    "cool",
    "cope",
    "copy",
    "core",
    "cost",
    "crew",
    "crop",
    "dark",
    "data",
    "date",
    "dawn",
    "dead",
    "deal",
    "dear",
    "debt",
    "deep",
    "deny",
    "desk",
    "dial",
    "diet",
    "disc",
    "dish",
    "door",
    "down",
    "draw",
    "drop",
    "drug",
    "dual",
    "duke",
    "dust",
    "duty",
    "each",
    "earn",
    "ease",
    "east",
    "easy",
    "edge",
    "else",
    "even",
    "ever",
    "exit",
    "face",
    "fact",
    "fail",
    "fair",
    "fall",
    "farm",
    "fast",
    "fate",
    "fear",
    "feed",
    "feel",
    "file",
    "fill",
    "film",
    "find",
    "fine",
    "fire",
    "firm",
    "fish",
    "five",
    "flat",
    "flow",
    "food",
    "foot",
    "form",
    "fort",
    "four",
    "free",
    "from",
    "fuel",
    "full",
    "fund",
    "gain",
    "game",
    "gate",
    "gave",
    "gear",
    "gift",
    "girl",
    "give",
    "glad",
    "goal",
    "goes",
    "gold",
    "golf",
    "gone",
    "good",
    "gray",
    "grew",
    "grey",
    "grow",
    "gulf",
    "hair",
    "half",
    "hall",
    "hand",
    "hang",
    "hard",
    "harm",
    "hate",
    "have",
    "head",
    "hear",
    "heat",
    "held",
    "hell",
    "help",
    "here",
    "hero",
    "high",
    "hill",
    "hire",
    "hold",
    "hole",
    "holy",
    "home",
    "hope",
    "host",
    "hour",
    "huge",
    "hung",
    "hunt",
    "hurt",
    "idea",
    "inch",
    "into",
    "iron",
    "item",
    "jack",
    "jane",
    "jean",
    "join",
    "jump",
    "jury",
    "just",
    "keen",
    "keep",
    "kent",
    "kept",
    "kick",
    "kill",
    "kind",
    "king",
    "knee",
    "knew",
    "know",
    "lack",
    "lady",
    "laid",
    "lake",
    "land",
    "lane",
    "last",
    "late",
    "lead",
];

// A crowd places words for twenty blocks, dozens a block, each one fitting the grid as the block
// began, and committed in a random order. Many clash, and the runtime turns those away. After every
// block, the grid is a crossword: every run of letters across or down is one placed word.
#[test]
fn a_crowd_keeps_the_grid_a_crossword() {
    let grid = Grid {
        width: 24,
        height: 24,
    };
    let f = Fixture::with(
        Storage::Free,
        Code::Native,
        grid.width,
        grid.height,
        Dictionary::new(CROWD_WORDS),
        across(7, 11, "crossword"),
        &[],
    );
    let mut rng = Rng::new(0x5eed);
    let mut placed = vec![across(7, 11, "crossword")];
    let (mut tried, mut landed) = (0, 0);

    for _ in 0..20 {
        // The grid as this block begins. A square never written reads as empty.
        let squares = f.squares();
        let read = |index: u32| Some(squares[index as usize]).filter(|s| *s != Square::EMPTY);
        let letters: Vec<(u32, u32, char)> = (0..grid.height)
            .flat_map(|y| (0..grid.width).map(move |x| (x, y)))
            .filter_map(|(x, y)| {
                squares[grid.index(x, y) as usize]
                    .letter()
                    .map(|l| (x, y, l))
            })
            .collect();
        let used: Vec<&[u8]> = placed.iter().map(|p| p.word.as_slice()).collect();

        // Every word through a letter on the grid that fits it as the block begins, and has not
        // been placed. Forty of them, at random, are this block's.
        let mut fitting = Vec::new();
        for &(x, y, letter) in &letters {
            for letters in CROWD_WORDS.iter().filter(|w| !used.contains(&w.as_bytes())) {
                for (offset, _) in letters.match_indices(letter) {
                    for direction in [Direction::Across, Direction::Down] {
                        let (dx, dy) = step(direction);
                        let offset = offset as u32;
                        let (Some(px), Some(py)) =
                            (x.checked_sub(dx * offset), y.checked_sub(dy * offset))
                        else {
                            continue;
                        };
                        let candidate = Placement {
                            x: px,
                            y: py,
                            direction,
                            word: word(letters),
                        };
                        if grid
                            .plan(&candidate, read)
                            .is_ok_and(|plan| plan.crossed > 0)
                        {
                            fitting.push(candidate);
                        }
                    }
                }
            }
        }
        rng.shuffle(&mut fitting);
        let mut candidates: Vec<(String, Placement)> = Vec::new();
        for candidate in fitting {
            if candidates.len() < 40 && candidates.iter().all(|(_, c)| c.word != candidate.word) {
                candidates.push((format!("player{}", rng.below(8)), candidate));
            }
        }
        rng.shuffle(&mut candidates);

        let txs = candidates
            .iter()
            .map(|(player, candidate)| f.pending(player, candidate.clone()))
            .collect();
        let results = commit_all(txs);
        for ((_, candidate), result) in candidates.iter().zip(&results) {
            if *result == TryCommitResult::Ok {
                placed.push(candidate.clone());
            }
        }
        tried += results.len();
        landed += admitted(&results);
        f.next();
        assert_crossword(grid, &f.squares(), &placed);
    }

    println!("{landed} of {tried} words landed:\n{}", f.picture());
    assert!(landed > 80, "{landed}");
    assert!(tried - landed > 400, "{}", tried - landed);
}

/////////////////////// Fees //////////////////////////////////////////////////////////////////////

#[test]
fn the_largest_item_fits_the_fee() {
    let entry = Entry {
        player: addr("alice"),
        x: MAX_SIDE - 1,
        y: MAX_SIDE - 1,
        direction: Direction::Down,
    };
    assert!(encode_xdr(&entry).unwrap().len() <= MAX_ITEM_BYTES as usize);
    let square = Square {
        content: u32::from(b'z'),
        east: Edge::Cut,
        south: Edge::Cut,
    };
    assert!(encode_xdr(&square).unwrap().len() <= MAX_ITEM_BYTES as usize);
    assert!(encode_xdr(&i128::MAX).unwrap().len() <= MAX_ITEM_BYTES as usize);
}

// With storage priced, every placement pays for what it stores, as its quote says, and the
// crossword's native balance never falls below what it started with.
#[test]
fn placements_pay_for_what_they_store() {
    let f = Fixture::with(
        Storage::Priced,
        Code::Native,
        12,
        9,
        Dictionary::new(WORDS),
        across(2, 5, "thruput"),
        &["alice", "bob"],
    );
    let fee = f.terms.item_fee;
    assert!(fee > 0);
    let float = f.native(&f.crossword);
    let alice = f.native(&addr("alice"));

    let hut = down(3, 5, "hut");
    let quote = f.quote("alice", hut.clone());
    assert_eq!(quote.fee, 7 * fee);
    f.place("alice", hut);
    f.next();
    assert_eq!(alice - f.native(&addr("alice")), quote.fee);
    assert!(f.native(&f.crossword) >= float);

    // "at" across row 7 stores less: the square above its "a" is already written, cut by "hut".
    let bob = f.native(&addr("bob"));
    let at = across(2, 7, "at");
    let quote = f.quote("bob", at.clone());
    f.place("bob", at);
    f.next();
    assert_eq!(bob - f.native(&addr("bob")), quote.fee);
    assert!(f.native(&f.crossword) >= float);
}

// The crossword holds no float for a block's items: each placement brings the fees for what it
// stores, so a dozen placements land in one block on the founder's float alone.
#[test]
fn a_block_of_placements_brings_its_own_fees() {
    let players = names("player", 12);
    let people: Vec<&str> = players.iter().map(String::as_str).collect();
    let f = Fixture::with(
        Storage::Priced,
        Code::Native,
        40,
        40,
        Dictionary::new(CROWD_WORDS),
        across(2, 20, "crossword"),
        &people,
    );
    // The founder's float covers the seed and a little over: less than one placement's items.
    let float = f.native(&f.crossword);
    assert!(float < f.terms.item_fee * i128::from(MAX_ITEMS), "{float}");

    // Down words through every other letter of "crossword", from row 20.
    let words = ["cat", "oak", "sea", "odd", "dog"];
    let columns = [2, 4, 6, 8, 10];
    let txs = words
        .iter()
        .zip(columns)
        .zip(&people)
        .map(|((w, x), p)| f.pending(p, down(x, 20, w)))
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 5);
    f.next();
    assert!(f.native(&f.crossword) > float);
}

/////////////////////// Starting //////////////////////////////////////////////////////////////////

#[test]
fn a_crossword_starts_once_on_terms_it_can_run() {
    let f = seeded();
    let terms = f.terms;
    let seed = across(0, 0, "hut");
    let proof = f.dictionary.proof("hut");
    let crossword = f.crossword;
    f.call("founder", move |_| {
        let thrown = CrosswordClient::new(&crossword)
            .try_initialize(terms, seed, proof)
            .unwrap_err();
        assert_eq!(
            thrown.try_as::<CrosswordError>(),
            Some(CrosswordError::AlreadyInitialized)
        );
    });

    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let hash = *code.as_hash();
    let broken: Vec<fn(&mut Terms)> = vec![
        |t| t.grid.width = 0,
        |t| t.grid.height = MAX_SIDE + 1,
        |t| t.item_fee = -1,
        |t| t.item_fee = i128::MAX,
    ];
    for (i, breaks) in broken.into_iter().enumerate() {
        let mut terms = f.terms;
        breaks(&mut terms);
        let proof = f.dictionary.proof("thruput");
        env.transact(|tx| {
            tx.call(&addr("founder")).run(move || {
                let fresh = deploy_contract(&SHA256Hash::new([i as u8; 32]), &hash);
                let thrown = CrosswordClient::new(&fresh)
                    .try_initialize(terms, across(2, 5, "thruput"), proof)
                    .unwrap_err();
                assert_eq!(
                    thrown.try_as::<CrosswordError>(),
                    Some(CrosswordError::InvalidTerms)
                );
            })
        })
        .assert_success();
    }
}

// Nothing works before the crossword starts.
#[test]
fn an_unstarted_crossword_refuses_words() {
    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let hash = *code.as_hash();
    env.transact(|tx| {
        tx.call(&addr("alice")).run(move || {
            let fresh = deploy_contract(&sha256_static!("unstarted"), &hash);
            let thrown = CrosswordClient::new(&fresh)
                .try_place(down(3, 5, "hut"), Default::default())
                .unwrap_err();
            assert_eq!(
                thrown.try_as::<CrosswordError>(),
                Some(CrosswordError::NotInitialized)
            );
        })
    })
    .assert_success();
}
