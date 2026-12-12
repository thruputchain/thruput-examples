//! The logic on its own, natively: the notation, instances, modus ponens, canonical forms, truth
//! tables and the proof checker. No contract runs here.

use qed::LUKASIEWICZ;
use qed::logic::*;

// A small deterministic generator (SplitMix64), so every run checks the same cases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    // A random formula over the first `variables` variables, at most `depth` operators deep.
    fn formula(&mut self, variables: usize, depth: u32) -> Vec<u8> {
        match if depth == 0 { 0 } else { self.below(4) } {
            0 | 1 => vec![b'p' + self.below(variables) as u8],
            2 => [vec![NOT], self.formula(variables, depth - 1)].concat(),
            _ => [
                vec![IMPLIES],
                self.formula(variables, depth - 1),
                self.formula(variables, depth - 1),
            ]
            .concat(),
        }
    }
}

// The truth of `formula` in row `row`, which sets variable `v` to bit `v` of `row`, worked out
// the slow way: recursively, one row at a time. Returns the value and the symbols read.
fn eval(formula: &[u8], row: u32) -> (bool, usize) {
    match formula[0] {
        IMPLIES => {
            let (a, used_a) = eval(&formula[1..], row);
            let (b, used_b) = eval(&formula[1 + used_a..], row);
            (!a || b, 1 + used_a + used_b)
        }
        NOT => {
            let (a, used) = eval(&formula[1..], row);
            (!a, 1 + used)
        }
        var => ((row >> (var - b'p')) & 1 == 1, 1),
    }
}

fn tautology_by_rows(formula: &[u8]) -> bool {
    (0..1u32 << VARIABLE_COUNT).all(|row| eval(formula, row).0)
}

fn canonical(formula: &[u8]) -> Vec<u8> {
    let mut formula = formula.to_vec();
    canonicalize(&mut formula);
    formula
}

/////////////////////// Notation ////////////////////////////////////////////////////////////////

#[test]
fn a_formula_is_written_operator_first() {
    for formula in [
        &b"p"[..],
        b"Np",
        b"Cpq",
        b"CpCqp",
        b"CCpCqrCCpqCpr",
        b"CCNpNqCqp",
        b"NNNNz",
    ] {
        assert!(is_formula(formula), "{}", String::from_utf8_lossy(formula));
    }
    for not_one in [
        &b""[..],
        b"C",
        b"Cp",
        b"N",
        b"pq",
        b"CpqN",
        b"Cpa",
        b"CpQ",
        b"Cp q",
        b"A",
    ] {
        assert!(!is_formula(not_one), "{}", String::from_utf8_lossy(not_one));
    }
    // A formula's length can be read off its start, whatever follows.
    assert_eq!(formula_len(b"CpqCrs"), Some(3));
    assert_eq!(formula_len(b"NNpN"), Some(3));
    assert_eq!(formula_len(b"CNp"), None);
}

#[test]
fn an_instance_replaces_each_variable_by_one_formula() {
    let a1 = LUKASIEWICZ[0];
    assert!(instance_of(a1, b"CpCqp"));
    assert!(instance_of(a1, b"CpCpp"));
    assert!(instance_of(a1, b"CCpqCNrCpq"));
    // p must stand for the same formula both times.
    assert!(!instance_of(a1, b"CpCqq"));
    assert!(!instance_of(a1, b"CCpqCrCqp"));
    // The shape must match: A1 is an implication whose consequent is an implication.
    assert!(!instance_of(a1, b"Cpq"));
    assert!(!instance_of(a1, b"CpNp"));
    // A variable may stand for anything, but a connective only for itself.
    assert!(instance_of(b"p", b"CCpqNr"));
    assert!(!instance_of(b"Np", b"Cpq"));
}

#[test]
fn modus_ponens_compares_bytes() {
    assert_eq!(modus_ponens(b"p", b"Cpq"), Some(&b"q"[..]));
    assert_eq!(modus_ponens(b"CpCpp", b"CCpCppCpp"), Some(&b"Cpp"[..]));
    assert_eq!(modus_ponens(b"q", b"Cpq"), None);
    assert_eq!(modus_ponens(b"p", b"Np"), None);
    // The minor premise must be the whole antecedent, not its start: no formula is the start of
    // another, so `Cp` followed by anything is never a match for `Cpq`'s antecedent `p`.
    assert_eq!(modus_ponens(b"Cpq", b"CCpqr"), Some(&b"r"[..]));
}

