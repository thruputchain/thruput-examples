//! Classical propositional logic in Łukasiewicz's Polish notation, and a checker for proofs in it.
//!
//! A formula is a string of symbols, each operator written before its operands:
//!
//! - `C` and two formulas is an implication: `Cab` is a → b.
//! - `N` and a formula is a negation: `Na` is ¬a.
//! - Each of the eleven letters `p` to `z` is a variable.
//!
//! So `CpCqp` is p → (q → p), and `CCNpNqCqp` is (¬p → ¬q) → (q → p). A formula needs no
//! brackets, and no formula is the start of a longer one. That is what makes a proof cheap to
//! check. Modus ponens takes a formula `a` and an implication `Cab`, and concludes `b`. Written
//! out, `Cab` is `C`, then the symbols of `a`, then those of `b`, so checking the step is a
//! comparison of bytes, and its conclusion is the bytes that are left.
//!
//! A proof is text: steps separated by whitespace, numbered from 1, each proving one formula.
//!
//! - `use k f` proves the formula `f`, which must be an instance of cited theorem `k`, counting
//!   from 0: the theorem with each of its variables replaced, everywhere it appears, by a formula.
//! - `mp i j` is modus ponens: from step `i`'s `a` and step `j`'s `Cab`, it proves `b`.
//!
//! The last step's formula is what the proof proves. This one proves p → p from two axioms: cite 0
//! is `CpCqp` and cite 1 is `CCpCqrCCpqCpr`.
//!
//! ```text
//! use 1 CCpCCpppCCpCppCpp     1. (p → ((p → p) → p)) → ((p → (p → p)) → (p → p))
//! use 0 CpCCppp               2. p → ((p → p) → p)
//! mp 2 1                      3. (p → (p → p)) → (p → p)
//! use 0 CpCpp                 4. p → (p → p)
//! mp 4 3                      5. p → p
//! ```

use core::ops::RangeInclusive;

/// Implication: `C` and two formulas.
pub const IMPLIES: u8 = b'C';

/// Negation: `N` and a formula.
pub const NOT: u8 = b'N';

/// The variables, each one letter.
pub const VARIABLES: RangeInclusive<u8> = b'p'..=b'z';

/// How many variables there are: eleven.
pub const VARIABLE_COUNT: usize = (*VARIABLES.end() - *VARIABLES.start()) as usize + 1;

/// The most symbols a theorem may have. A formula in a proof may be longer.
pub const MAX_FORMULA: usize = 256;

/// The most bytes a proof's text may have.
pub const MAX_PROOF: usize = 8192;

/// The most steps a proof may have.
pub const MAX_STEPS: usize = 512;

/// The most theorems a proof may cite.
pub const MAX_CITES: usize = 16;

/// The most bytes a proof's `mp` steps may compare, in all: eight times the most text.
///
/// An `mp` compares its first step's formula with the start of its second's, so a long formula
/// used by many steps is compared again by each. Without this bound, 509 steps of one 1,533-symbol
/// formula would compare 780,000 bytes. A real proof compares a few thousand.
pub const MAX_COMPARED: usize = 8 * MAX_PROOF;

/// Why a proof does not prove anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flaw {
    /// The text is not a list of steps: an unknown word, a missing or malformed number, or no
    /// steps at all.
    Syntax,
    /// A `use` gives something that is not a formula.
    NotAFormula,
    /// A `use` names a cite the proof does not have.
    NoSuchCite,
    /// An `mp` names a step that is not an earlier one.
    NoSuchStep,
    /// A `use`'s formula is not an instance of its theorem.
    NotAnInstance,
    /// An `mp`'s second step is not an implication from its first.
    NotModusPonens,
    /// More than [`MAX_PROOF`] bytes, [`MAX_STEPS`] steps or [`MAX_CITES`] cites, or `mp` steps
    /// that compare more than [`MAX_COMPARED`] bytes.
    TooLong,
    /// A cited theorem no step uses.
    UnusedCite,
}

