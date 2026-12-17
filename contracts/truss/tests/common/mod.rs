//! Sites, designs and fields the tests share, and the digests a client computes off the chain.

#![allow(dead_code)]

use sha2::{Digest, Sha256};
use thruput_sdk::{ContractAddress, SHA256Hash};
use truss::design::{Bar, Design};
use truss::field::Field;
use truss::site::{Load, Node, Site};
use truss::{COMMITMENT_DOMAIN, DESIGN_DOMAIN, FIELD_DOMAIN};

pub fn node(x: u32, y: u32) -> Node {
    Node { x, y }
}

pub fn bar(from: u32, to: u32, density: i64) -> Bar {
    Bar { from, to, density }
}

/// A field on `site` whose move at each node is `f(x, y)`, over `scale`.
pub fn field(site: &Site, scale: u32, f: impl Fn(i32, i32) -> (i32, i32)) -> Field {
    let mut moves = Vec::with_capacity(2 * site.nodes());
    for y in 0..site.height as i32 {
        for x in 0..site.width as i32 {
            let (u, v) = f(x, y);
            moves.extend([u, v]);
        }
    }
    Field { moves, scale }
}

/////////////////////// The bracket /////////////////////////////////////////////////////////////

/// A weight of 3 hung two units out from a wall, held by pins one unit above and one below its
/// height. A 3 by 3 grid.
///
/// ```text
///   2  P . .
///   1  . . W
///   0  P . .
///      0 1 2
/// ```
pub fn bracket() -> Site {
    Site {
        width: 3,
        height: 3,
        supports: vec![node(0, 0), node(0, 2)],
        loads: vec![Load {
            node: node(2, 1),
            fx: 0,
            fy: -3,
        }],
    }
}

/// Two bars from the weight straight to the pins: the lower pushes, the upper pulls, each with a
/// force density of 3/2. Volume 15, the lightest there is.
pub fn two_bars() -> Design {
    Design {
        joints: vec![node(2, 1), node(0, 0), node(0, 2)],
        bars: vec![bar(0, 1, -3), bar(0, 2, 3)],
        scale: 2,
    }
}

/// A detour: the upper bar goes by way of (1, 2), which a third bar braces against the lower pin.
/// Volume 17.
pub fn detour() -> Design {
    Design {
        joints: vec![node(2, 1), node(0, 0), node(1, 2), node(0, 2)],
        bars: vec![bar(0, 1, -1), bar(0, 2, 2), bar(2, 3, 3), bar(2, 1, -1)],
        scale: 1,
    }
}

/// A uniform shear, every node moving down by twice its distance from the wall. A bar at 45
/// degrees stretches or squeezes by exactly as much as it may, and no other bar does. On the
/// bracket it proves 12: the two bars are not at 45 degrees.
pub fn shear(site: &Site) -> Field {
    field(site, 1, |x, _| (0, -2 * x))
}

/// The best field on the bracket, which a linear program finds: it proves 15, so two bars are the
/// lightest.
pub fn bracket_proof() -> Field {
    let moves = [
        [(0, 0), (-1, -2), (0, -4)],
        [(0, 0), (0, -2), (0, -5)],
        [(0, 0), (1, -2), (0, -4)],
    ];
    field(&bracket(), 1, |x, y| moves[y as usize][x as usize])
}

/////////////////////// The anchor ///////////////////////////////////////////////////////////////

/// One pin, and a pull of (2, 1) at a knight's move from it. A 3 by 2 grid.
pub fn anchor() -> Site {
    Site {
        width: 3,
        height: 2,
        supports: vec![node(0, 0)],
        loads: vec![Load {
            node: node(2, 1),
            fx: 2,
            fy: 1,
        }],
    }
}

/// One bar from the pin to the pull, in tension. Volume 5.
pub fn tie() -> Design {
    Design {
        joints: vec![node(2, 1), node(0, 0)],
        bars: vec![bar(0, 1, 1)],
        scale: 1,
    }
}

