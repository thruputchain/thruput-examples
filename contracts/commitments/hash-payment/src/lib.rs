use std::error::Error;
use triton_vm::prelude::*;

type Word = BFieldElement;
const DOMAIN: u64 = 20261203;

#[derive(Clone)]
pub struct Opening {
    high: Word,
    low: Word,
    salt: [Word; 7],
}

impl Opening {
    pub fn new(amount: u64) -> Result<Self, getrandom::Error> {
        let mut salt = [Word::new(0); 7];
        for word in &mut salt {
            loop {
                let mut bytes = [0; 8];
                getrandom::fill(&mut bytes)?;
                let n = u64::from_le_bytes(bytes);
                if n < Word::P {
                    *word = Word::new(n);
                    break;
                }
            }
        }
        Ok(Self {
            high: Word::new(amount >> 32),
            low: Word::new(amount & u64::from(u32::MAX)),
            salt,
        })
    }

    /// Public reproducible seed for the contract example.
    pub fn genesis() -> Self {
        Self {
            high: Word::new(0),
            low: Word::new(34),
            salt: [Word::new(0); 7],
        }
    }

    pub fn amount(&self) -> u64 {
        (self.high.value() << 32) | self.low.value()
    }

    pub fn commitment_bytes(&self) -> [u8; 40] {
        bytes(&self.commitment()).try_into().unwrap()
    }

    /// Check a privately delivered opening against an invoice and recorded commitment.
    pub fn matches(&self, expected_amount: u64, recorded: &[u8; 40]) -> bool {
        self.amount() == expected_amount && self.commitment_bytes() == *recorded
    }

    fn witness_words(&self) -> impl Iterator<Item = Word> + '_ {
        [self.high, self.low]
            .into_iter()
            .chain(self.salt.iter().rev().copied())
    }

    fn commitment(&self) -> [Word; 5] {
        let mut input = [Word::new(0); 10];
        input[..3].copy_from_slice(&[Word::new(DOMAIN), self.low, self.high]);
        input[3..].copy_from_slice(&self.salt);
        Tip5::hash_10(&input)
    }
}

fn payment_program() -> Program {
    Program::from_code(include_str!("payment.tasm")).unwrap()
}

fn context<const N: usize>(ids: &[[u8; 32]; N]) -> Vec<Word> {
    ids.iter()
        .flat_map(|id| id.as_chunks::<4>().0)
        .map(|chunk| {
            let n = u32::from_le_bytes(*chunk);
            Word::from(n)
        })
        .collect()
}

fn bytes(words: &[Word]) -> Vec<u8> {
    words
        .iter()
        .flat_map(|word| word.value().to_le_bytes())
        .collect()
}

/// Public IDs are network, deployed contract, payer and four ordered recipients.
/// The six openings are the input, four invoice outputs and change.
pub fn prove_payment(ids: [[u8; 32]; 7], notes: [&Opening; 6]) -> Result<Vec<u8>, Box<dyn Error>> {
    let program = payment_program();
    let input = context(&ids);
    let mut output = Vec::new();
    let mut secret = Vec::new();
    for note in notes {
        output.extend(note.commitment());
        secret.extend(note.witness_words());
    }
    let expected = Claim::about_program(&program)
        .with_input(input.clone())
        .with_output(output);
    let (_, claim, proof) = triton_vm::prove_program(
        program,
        PublicInput::new(input),
        NonDeterminism::new(secret),
    )?;
    if expected != claim {
        return Err("unexpected public payment statement".into());
    }
    Stark::default().verify(&expected, &proof)?;
    Ok(bytes(&proof.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_program_and_genesis_match_guest() {
        assert_eq!(
            bytes(&payment_program().hash().values()),
            include_bytes!("../verifier/src/program-digest.bin").as_slice()
        );
        assert_eq!(
            &Opening::genesis().commitment_bytes(),
            include_bytes!("../guest/src/genesis.bin")
        );
    }
    fn run_fanout(notes: &[Opening; 6]) -> Result<Vec<Word>, VMError> {
        VM::run(
            payment_program(),
            PublicInput::new(context(&[[0; 32]; 7])),
            NonDeterminism::new(
                notes
                    .iter()
                    .flat_map(Opening::witness_words)
                    .collect::<Vec<_>>(),
            ),
        )
    }

    #[test]
    fn fanout_sums_all_five_unsigned_outputs() {
        let limb = u64::from(u32::MAX);
        for amounts in [
            [34, 5, 6, 3, 8, 12],
            [0; 6],
            [1 << 32, limb, 1, 0, 0, 0],
            [5 * limb, limb, limb, limb, limb, limb], // carry of four
            [u64::MAX, u64::MAX - 4, 1, 1, 1, 1],
            [9 << 32, 2 << 32, 1 << 32, 3 << 32, 2 << 32, 1 << 32],
        ] {
            let notes = amounts.map(|v| Opening::new(v).unwrap());
            let expected: Vec<_> = notes.iter().flat_map(Opening::commitment).collect();
            assert_eq!(run_fanout(&notes).unwrap(), expected);
        }
        for amounts in [
            [34, 5, 6, 3, 8, 11],             // missing unit
            [34, 5, 6, 3, 8, 13],             // extra unit
            [34, 5, 6, 3, 8, 12 + (1 << 32)], // same low limb, extra high unit
            [0, u64::MAX, 1, 0, 0, 0],        // wraps at 64 bits
            [0, Word::P, 0, 0, 0, 0],         // would balance modulo the base field
            [0, u64::MAX, u64::MAX, u64::MAX, u64::MAX, u64::MAX],
        ] {
            let notes = amounts.map(|v| Opening::new(v).unwrap());
            assert!(run_fanout(&notes).is_err(), "{amounts:?}");
        }
    }

    #[test]
    fn fanout_checks_both_limbs_of_every_note() {
        for i in 0..6 {
            for high in [true, false] {
                let mut notes = [0; 6].map(|_| Opening::new(0).unwrap());
                if high {
                    notes[i].high = Word::new(1 << 32);
                } else {
                    notes[i].low = Word::new(1 << 32);
                }
                let error = run_fanout(&notes).unwrap_err();
                assert!(
                    matches!(error.source,InstructionError::AssertionFailed(e) if e.id==Some(32))
                );
            }
        }
    }
}