#[test]
fn a_canonical_form_names_variables_in_order() {
    assert_eq!(canonical(b"CqCrq"), b"CpCqp");
    assert_eq!(canonical(b"CCqrCCpqCpr"), b"CCpqCCrpCrq");
    assert_eq!(canonical(b"CzCzz"), b"CpCpp");
    assert_eq!(canonical(b"CpCqp"), b"CpCqp");
    // Connectives stay where they are.
    assert_eq!(canonical(b"NCNzNy"), b"NCNpNq");
}

/////////////////////// Truth tables ////////////////////////////////////////////////////////////

#[test]
fn the_axioms_and_classic_laws_are_tautologies() {
    for axiom in LUKASIEWICZ {
        assert!(tautology(axiom));
    }
    for law in [
        &b"Cpp"[..],              // identity
        b"CNNpp",                 // double negation
        b"CpNNp",                 // its converse
        b"CCCpqpp",               // Peirce's law
        b"CCpqCCqrCpr",           // hypothetical syllogism
        b"CCNppp",                // Clavius' law
        b"CNpCpq",                // from a contradiction, anything
        b"CCCCCpqCNrNsrtCCtpCsp", // Meredith's single axiom
    ] {
        assert!(tautology(law), "{}", String::from_utf8_lossy(law));
    }
    for not_law in [&b"p"[..], b"Cpq", b"CCpqp", b"CCpqCqp", b"Np", b"NCpp"] {
        assert!(!tautology(not_law), "{}", String::from_utf8_lossy(not_law));
    }
}

// The variables past the fifth are the ones a truth table takes several blocks of 32 rows for.
// A formula of all eleven, true but for one row, must be caught in its last block.
#[test]
fn a_truth_table_covers_every_row() {
    // p ∨ q ∨ … ∨ z, written ¬p → (¬q → … → z): false only when every variable is.
    let mut big_or = b"z".to_vec();
    for var in (b'p'..b'z').rev() {
        big_or = [&[IMPLIES, NOT, var][..], &big_or].concat();
    }
    assert!(!tautology(&big_or));
    // p → (q → … → (z → p)): true in every row.
    let mut weakened = b"p".to_vec();
    for var in (b'p'..=b'z').rev() {
        weakened = [&[IMPLIES, var][..], &weakened].concat();
    }
    assert!(tautology(&weakened));
    // And with the last variable alone deciding it: z → z, padded with the other ten.
    let mut padded = b"Czz".to_vec();
    for var in (b'p'..b'z').rev() {
        padded = [&[IMPLIES, var][..], &padded].concat();
    }
    assert!(tautology(&padded));
}

// The truth table worked out 32 rows at a time agrees with one worked out row by row.
#[test]
fn truth_tables_agree_with_a_row_by_row_evaluation() {
    let mut rng = Rng(1);
    let mut tautologies = 0;
    for round in 0..3_000 {
        let variables = 1 + round % VARIABLE_COUNT;
        let formula = rng.formula(variables, 1 + (round % 7) as u32);
        if formula.len() > MAX_FORMULA {
            continue;
        }
        let expected = tautology_by_rows(&formula);
        assert_eq!(
            tautology(&formula),
            expected,
            "{}",
            String::from_utf8_lossy(&formula)
        );
        tautologies += usize::from(expected);
    }
    assert!(tautologies > 100, "only {tautologies} tautologies");
}

/////////////////////// Proofs //////////////////////////////////////////////////////////////////

// p → p, from A1 and A2.
const IDENTITY: &str = "
    use 1 CCpCCpppCCpCppCpp
    use 0 CpCCppp
    mp 2 1
    use 0 CpCpp
    mp 4 3
";

