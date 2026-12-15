//! The grid, and what placing a word on it writes.
//!
//! Pure: [`Grid::plan`] reads squares through a closure and returns the squares to write, so a
//! client can run it off chain, against the squares it has seen, before it places a word.
//!
//! # The rules
//!
//! A grid is a crossword when every run of two or more letters, across or down, is one word that
//! was placed there. A word keeps the grid a crossword by what it writes around itself:
//!
//! - **Blocks at its ends.** The squares just before and after the word take a block, on which no
//!   letter may ever go, so nothing can extend it.
//! - **Cuts beside its new letters.** A letter the word adds stands alone in the other direction
//!   until a word crosses it. So the two edges beside it, to the squares above and below an
//!   across word's letter, are cut: a letter may go on the far side of a cut edge only with a word
//!   that joins the edge, so crosses the letter.
//! - **Joins between its letters.** Each edge inside the word is joined. A joined edge is never
//!   joined again, so no other word runs along this one.
//!
//! A square's record holds its letter or block, and the edges to its east and south neighbours, so
//! each of these is a write to one square.
//!
//! # Why a word writes the squares it only needs to be empty
//!
//! Every transaction in a block reads the grid as the block began. Two words can each fit that
//! grid and still break it together: two across words in neighbouring rows, say, each with
//! nothing beside it as the block began, form a column of two letters that is no word. Neither
//! wrote a square the other wrote, so the runtime would let both land: the anomaly databases call
//! write skew.
//!
//! The cuts and blocks turn that clash into two writes to one square. The edge between the two
//! words is stored in the upper word's square: the upper word writes it with its letter, and the
//! lower word, cutting the edge, writes it empty. Different writes to one key conflict, and the
//! runtime lets one land. Identical writes to one key merge, so words that agree both land: two
//! across words in one row with one square between them both block that square, and both land in
//! the block.
//!
//! Clashes are found square by square, not word by word, so the rule is conservative: two words
//! that write a square differently clash even where they would fit together. Two new words that
//! would cross at a square neither found a letter in are one case; a word that blocks a square
//! that another's new letter cuts is another. Either way one lands, and the other fits from the
//! next block.

use alloc::vec::Vec;
use thruput_sdk::*;

/// The most squares a grid has along each side.
pub const MAX_SIDE: u32 = 1_024;

/// The fewest letters in a word.
pub const MIN_LEN: u32 = 2;

/// The most letters in a word.
pub const MAX_LEN: u32 = 16;

/// The most squares a word writes: one for each letter and each square beside it, and its two
/// ends.
pub const MAX_WRITES: u32 = 2 * MAX_LEN + 2;

/// A word: lowercase letters, `a` to `z`.
pub type Word = BytesM<MAX_LEN>;

/// Whether `word` is one a grid takes: [`MIN_LEN`] to [`MAX_LEN`] lowercase letters.
pub fn is_word(word: &Word) -> bool {
    (MIN_LEN as usize..=MAX_LEN as usize).contains(&word.len())
        && word.iter().all(u8::is_ascii_lowercase)
}

/// What a square holds before anything is placed on it.
pub const EMPTY: u32 = 0;

/// What a square holds when no letter may go on it: one just before or after a word.
pub const BLOCK: u32 = b'#' as u32;

/// The way a word reads.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(target_arch = "riscv32"), derive(core::hash::Hash))]
pub enum Direction {
    /// West to east: `x` grows.
    Across = 0,
    /// North to south: `y` grows.
    Down = 1,
}

/// The edge between two neighbouring squares.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    /// No word has joined or cut the edge yet.
    Open = 0,
    /// One word runs across the edge: both squares hold its letters.
    Join = 1,
    /// A letter on one side stands alone in this direction. Only a word that crosses it may put a
    /// letter on the other side, and it joins the edge.
    Cut = 2,
}

/// A square of the grid, and the edges to its east and south neighbours.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Square {
    /// [`EMPTY`], [`BLOCK`], or a letter from `a` to `z`, as its ASCII code.
    pub content: u32,
    pub east: Edge,
    pub south: Edge,
}

impl Square {
    /// A square nothing has been written to.
    pub const EMPTY: Square = Square {
        content: EMPTY,
        east: Edge::Open,
        south: Edge::Open,
    };

    /// The letter on the square, if one is.
    pub fn letter(&self) -> Option<char> {
        char::from_u32(self.content).filter(char::is_ascii_lowercase)
    }

    /// The edge to the next square of a word read `direction`.
    fn along(&mut self, direction: Direction) -> &mut Edge {
        match direction {
            Direction::Across => &mut self.east,
            Direction::Down => &mut self.south,
        }
    }

    /// The edge to the square beside this one, after it, for a word read `direction`: south of an
    /// across word, east of a down one.
    fn beside(&mut self, direction: Direction) -> &mut Edge {
        match direction {
            Direction::Across => &mut self.south,
            Direction::Down => &mut self.east,
        }
    }
}

/// A word to place: its letters, the square of its first letter, and the way it reads.
#[contract_type]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Placement {
    pub x: u32,
    pub y: u32,
    pub direction: Direction,
    pub word: Word,
}

/// A grid's size: `width` squares across, `height` down, each from 1 to [`MAX_SIDE`]. Square
/// `(0, 0)` is at the top left.
#[contract_type]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Grid {
    pub width: u32,
    pub height: u32,
}