/// `(x + y, x - y)`: a uniform strain that stretches along one diagonal and squeezes along the
/// other, no more than it may between neighbors, but too much at a knight's move. It would prove
/// 7, more than the tie's 5.
pub fn knight() -> Field {
    field(&anchor(), 1, |x, y| (x + y, x - y))
}

/// A stretch along the pull, `(2, 1) · (2x + y) / 5`. It proves 5: the tie is the lightest.
pub fn anchor_proof() -> Field {
    field(&anchor(), 5, |x, y| (2 * (2 * x + y), 2 * x + y))
}

/////////////////////// The largest //////////////////////////////////////////////////////////////

/// The bracket's shape at 45 degrees, on a grid of the most nodes: 32 by 32, pins at (0, 0) and
/// (0, 30), and a weight of 30 at (15, 15).
pub fn big_bracket() -> Site {
    Site {
        width: 32,
        height: 32,
        supports: vec![node(0, 0), node(0, 30)],
        loads: vec![Load {
            node: node(15, 15),
            fx: 0,
            fy: -30,
        }],
    }
}

/// Two bars at 45 degrees. Volume 900, which the shear proves.
pub fn big_two_bars() -> Design {
    Design {
        joints: vec![node(15, 15), node(0, 0), node(0, 30)],
        bars: vec![bar(0, 1, -1), bar(0, 2, 1)],
        scale: 1,
    }
}

/// A row of 256 nodes, four rows high: a pin at one end, and a pull of 1 along the row at the
/// other.
pub fn long_row() -> Site {
    Site {
        width: 256,
        height: 4,
        supports: vec![node(0, 0)],
        loads: vec![Load {
            node: node(255, 0),
            fx: 1,
            fy: 0,
        }],
    }
}

/// The most joints and bars a design may have: a joint at every node of the row, two bars side by
/// side between each pair of neighbors, each carrying half the pull, and two bars carrying
/// nothing. Volume 255.
pub fn long_tie() -> Design {
    let joints = (0..256).map(|x| node(x, 0)).collect();
    let mut bars: Vec<_> = (0..255)
        .flat_map(|i| [bar(i, i + 1, 1), bar(i, i + 1, 1)])
        .collect();
    bars.extend([bar(0, 1, 0), bar(0, 1, 0)]);
    Design {
        joints,
        bars,
        scale: 2,
    }
}

/////////////////////// Digests, off the chain ////////////////////////////////////////////////////

fn hash(parts: &[&[u8]]) -> SHA256Hash {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    SHA256Hash::new(hasher.finalize().into())
}

/// A design's digest, computed as a client off the chain would, from the layout `design_digest`
/// documents.
pub fn design_digest_of(design: &Design) -> SHA256Hash {
    let mut bytes = DESIGN_DOMAIN.to_vec();
    bytes.extend(design.scale.to_be_bytes());
    bytes.extend((design.joints.len() as u32).to_be_bytes());
    for joint in &design.joints {
        bytes.extend(joint.x.to_be_bytes());
        bytes.extend(joint.y.to_be_bytes());
    }
    bytes.extend((design.bars.len() as u32).to_be_bytes());
    for bar in &design.bars {
        bytes.extend(bar.from.to_be_bytes());
        bytes.extend(bar.to.to_be_bytes());
        bytes.extend(bar.density.to_be_bytes());
    }
    hash(&[&bytes])
}

/// A field's digest, computed as a client off the chain would.
pub fn field_digest_of(field: &Field) -> SHA256Hash {
    let mut bytes = FIELD_DOMAIN.to_vec();
    bytes.extend(field.scale.to_be_bytes());
    bytes.extend((field.moves.len() as u32).to_be_bytes());
    for m in &field.moves {
        bytes.extend(m.to_be_bytes());
    }
    hash(&[&bytes])
}

/// A commitment, computed as a client off the chain would.
pub fn commitment_of(
    truss: &ContractAddress,
    contestant: &ContractAddress,
    salt: &SHA256Hash,
    digest: &SHA256Hash,
) -> SHA256Hash {
    hash(&[
        COMMITMENT_DOMAIN,
        truss.as_ref(),
        contestant.as_ref(),
        &**salt,
        &**digest,
    ])
}