#[test]
fn the_identity_proof_proves_identity() {
    let cites = [LUKASIEWICZ[0], LUKASIEWICZ[1]];
    assert_eq!(check(IDENTITY.as_bytes(), &cites), Ok(&b"Cpp"[..]));
    // Whitespace is whitespace.
    let one_line = IDENTITY.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(check(one_line.as_bytes(), &cites), Ok(&b"Cpp"[..]));
    // A proof of fewer steps proves less: the third step on its own.
    let three = "use 1 CCpCCpppCCpCppCpp use 0 CpCCppp mp 2 1";
    assert_eq!(check(three.as_bytes(), &cites), Ok(&b"CCpCppCpp"[..]));
}

#[test]
fn each_flaw_is_named() {
    let a1a2 = [LUKASIEWICZ[0], LUKASIEWICZ[1]];
    let a1 = [LUKASIEWICZ[0]];
    let cases: [(&str, &[&[u8]], Flaw); 14] = [
        ("", &a1, Flaw::Syntax),
        ("use", &a1, Flaw::Syntax),
        ("use 0", &a1, Flaw::Syntax),
        ("take 0 CpCqp", &a1, Flaw::Syntax),
        ("use x CpCqp", &a1, Flaw::Syntax),
        ("use 00000 CpCqp", &a1, Flaw::Syntax),
        ("use 0 CpCq", &a1, Flaw::NotAFormula),
        ("use 0 CpCqpp", &a1, Flaw::NotAFormula),
        ("use 1 CpCqp", &a1, Flaw::NoSuchCite),
        ("use 0 CpCqp mp 1 2", &a1, Flaw::NoSuchStep),
        ("use 0 CpCqp mp 0 1", &a1, Flaw::NoSuchStep),
        ("use 0 CpCqq", &a1, Flaw::NotAnInstance),
        ("use 0 CpCqp use 0 CqCpq mp 1 2", &a1, Flaw::NotModusPonens),
        ("use 0 CpCqp", &a1a2, Flaw::UnusedCite),
    ];
    for (text, cites, flaw) in cases {
        assert_eq!(check(text.as_bytes(), cites), Err(flaw), "{text:?}");
    }
    // A step may only name earlier steps, so it cannot name itself.
    assert_eq!(check(b"mp 1 1", &a1), Err(Flaw::NoSuchStep));
}

#[test]
fn a_proof_has_bounds() {
    let a1 = [LUKASIEWICZ[0]];
    let step = "use 0 CpCqp ";
    let most = step.repeat(MAX_STEPS);
    assert_eq!(check(most.as_bytes(), &a1), Ok(&b"CpCqp"[..]));
    let more = step.repeat(MAX_STEPS + 1);
    assert_eq!(check(more.as_bytes(), &a1), Err(Flaw::TooLong));
    let text = vec![b' '; MAX_PROOF + 1];
    assert_eq!(check(&text, &a1), Err(Flaw::TooLong));
    let cites = vec![LUKASIEWICZ[0]; MAX_CITES + 1];
    assert_eq!(check(step.as_bytes(), &cites), Err(Flaw::TooLong));
}

// An `mp` compares its first step's formula, so one long formula used by many steps is compared
// many times. Here `A` is an instance of A1 of 1,025 symbols, `CTCpT`. Sixty-three steps of
// `mp 1 2` compare 64,575 bytes, within the bound; a sixty-fourth would take them past it.
#[test]
fn modus_ponens_compares_a_bounded_amount() {
    let a1 = [LUKASIEWICZ[0]];
    let t = format!("{}p", "N".repeat(510));
    let a = format!("C{t}Cp{t}");
    assert_eq!(a.len(), 1_025);
    let start = format!("use 0 {a} use 0 C{a}Cq{a} ");
    let within = start.clone() + &"mp 1 2 ".repeat(63);
    let caqa = format!("Cq{a}");
    assert_eq!(check(within.as_bytes(), &a1), Ok(caqa.as_bytes()));
    assert!(63 * a.len() <= MAX_COMPARED && 64 * a.len() > MAX_COMPARED);
    let past = start + &"mp 1 2 ".repeat(64);
    assert!(past.len() <= MAX_PROOF);
    assert_eq!(check(past.as_bytes(), &a1), Err(Flaw::TooLong));
}