/// Why a word cannot be placed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    /// It has fewer than [`MIN_LEN`] letters or more than [`MAX_LEN`], or a character that is not
    /// a lowercase letter.
    BadWord,
    /// A letter would be off the grid.
    OffTheGrid,
    /// A letter would go on a block.
    Blocked,
    /// A letter would go on a different letter.
    Mismatch,
    /// A letter would stand beside another, or just before or after the word, without a word
    /// that joins them.
    Touches,
    /// The word would run along another word.
    Overlaps,
}

/// A square to write, and whether nothing was stored there before: a new item.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Write {
    pub index: u32,
    pub square: Square,
    pub is_new: bool,
}

/// What placing a word writes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Plan {
    pub writes: Vec<Write>,
    /// How many letters it crosses: letters already on the grid that it shares.
    pub crossed: u32,
}

impl Direction {
    /// One square along the word: `(dx, dy)`.
    fn step(self) -> (u32, u32) {
        match self {
            Direction::Across => (1, 0),
            Direction::Down => (0, 1),
        }
    }
}

impl Grid {
    /// Whether this is a grid a crossword can run on.
    pub fn check(&self) -> bool {
        (1..=MAX_SIDE).contains(&self.width) && (1..=MAX_SIDE).contains(&self.height)
    }

    /// Whether square `(x, y)` is on the grid.
    pub fn inside(&self, x: u32, y: u32) -> bool {
        x < self.width && y < self.height
    }

    /// Where square `(x, y)` is stored: below [`MAX_SIDE`]² = 2²⁰.
    pub fn index(&self, x: u32, y: u32) -> u32 {
        y * self.width + x
    }

    /// What placing `placement` writes, on the grid as `read` gives it: the square stored at an
    /// index, or `None` where nothing is. Checks everything but the dictionary, and whether the
    /// word crosses another.
    pub fn plan(
        &self,
        placement: &Placement,
        mut read: impl FnMut(u32) -> Option<Square>,
    ) -> Result<Plan, Fault> {
        if !is_word(&placement.word) {
            return Err(Fault::BadWord);
        }
        let word = placement.word.as_slice();
        let len = word.len() as u32;

        let direction = placement.direction;
        let (dx, dy) = direction.step();
        let (x, y) = (placement.x, placement.y);
        // The caller picks `x` and `y`, so this saturates; anything past the grid is refused next.
        // After that, every square below is within a square of the grid.
        let (last_x, last_y) = (
            x.saturating_add(dx * (len - 1)),
            y.saturating_add(dy * (len - 1)),
        );
        if !self.inside(x, y) || !self.inside(last_x, last_y) {
            return Err(Fault::OffTheGrid);
        }

        let mut writes = Vec::with_capacity(MAX_WRITES as usize);
        let mut load = |x: u32, y: u32| {
            let index = self.index(x, y);
            let stored = read(index);
            (index, stored, stored.unwrap_or(Square::EMPTY))
        };

        // The ends: a block on each, so nothing extends the word. Off the grid, nothing can.
        let before = (x.checked_sub(dx), y.checked_sub(dy));
        let after = (Some(last_x + dx), Some(last_y + dy));
        for (x, y) in [before, after] {
            let (Some(x), Some(y)) = (x, y) else {
                continue;
            };
            if !self.inside(x, y) {
                continue;
            }
            let (index, stored, square) = load(x, y);
            match square.content {
                EMPTY => writes.push(Write {
                    index,
                    square: Square {
                        content: BLOCK,
                        ..square
                    },
                    is_new: stored.is_none(),
                }),
                BLOCK => {}
                _ => return Err(Fault::Touches),
            }
        }

        let mut crossed = 0;
        for k in 0..len {
            let (x, y) = (x + dx * k, y + dy * k);
            let letter = u32::from(word[k as usize]);
            let (index, stored, mut square) = load(x, y);
            match square.content {
                BLOCK => return Err(Fault::Blocked),
                EMPTY => {
                    // A new letter. Nothing may stand beside it, and the edges to the squares
                    // beside it are cut, so that nothing can be placed there in this block either.
                    let edge = square.beside(direction);
                    if *edge != Edge::Open {
                        return Err(Fault::Touches);
                    }
                    *edge = Edge::Cut;

                    // The square beside it before: above an across word, left of a down one. Its
                    // edge to this one is stored there. A block needs no cut: no letter goes on it.
                    let previous = (x.checked_sub(dy), y.checked_sub(dx));
                    if let (Some(px), Some(py)) = previous {
                        let (index, stored, mut beside) = load(px, py);
                        let blocked = beside.content == BLOCK;
                        let edge = beside.beside(direction);
                        if *edge != Edge::Open {
                            return Err(Fault::Touches);
                        }
                        if !blocked {
                            *edge = Edge::Cut;
                            writes.push(Write {
                                index,
                                square: beside,
                                is_new: stored.is_none(),
                            });
                        }
                    }
                    square.content = letter;
                }
                existing if existing == letter => crossed += 1,
                _ => return Err(Fault::Mismatch),
            }

            if k + 1 < len {
                // The edge to the next letter. A cut one is joined here: this word crosses the
                // letter that cut it.
                let edge = square.along(direction);
                if *edge == Edge::Join {
                    return Err(Fault::Overlaps);
                }
                *edge = Edge::Join;
            }

            if stored != Some(square) {
                writes.push(Write {
                    index,
                    square,
                    is_new: stored.is_none(),
                });
            }
        }

        // Every word adds a letter: two neighbouring letters already on the grid are always
        // joined, so a word over nothing but such letters overlaps another.
        Ok(Plan { writes, crossed })
    }
}
