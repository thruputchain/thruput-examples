//! A small neural network in integers: what the contract runs to judge a claim.
//!
//! A model is a stack of fully connected layers. Its input is an image of up to [`MAX_INPUTS`]
//! pixels, each a byte from 0 (dark) to 255 (bright). Each layer has up to [`MAX_WIDTH`] outputs.
//! Output `j` of a layer is
//!
//! ```text
//! sum_j = bias[j] + Σ_i weight[j][i] × input[i]
//! ```
//!
//! with each weight an `i8` and each bias within ±[`MAX_BIAS`]. A hidden layer passes on
//! `clamp(sum_j >> shift, 0, 255)`: a ReLU, scaled back to a byte. The last layer's sums are the
//! scores of the classes, and the model's answer is the class with the highest score, the lowest
//! such class on a tie.
//!
//! This is the arithmetic of an int8-quantized network, with power-of-two scales. A publisher
//! trains in floating point off chain, quantizes, and can check the result bit for bit off chain,
//! because every step is an integer one: [`classify`] is the whole definition.
//!
//! # Where the weights come from
//!
//! [`classify`] never sees all the weights at once. They are stored in chunks of [`CHUNK`] bytes,
//! and it asks for each chunk in turn, through a closure, as it reaches it. So the model can be
//! larger than the guest's 64 KiB of memory, and the closure can read storage, or a test's own
//! array. The weights are in one run, layer by layer, and within a layer output by output: first
//! output 0's weight for each input, then output 1's, and so on.
//!
//! # Overflow
//!
//! A sum cannot overflow an `i32`. The first layer's inputs are bytes and the others' are clamped
//! to bytes, so with at most [`MAX_INPUTS`] inputs, a sum is at most
//! `784 × 128 × 255 + 2^24`, under `2^26`.

use thruput_sdk::*;

/// The most pixels an input can have: a 28 × 28 image, the size of an MNIST digit.
pub const MAX_INPUTS: u32 = 784;

/// The most outputs a layer can have. The last layer's outputs are the classes.
pub const MAX_WIDTH: u32 = 128;

/// The most layers a model can have.
pub const MAX_LAYERS: u32 = 4;

/// The largest bias, either way.
pub const MAX_BIAS: i32 = 1 << 24;

/// How many weights a chunk of storage holds. A chunk is one storage item, under the network's
/// 1 KiB limit, and a view returns one whole.
pub const CHUNK: usize = 1_000;

/// The most chunks a model can need: a full first layer, then three more full layers.
pub const MAX_CHUNKS: u32 =
    (MAX_INPUTS * MAX_WIDTH + (MAX_LAYERS - 1) * MAX_WIDTH * MAX_WIDTH).div_ceil(CHUNK as u32);

pub type Chunk = [u8; CHUNK];
pub type Biases = VecM<i32, MAX_WIDTH>;
pub type Input = BytesM<MAX_INPUTS>;

/// One fully connected layer, after the first takes the model's inputs and the others the layer
/// before's outputs.
#[contract_type]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub outputs: u32,
    /// How far to shift a hidden layer's sums right before clamping them to a byte. The last
    /// layer's sums are its scores, unshifted, so its shift must be 0.
    pub shift: u32,
}

pub type Layers = VecM<Layer, MAX_LAYERS>;

/// A model's shape. Its weights and biases are stored separately.
#[contract_type]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    /// How many pixels an input has.
    pub inputs: u32,
    pub layers: Layers,
}

impl Model {
    /// Whether the shape is within the limits: one to four layers, every width from 1 to its
    /// maximum, at least two classes, hidden shifts under 32 and no shift on the last layer.
    pub fn valid(&self) -> bool {
        let Some((last, hidden)) = self.layers.split_last() else {
            return false;
        };
        self.layers.len() <= MAX_LAYERS as usize
            && (1..=MAX_INPUTS).contains(&self.inputs)
            && hidden
                .iter()
                .all(|layer| (1..=MAX_WIDTH).contains(&layer.outputs) && layer.shift < 32)
            && (2..=MAX_WIDTH).contains(&last.outputs)
            && last.shift == 0
    }