/// The variable `symbol` is, counting from `p` as 0, if it is one.
pub fn variable(symbol: u8) -> Option<usize> {
    VARIABLES
        .contains(&symbol)
        .then(|| usize::from(symbol - VARIABLES.start()))
}

/// The length of the formula that `symbols` start with, if they start with one.
pub fn formula_len(symbols: &[u8]) -> Option<usize> {
    // How many formulas are still needed to finish the one that starts at the beginning: an
    // implication needs two more, a negation one more, and a variable is one.
    let mut needed = 1usize;
    for (at, &symbol) in symbols.iter().enumerate() {
        match symbol {
            IMPLIES => needed += 1,
            NOT => {}
            _ if variable(symbol).is_some() => needed -= 1,
            _ => return None,
        }
        if needed == 0 {
            return Some(at + 1);
        }
    }
    None
}

/// Whether `symbols` are a formula, with nothing left over.
pub fn is_formula(symbols: &[u8]) -> bool {
    formula_len(symbols) == Some(symbols.len())
}

/// Whether `formula` is an instance of `pattern`: `pattern` with each of its variables replaced,
/// everywhere it appears, by one formula. Both must be formulas.
///
/// It reads `pattern` once, and each symbol of `formula` at most twice: once to find the formula a
/// variable stands for, and once to compare it with what the variable stood for before.
pub fn instance_of(pattern: &[u8], formula: &[u8]) -> bool {
    let mut stands_for: [Option<&[u8]>; VARIABLE_COUNT] = [None; VARIABLE_COUNT];
    let mut at = 0;
    for &symbol in pattern {
        let rest = &formula[at..];
        match variable(symbol) {
            Some(var) => {
                let Some(len) = formula_len(rest) else {
                    return false;
                };
                let part = &rest[..len];
                match stands_for[var] {
                    Some(before) if before != part => return false,
                    Some(_) => {}
                    None => stands_for[var] = Some(part),
                }
                at += len;
            }
            None => {
                if rest.first() != Some(&symbol) {
                    return false;
                }
                at += 1;
            }
        }
    }
    at == formula.len()
}

/// What modus ponens concludes from `minor`, a formula `a`, and `major`, a formula: if `major` is
/// `Cab`, the formula `b`.
///
/// A formula is never the start of a longer one, so if `major` is `C` followed by `minor`, the
/// rest of it is the formula `b`.
pub fn modus_ponens<'a>(minor: &[u8], major: &'a [u8]) -> Option<&'a [u8]> {
    major.strip_prefix(&[IMPLIES])?.strip_prefix(minor)
}

/// Rename `formula`'s variables in the order they first appear, to `p`, `q`, `r` and so on.
///
/// Formulas that differ only in the names of their variables have one canonical form, and the
/// library keeps each theorem in it.
pub fn canonicalize(formula: &mut [u8]) {
    let mut names = [None; VARIABLE_COUNT];
    let mut next = *VARIABLES.start();
    for symbol in formula.iter_mut() {
        if let Some(var) = variable(*symbol) {
            *symbol = *names[var].get_or_insert_with(|| {
                next += 1;
                next - 1
            });
        }
    }
}