// A random proof from Łukasiewicz's axioms, written step by step, and the formula of each step.
// Instances substitute small random formulas, or earlier steps' formulas, which is what gives modus
// ponens something to work with; an `mp` is one of the pairs of steps it applies to.
fn random_proof(rng: &mut Rng) -> (String, Vec<Vec<u8>>) {
    let mut text = String::new();
    let mut formulas: Vec<Vec<u8>> = Vec::new();
    for _ in 0..1 + rng.below(30) {
        let pairs: Vec<(usize, usize)> = (0..formulas.len())
            .flat_map(|i| (0..formulas.len()).map(move |j| (i, j)))
            .filter(|&(i, j)| modus_ponens(&formulas[i], &formulas[j]).is_some())
            .collect();
        if !pairs.is_empty() && rng.below(2) == 0 {
            let (i, j) = pairs[rng.below(pairs.len())];
            let conclusion = modus_ponens(&formulas[i], &formulas[j]).unwrap().to_vec();
            text += &format!("mp {} {}\n", i + 1, j + 1);
            formulas.push(conclusion);
            continue;
        }
        let axiom = rng.below(3);
        let mut parts: Vec<Vec<u8>> = (0..3)
            .map(|_| {
                let small = formulas.iter().filter(|f| f.len() < 24).count();
                if small > 0 && rng.below(2) == 0 {
                    let pick = rng.below(small);
                    formulas
                        .iter()
                        .filter(|f| f.len() < 24)
                        .nth(pick)
                        .unwrap()
                        .clone()
                } else {
                    rng.formula(3, 2)
                }
            })
            .collect();
        // Make A1's and A2's antecedents an earlier step's formula now and then, so that modus
        // ponens can discharge them.
        if let Some(last) = formulas.last().filter(|f| f.len() < 40) {
            parts[0] = last.clone();
        }
        let instance: Vec<u8> = LUKASIEWICZ[axiom]
            .iter()
            .flat_map(|&symbol| match variable(symbol) {
                Some(var) => parts[var].clone(),
                None => vec![symbol],
            })
            .collect();
        text += &format!(
            "use {axiom} {}\n",
            String::from_utf8(instance.clone()).unwrap()
        );
        formulas.push(instance);
    }
    (text, formulas)
}

// Every proof the checker accepts proves a tautology: a random proof from the axioms does, and
// so does any proof the checker still accepts after a byte of it is changed. Each change either
// breaks the proof, or leaves one that proves something true.
#[test]
fn whatever_the_checker_accepts_is_true() {
    let mut rng = Rng(2);
    let mut mps = 0;
    let mut accepted_mutants = 0;
    for _ in 0..400 {
        let (text, formulas) = random_proof(&mut rng);
        let cites = LUKASIEWICZ;
        // A proof that does not use every axiom is flawed for that; skip those.
        let used = (0..3)
            .filter(|k| text.contains(&format!("use {k} ")))
            .count();
        if used < 3 {
            continue;
        }
        let conclusion = check(text.as_bytes(), &cites).unwrap();
        assert_eq!(conclusion, formulas.last().unwrap().as_slice());
        for formula in formulas.iter().filter(|f| f.len() <= MAX_FORMULA) {
            assert!(tautology_by_rows(formula));
        }
        mps += text.matches("mp ").count();

        let symbols = b"CNpqrs 0123456789";
        for _ in 0..20 {
            let mut mutant = text.clone().into_bytes();
            let at = rng.below(mutant.len());
            mutant[at] = symbols[rng.below(symbols.len())];
            if let Ok(conclusion) = check(&mutant, &cites) {
                accepted_mutants += 1;
                if conclusion.len() <= MAX_FORMULA {
                    assert!(
                        tautology(conclusion),
                        "{} proves {}",
                        String::from_utf8_lossy(&mutant),
                        String::from_utf8_lossy(conclusion)
                    );
                }
            }
        }
    }
    assert!(mps > 300, "only {mps} modus ponens steps");
    assert!(
        accepted_mutants > 100,
        "only {accepted_mutants} mutants accepted"
    );
}