    /// How many classes the model tells apart: its last layer's outputs.
    pub fn classes(&self) -> u32 {
        self.layers.last().map_or(0, |layer| layer.outputs)
    }

    /// How many inputs layer `layer` takes.
    pub fn inputs_of(&self, layer: usize) -> u32 {
        match layer {
            0 => self.inputs,
            _ => self.layers[layer - 1].outputs,
        }
    }

    /// How many weights the model has, across its layers.
    pub fn weights(&self) -> u32 {
        (0..self.layers.len())
            .map(|layer| self.inputs_of(layer) * self.layers[layer].outputs)
            .sum()
    }

    /// How many chunks its weights fill. The last may be partly full.
    pub fn chunks(&self) -> u32 {
        self.weights().div_ceil(CHUNK as u32)
    }
}

// The weights, read one at a time, a chunk at a time.
struct Weights<F> {
    chunk: F,
    next_chunk: u32,
    buffer: Chunk,
    offset: usize,
}

impl<F: FnMut(u32) -> Chunk> Weights<F> {
    fn next(&mut self) -> i32 {
        if self.offset == CHUNK {
            self.buffer = (self.chunk)(self.next_chunk);
            self.next_chunk += 1;
            self.offset = 0;
        }
        let weight = self.buffer[self.offset] as i8;
        self.offset += 1;
        i32::from(weight)
    }
}

/// The class `model` assigns `input`. `chunk(i)` gives weight chunk `i`, and `biases(l)` layer
/// `l`'s biases; each is asked for once, in order.
///
/// `input` must have `model.inputs` pixels, and each layer's biases one for each of its outputs.
/// The contract checks both before it stores them.
pub fn classify(
    model: &Model,
    input: &[u8],
    chunk: impl FnMut(u32) -> Chunk,
    mut biases: impl FnMut(u32) -> Biases,
) -> u32 {
    let mut weights = Weights {
        chunk,
        next_chunk: 0,
        buffer: [0; CHUNK],
        offset: CHUNK,
    };
    // A layer's inputs, and the outputs it passes on. Both are fixed-size, so a model of any shape
    // runs in the same small stack and allocates nothing.
    let mut inputs = [0u8; MAX_INPUTS as usize];
    let mut outputs = [0u8; MAX_WIDTH as usize];
    let mut width = input.len();
    inputs[..width].copy_from_slice(input);

    let last = model.layers.len() - 1;
    let mut best = (0, i32::MIN);
    for (index, layer) in model.layers.iter().enumerate() {
        let biases = biases(index as u32);
        for output in 0..layer.outputs as usize {
            let mut sum = biases[output];
            for &pixel in &inputs[..width] {
                sum += weights.next() * i32::from(pixel);
            }
            if index < last {
                outputs[output] = (sum >> layer.shift).clamp(0, 255) as u8;
            } else if sum > best.1 {
                // Strictly greater, so a tie goes to the lowest class.
                best = (output as u32, sum);
            }
        }
        width = layer.outputs as usize;
        inputs[..width].copy_from_slice(&outputs[..width]);
    }
    best.0
}

/// Whether `candidate` is within reach of `reference`: no pixel moved by more than `epsilon`, and
/// at most `max_changed` pixels moved at all.
pub fn within(reference: &[u8], candidate: &[u8], epsilon: u32, max_changed: u32) -> bool {
    if reference.len() != candidate.len() {
        return false;
    }
    let mut changed = 0;
    for (&before, &after) in reference.iter().zip(candidate) {
        let moved = u32::from(before.abs_diff(after));
        if moved > epsilon {
            return false;
        }
        changed += u32::from(moved > 0);
    }
    changed <= max_changed
}
