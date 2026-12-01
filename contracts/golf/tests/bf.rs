//! The interpreter on its own: the rules every entry runs under, and a check against a second,
//! simpler interpreter over random programs.

use golf::bf::{MAX_PROGRAM, Miss, TAPE, run};

const ENOUGH: u32 = 1_000_000;

// The program that sets each byte of `target` from the last, by `+` or `-`, whichever is
// shorter, and prints it. Long, but always right: what a golfer starts from.
fn naive(target: &[u8]) -> Vec<u8> {
    let mut program = Vec::new();
    let mut cell = 0u8;
    for &byte in target {
        let up = byte.wrapping_sub(cell);
        if up <= 128 {
            program.extend(std::iter::repeat_n(b'+', up as usize));
        } else {
            program.extend(std::iter::repeat_n(b'-', 256 - up as usize));
        }
        program.push(b'.');
        cell = byte;
    }
    program
}

#[test]
fn a_naive_program_prints_its_target() {
    let target = b"FORE!";
    let program = naive(target);
    assert_eq!(program.len(), 136);
    // One step for each instruction: the program has no loops.
    assert_eq!(run(&program, target, ENOUGH), Ok(136));
}

// Two well-known short programs. The second moves left of where it starts, which is why the
// pointer starts in the middle of the tape.
#[test]
fn known_hello_worlds_print() {
    let wikipedia =
        b"++++++++[>++++[>++>+++>+++>+<<<<-]>+>+>->>+[<]<-]>>.>---.+++++++..+++.>>.<-.<.+++.\
                      ------.--------.>>+.>++.";
    assert!(run(wikipedia, b"Hello World!\n", ENOUGH).is_ok());

    let short = b"+[-->-[>>+>-----<<]<--<---]>-.>>>+.>>..+++[.>]<<<<.+++.------.<<-.>>>>+.";
    assert_eq!(short.len(), 72);
    assert!(run(short, b"Hello, World!", ENOUGH).is_ok());
}

#[test]
fn cells_wrap() {
    assert_eq!(run(b"-.", &[255], ENOUGH), Ok(2));
    assert_eq!(run(b"-+.", &[0], ENOUGH), Ok(3));
}

// `+[<+]` walks left for ever, a cell every three steps (`<`, `+`, `]`), after two to start. A
// budget that runs out just before the step that would leave the tape shows how many cells there
// are on that side; one more step, and the run falls off.
#[test]
fn the_tape_has_ends() {
    let walk = |cells: usize| 2 + 3 * cells as u32;

    // `TAPE / 2` cells to the left of the start.
    let left = walk(TAPE / 2);
    assert_eq!(run(b"+[<+]", &[], left), Err(Miss::OutOfSteps));
    assert_eq!(run(b"+[<+]", &[], left + 1), Err(Miss::FellOffTape));

    // The start and `TAPE / 2 - 1` cells to the right of it.
    let right = walk(TAPE / 2 - 1);
    assert_eq!(run(b"+[>+]", &[], right), Err(Miss::OutOfSteps));
    assert_eq!(run(b"+[>+]", &[], right + 1), Err(Miss::FellOffTape));
}

#[test]
fn only_instructions_are_allowed() {
    // No comments, no whitespace, and no input.
    for program in [&b"+ ."[..], b"+a.", b",.", b"+.\n"] {
        assert_eq!(run(program, &[1], ENOUGH), Err(Miss::BadInstruction));
    }
}

#[test]
fn brackets_must_match() {
    for program in [&b"["[..], b"]", b"[]]", b"[[]", b"][", b"+[.]]["] {
        assert_eq!(run(program, &[], ENOUGH), Err(Miss::UnmatchedBracket));
    }
    // Matched, and nested. On a zero cell the outer loop is skipped whole, in one step.
    assert_eq!(run(b"[[][[]]]", &[], ENOUGH), Ok(1));
    assert_eq!(run(b"+[[-][[]]]", &[], ENOUGH), Ok(7));
}

#[test]
fn output_must_be_exactly_the_target() {
    // A wrong byte is a miss as soon as it is printed.
    assert_eq!(run(b"++.", &[1], ENOUGH), Err(Miss::WrongOutput));
    // So is a byte past the end of the target, even an infinite loop's: it stops there.
    assert_eq!(run(b"+.", &[], ENOUGH), Err(Miss::WrongOutput));
    assert_eq!(run(b"+.[.]", &[1], ENOUGH), Err(Miss::WrongOutput));
    // Ending early is a miss too.
    assert_eq!(run(b"+.", &[1, 1], ENOUGH), Err(Miss::TooShort));
    assert_eq!(run(b"", &[1], ENOUGH), Err(Miss::TooShort));
}

#[test]
fn every_instruction_is_a_step() {
    // `+`, `[`, `-`, `]`: the loop runs once, and its closing bracket falls through.
    assert_eq!(run(b"+[-]", &[], ENOUGH), Ok(4));
    // Two passes: `++`, then `[`, then `-` `]` twice.
    assert_eq!(run(b"++[-]", &[], ENOUGH), Ok(7));
    // A budget of exactly the steps a program takes is enough; one fewer is not.
    assert_eq!(run(b"++[-]", &[], 7), Ok(7));
    assert_eq!(run(b"++[-]", &[], 6), Err(Miss::OutOfSteps));
    // A loop that never ends runs out.
    assert_eq!(run(b"+[]", &[], ENOUGH), Err(Miss::OutOfSteps));
}

