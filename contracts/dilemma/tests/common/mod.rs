//! Classic strategies, as machines.

#![allow(dead_code)]

use dilemma::game::{COOPERATE as C, DEFECT as D, Machine, STATES};

/// A machine from its first states' moves and transitions. The states past them cooperate and
/// stay put, and nothing reaches them.
pub fn machine(moves: &[u8], on_cooperate: &[u8], on_defect: &[u8]) -> Machine {
    let mut machine = Machine {
        moves: [C; STATES],
        on_cooperate: core::array::from_fn(|s| s as u8),
        on_defect: core::array::from_fn(|s| s as u8),
    };
    machine.moves[..moves.len()].copy_from_slice(moves);
    machine.on_cooperate[..on_cooperate.len()].copy_from_slice(on_cooperate);
    machine.on_defect[..on_defect.len()].copy_from_slice(on_defect);
    machine
}

pub fn always_cooperate() -> Machine {
    machine(&[C], &[0], &[0])
}

pub fn always_defect() -> Machine {
    machine(&[D], &[0], &[0])
}

/// Cooperate first, then do what the other player just did.
pub fn tit_for_tat() -> Machine {
    machine(&[C, D], &[0, 0], &[1, 1])
}

/// Tit for Tat, but defect first.
pub fn suspicious_tit_for_tat() -> Machine {
    machine(&[D, C], &[1, 1], &[0, 0])
}

/// Defect only after two defections in a row.
pub fn tit_for_two_tats() -> Machine {
    machine(&[C, C, D], &[0, 0, 0], &[1, 2, 2])
}

/// Cooperate until the other player defects, then defect for good.
pub fn grim() -> Machine {
    machine(&[C, D], &[0, 1], &[1, 1])
}

/// Win-stay, lose-shift: keep the move after a reward or a temptation, and change it after a
/// punishment or a sucker's payoff.
pub fn pavlov() -> Machine {
    machine(&[C, D], &[0, 1], &[1, 0])
}

/// Cooperate, defect, cooperate, defect, whatever the other player does.
pub fn alternator() -> Machine {
    machine(&[C, D], &[1, 0], &[1, 0])
}

/// The classic strategies, by name.
pub fn classics() -> Vec<(&'static str, Machine)> {
    vec![
        ("always cooperate", always_cooperate()),
        ("always defect", always_defect()),
        ("tit for tat", tit_for_tat()),
        ("suspicious tit for tat", suspicious_tit_for_tat()),
        ("tit for two tats", tit_for_two_tats()),
        ("grim", grim()),
        ("pavlov", pavlov()),
        ("alternator", alternator()),
    ]
}