/// Whether `formula` is true however its variables are set: whether it is a tautology. `formula`
/// must be a formula of at most [`MAX_FORMULA`] symbols.
///
/// It works out the formula's truth table 32 rows at a time, a bit for each row, reading the
/// formula from right to left with a stack of 32-bit words. Row `r` sets variable `v` to bit `v`
/// of `r`. Up to the first five variables, a column follows a fixed pattern within each block of
/// 32 rows; past them, a column is all ones or all zeros in a block. A formula with all eleven
/// variables takes 64 blocks.
pub fn tautology(formula: &[u8]) -> bool {
    const PATTERNS: [u32; 5] = [
        0xAAAA_AAAA,
        0xCCCC_CCCC,
        0xF0F0_F0F0,
        0xFF00_FF00,
        0xFFFF_0000,
    ];
    let variables = formula
        .iter()
        .filter_map(|&symbol| variable(symbol))
        .max()
        .map_or(0, |highest| highest + 1);
    let mut stack = [0u32; MAX_FORMULA];
    for block in 0..1u32 << variables.saturating_sub(PATTERNS.len()) {
        let mut depth = 0;
        for &symbol in formula.iter().rev() {
            match symbol {
                IMPLIES => {
                    // Read backwards, `Cab` leaves `a` on top of `b`.
                    let (a, b) = (stack[depth - 1], stack[depth - 2]);
                    depth -= 1;
                    stack[depth - 1] = !a | b;
                }
                NOT => stack[depth - 1] = !stack[depth - 1],
                _ => {
                    let var = variable(symbol).unwrap_or(0);
                    stack[depth] = match PATTERNS.get(var) {
                        Some(&pattern) => pattern,
                        None if (block >> (var - PATTERNS.len())) & 1 == 1 => u32::MAX,
                        None => 0,
                    };
                    depth += 1;
                }
            }
        }
        if stack[0] != u32::MAX {
            return false;
        }
    }
    true
}

/// Check the proof `text`, whose cited theorems are `cites`, and return what it proves: a slice of
/// `text`. See the [module documentation](self) for how a proof is written.
///
/// Every step's formula is a slice of the text: a `use` gives its formula, and an `mp` concludes
/// the end of an earlier step's. So the check copies nothing. A `use` reads its formula and its
/// theorem once, and an `mp` compares at most its first step's formula, up to [`MAX_COMPARED`]
/// bytes for all of them, so the check takes time in proportion to the text.
pub fn check<'a, C: AsRef<[u8]>>(text: &'a [u8], cites: &[C]) -> Result<&'a [u8], Flaw> {
    if text.len() > MAX_PROOF || cites.len() > MAX_CITES {
        return Err(Flaw::TooLong);
    }
    let mut words = text
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty());
    let mut steps = heapless::Vec::<&'a [u8], MAX_STEPS>::new();
    // Bit `k` is set once a step uses cite `k`.
    let mut used = 0u32;
    let mut compared = 0;
    while let Some(word) = words.next() {
        let formula = match word {
            b"use" => {
                let cite = number(words.next())?;
                let theorem = cites.get(cite).ok_or(Flaw::NoSuchCite)?.as_ref();
                let formula = words.next().ok_or(Flaw::Syntax)?;
                if !is_formula(formula) {
                    return Err(Flaw::NotAFormula);
                }
                if !instance_of(theorem, formula) {
                    return Err(Flaw::NotAnInstance);
                }
                used |= 1 << cite;
                formula
            }
            b"mp" => {
                let step = |word| {
                    let number = number(word)?;
                    let index = number.checked_sub(1).ok_or(Flaw::NoSuchStep)?;
                    steps.get(index).copied().ok_or(Flaw::NoSuchStep)
                };
                let minor = step(words.next())?;
                let major = step(words.next())?;
                compared += minor.len();
                if compared > MAX_COMPARED {
                    return Err(Flaw::TooLong);
                }
                modus_ponens(minor, major).ok_or(Flaw::NotModusPonens)?
            }
            _ => return Err(Flaw::Syntax),
        };
        steps.push(formula).map_err(|_| Flaw::TooLong)?;
    }
    let conclusion = steps.last().copied().ok_or(Flaw::Syntax)?;
    if used.count_ones() as usize != cites.len() {
        return Err(Flaw::UnusedCite);
    }
    Ok(conclusion)
}

/// A step or cite number: one to four decimal digits.
fn number(word: Option<&[u8]>) -> Result<usize, Flaw> {
    match word {
        Some(digits)
            if (1..=4).contains(&digits.len()) && digits.iter().all(u8::is_ascii_digit) =>
        {
            Ok(digits
                .iter()
                .fold(0, |number, digit| number * 10 + usize::from(digit - b'0')))
        }
        _ => Err(Flaw::Syntax),
    }
}