#[test]
fn a_program_has_a_longest() {
    let longest = vec![b'+'; MAX_PROGRAM];
    assert_eq!(run(&longest, &[], ENOUGH), Ok(MAX_PROGRAM as u32));
    let longer = vec![b'+'; MAX_PROGRAM + 1];
    assert_eq!(run(&longer, &[], ENOUGH), Err(Miss::TooLong));
}

/////////////////////// Against a second interpreter ////////////////////////////////////////////

// What a run did, as told by an interpreter that finds each bracket's partner by scanning for it,
// every time, with no table, and prints into a buffer rather than checking a target.
#[derive(Debug, PartialEq, Eq)]
enum Plain {
    Ended { output: Vec<u8>, steps: u32 },
    FellOff,
    OutOfSteps,
}

fn plain(program: &[u8], max_steps: u32) -> Plain {
    let mut tape = vec![0u8; TAPE];
    let (mut cell, mut at, mut steps) = (TAPE / 2, 0, 0);
    let mut output = Vec::new();
    while at < program.len() {
        if steps == max_steps {
            return Plain::OutOfSteps;
        }
        steps += 1;
        match program[at] {
            b'+' => tape[cell] = tape[cell].wrapping_add(1),
            b'-' => tape[cell] = tape[cell].wrapping_sub(1),
            b'>' if cell + 1 == TAPE => return Plain::FellOff,
            b'>' => cell += 1,
            b'<' if cell == 0 => return Plain::FellOff,
            b'<' => cell -= 1,
            b'.' => output.push(tape[cell]),
            b'[' if tape[cell] == 0 => {
                let mut depth = 1;
                while depth > 0 {
                    at += 1;
                    depth += match program[at] {
                        b'[' => 1,
                        b']' => -1,
                        _ => 0,
                    };
                }
            }
            b']' if tape[cell] != 0 => {
                let mut depth = 1;
                while depth > 0 {
                    at -= 1;
                    depth += match program[at] {
                        b']' => 1,
                        b'[' => -1,
                        _ => 0,
                    };
                }
            }
            _ => {}
        }
        at += 1;
    }
    Plain::Ended { output, steps }
}

// A small generator, so the test needs no dependency.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

// A random program with matched brackets, mostly `+` and `-` so that loops end often.
fn random_program(rng: &mut Rng) -> Vec<u8> {
    let mut program = Vec::new();
    let mut open = 0;
    for _ in 0..rng.below(60) {
        match rng.below(10) {
            0 => {
                program.push(b'[');
                open += 1;
            }
            1 if open > 0 => {
                program.push(b']');
                open -= 1;
            }
            2 => program.push(b'.'),
            3 => program.push(b'<'),
            4 => program.push(b'>'),
            5..=7 => program.push(b'+'),
            _ => program.push(b'-'),
        }
    }
    program.extend(std::iter::repeat_n(b']', open));
    program
}

// Over random programs, `run` agrees with the plain interpreter: a program that ends is accepted
// for exactly what it printed, in exactly the steps it took, and refused for anything else; one
// that runs off the tape or out of steps is refused for that.
#[test]
fn run_agrees_with_a_plain_interpreter() {
    const BUDGET: u32 = 2_000;
    let mut rng = Rng(0x5eed);
    let mut ended = 0;
    for _ in 0..20_000 {
        let program = random_program(&mut rng);
        match plain(&program, BUDGET) {
            Plain::Ended { output, steps } => {
                ended += 1;
                assert_eq!(run(&program, &output, BUDGET), Ok(steps), "{program:?}");
                assert_eq!(run(&program, &output, steps), Ok(steps));
                if steps > 0 {
                    assert_eq!(run(&program, &output, steps - 1), Err(Miss::OutOfSteps));
                }
                if let Some((last, rest)) = output.split_last() {
                    let wrong = [rest, &[last.wrapping_add(1)]].concat();
                    assert_eq!(run(&program, &wrong, BUDGET), Err(Miss::WrongOutput));
                    assert_eq!(run(&program, rest, BUDGET), Err(Miss::WrongOutput));
                }
                let longer = [&output[..], &[0]].concat();
                assert_eq!(run(&program, &longer, BUDGET), Err(Miss::TooShort));
            }
            Plain::FellOff => {
                // A run that goes wrong stops there, so give it whatever target: what it printed
                // before falling off is not known here, but falling off is reported unless it
                // printed a wrong byte first. With an empty target, any byte printed is wrong.
                let miss = run(&program, &[], BUDGET).unwrap_err();
                assert!(
                    matches!(miss, Miss::FellOffTape | Miss::WrongOutput),
                    "{program:?}"
                );
            }
            Plain::OutOfSteps => {
                let miss = run(&program, &[], BUDGET).unwrap_err();
                assert!(
                    matches!(miss, Miss::OutOfSteps | Miss::WrongOutput),
                    "{program:?}"
                );
            }
        }
    }
    // Most random programs end, so the comparison is mostly of the ones that matter.
    assert!(ended > 10_000, "{ended}");
}
