//! A Brainfuck interpreter for one run with no input: a program, a step budget, and the output it
//! must print.
//!
//! The rules every entry runs under:
//!
//! - The program is made of the seven instructions `+ - < > [ ] .` and nothing else. Brainfuck
//!   usually treats other bytes as comments, but a comment would only lengthen an entry, so here
//!   one is refused. There is no input, so `,` is refused too.
//! - The tape has [`TAPE`] cells of 8 bits, which wrap: `-` on 0 gives 255. The pointer starts in
//!   the middle, so a program may move either way first. Moving off either end is a miss.
//! - Every instruction executed is a step, a jump included. A run that has not ended after the
//!   budget is a miss.
//! - The run must print the target exactly. A wrong byte, or one past the end of the target, is a
//!   miss as soon as it is printed, so a run that goes wrong stops there.
//!
//! The interpreter allocates nothing: the tape and the bracket table are fixed-size arrays on the
//! stack, about 6 KiB.

/// The longest program an entry may be.
pub const MAX_PROGRAM: usize = 512;

/// The longest output a hole may ask for.
pub const MAX_TARGET: usize = 64;

/// Cells on the tape. The pointer starts at `TAPE / 2`.
pub const TAPE: usize = 4096;

/// Why a run did not print its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    /// The program is longer than [`MAX_PROGRAM`].
    TooLong,
    /// A byte that is not one of `+ - < > [ ] .`.
    BadInstruction,
    /// A `[` without its `]`, or a `]` without its `[`.
    UnmatchedBracket,
    /// The pointer moved off an end of the tape.
    FellOffTape,
    /// The run printed a byte the target does not have at that place.
    WrongOutput,
    /// The run ended before printing the whole target.
    TooShort,
    /// The run had not ended after its budget of steps.
    OutOfSteps,
}

/// Run `program` for at most `max_steps` steps, and return how many it took if it printed exactly
/// `target` and ended.
pub fn run(program: &[u8], target: &[u8], max_steps: u32) -> Result<u32, Miss> {
    let jumps = match_brackets(program)?;

    let mut tape = [0u8; TAPE];
    let mut cell = TAPE / 2;
    let mut printed = 0;
    let mut steps = 0;
    let mut at = 0;
    while at < program.len() {
        if steps == max_steps {
            return Err(Miss::OutOfSteps);
        }
        steps += 1;
        match program[at] {
            b'+' => tape[cell] = tape[cell].wrapping_add(1),
            b'-' => tape[cell] = tape[cell].wrapping_sub(1),
            b'>' => {
                cell += 1;
                if cell == TAPE {
                    return Err(Miss::FellOffTape);
                }
            }
            b'<' => {
                if cell == 0 {
                    return Err(Miss::FellOffTape);
                }
                cell -= 1;
            }
            b'.' => {
                if target.get(printed) != Some(&tape[cell]) {
                    return Err(Miss::WrongOutput);
                }
                printed += 1;
            }
            // Jump to the matching bracket, and carry on from the instruction after it.
            b'[' if tape[cell] == 0 => at = jumps[at] as usize,
            b']' if tape[cell] != 0 => at = jumps[at] as usize,
            _ => {}
        }
        at += 1;
    }

    if printed < target.len() {
        return Err(Miss::TooShort);
    }
    Ok(steps)
}

/// Check that `program` is made of instructions only, and pair its brackets: the entry for each
/// bracket is the place of its partner.
fn match_brackets(program: &[u8]) -> Result<[u16; MAX_PROGRAM], Miss> {
    if program.len() > MAX_PROGRAM {
        return Err(Miss::TooLong);
    }
    let mut jumps = [0u16; MAX_PROGRAM];
    // The places of the `[`s not yet closed, innermost last.
    let mut open = [0u16; MAX_PROGRAM];
    let mut depth = 0;
    for (at, &op) in program.iter().enumerate() {
        match op {
            b'+' | b'-' | b'<' | b'>' | b'.' => {}
            b'[' => {
                open[depth] = at as u16;
                depth += 1;
            }
            b']' => {
                if depth == 0 {
                    return Err(Miss::UnmatchedBracket);
                }
                depth -= 1;
                let start = open[depth];
                jumps[start as usize] = at as u16;
                jumps[at] = start;
            }
            _ => return Err(Miss::BadInstruction),
        }
    }
    if depth != 0 {
        return Err(Miss::UnmatchedBracket);
    }
    Ok(jumps)
}
