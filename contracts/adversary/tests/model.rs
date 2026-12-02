//! The model's arithmetic, checked against a plain reimplementation of it.

use adversary::model::*;
use thruput_sdk::*;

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

    // A number in `low..=high`.
    fn range(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % (high - low + 1) as u64) as i64
    }
}

// A model as nested lists: for each layer, each output's weight for each input, and its biases.
struct Network {
    model: Model,
    weights: Vec<Vec<Vec<i8>>>,
    biases: Vec<Vec<i32>>,
}

impl Network {
    fn random(rng: &mut Rng, inputs: u32, widths: &[u32], shift: u32) -> Self {
        let layers: Vec<Layer> = widths
            .iter()
            .enumerate()
            .map(|(index, &outputs)| Layer {
                outputs,
                shift: if index + 1 == widths.len() { 0 } else { shift },
            })
            .collect();
        let model = Model {
            inputs,
            layers: VecM(layers),
        };
        let mut weights = Vec::new();
        let mut biases = Vec::new();
        for (index, layer) in model.layers.iter().enumerate() {
            let fan_in = model.inputs_of(index);
            weights.push(
                (0..layer.outputs)
                    .map(|_| (0..fan_in).map(|_| rng.range(-128, 127) as i8).collect())
                    .collect(),
            );
            let bias = i64::from(MAX_BIAS) >> 12;
            biases.push(
                (0..layer.outputs)
                    .map(|_| rng.range(-bias, bias) as i32)
                    .collect(),
            );
        }
        Self {
            model,
            weights,
            biases,
        }
    }

    // The weights as the contract stores them: in one run, cut into chunks, the last padded.
    fn chunks(&self) -> Vec<Chunk> {
        let flat: Vec<u8> = self
            .weights
            .iter()
            .flatten()
            .flatten()
            .map(|&w| w as u8)
            .collect();
        assert_eq!(flat.len(), self.model.weights() as usize);
        flat.chunks(CHUNK)
            .map(|piece| {
                let mut chunk = [0; CHUNK];
                chunk[..piece.len()].copy_from_slice(piece);
                chunk
            })
            .collect()
    }

    fn classify(&self, input: &[u8]) -> u32 {
        let chunks = self.chunks();
        assert_eq!(chunks.len(), self.model.chunks() as usize);
        let mut asked = Vec::new();
        let class = classify(
            &self.model,
            input,
            |chunk| {
                asked.push(chunk);
                chunks[chunk as usize]
            },
            |layer| VecM(self.biases[layer as usize].clone()),
        );
        // Each chunk once, in order.
        assert_eq!(asked, (0..chunks.len() as u32).collect::<Vec<_>>());
        class
    }

    // The same arithmetic, written out plainly: 64-bit sums, a floor division for the shift.
    fn reference(&self, input: &[u8]) -> u32 {
        let mut values: Vec<i64> = input.iter().map(|&pixel| i64::from(pixel)).collect();
        let last = self.model.layers.len() - 1;
        for (index, layer) in self.model.layers.iter().enumerate() {
            let sums: Vec<i64> = self.weights[index]
                .iter()
                .zip(&self.biases[index])
                .map(|(row, &bias)| {
                    i64::from(bias)
                        + row
                            .iter()
                            .zip(&values)
                            .map(|(&w, &x)| i64::from(w) * x)
                            .sum::<i64>()
                })
                .collect();
            if index == last {
                let best = *sums.iter().max().unwrap();
                return sums.iter().position(|&sum| sum == best).unwrap() as u32;
            }
            values = sums
                .iter()
                .map(|&sum| sum.div_euclid(1 << layer.shift).clamp(0, 255))
                .collect();
        }
        unreachable!()
    }
}

fn random_input(rng: &mut Rng, pixels: u32) -> Vec<u8> {
    (0..pixels).map(|_| rng.range(0, 255) as u8).collect()
}

// Random models of every depth, with rows that cross chunk boundaries anywhere, give the same
// class as the plain version.
#[test]
fn classify_agrees_with_the_plain_arithmetic() {
    let mut rng = Rng(1);
    let mut classes = [0u32; 16];
    for _ in 0..400 {
        let depth = rng.range(1, MAX_LAYERS as i64) as usize;
        let inputs = rng.range(1, MAX_INPUTS as i64) as u32;
        let mut widths: Vec<u32> = (0..depth).map(|_| rng.range(1, 48) as u32).collect();
        *widths.last_mut().unwrap() = rng.range(2, 16) as u32;
        let shift = rng.range(4, 16) as u32;
        let network = Network::random(&mut rng, inputs, &widths, shift);
        assert!(network.model.valid());
        for _ in 0..3 {
            let input = random_input(&mut rng, inputs);
            let class = network.classify(&input);
            assert_eq!(class, network.reference(&input));
            classes[class as usize] += 1;
        }
    }
    // The cases reach many classes, not just the first.
    assert!(classes.iter().filter(|&&count| count > 0).count() >= 10);
}

// The largest sums a model can make fit an `i32`: every weight at an extreme, every pixel at 255,
// every bias at its limit, over the most inputs. A native test build checks for overflow.
#[test]
fn the_largest_sums_do_not_overflow() {
    for (weight, bias) in [(127i8, MAX_BIAS), (-128, -MAX_BIAS)] {
        let model = Model {
            inputs: MAX_INPUTS,
            layers: VecM(vec![
                Layer {
                    outputs: MAX_WIDTH,
                    shift: 0,
                },
                Layer {
                    outputs: 2,
                    shift: 0,
                },
            ]),
        };
        let network = Network {
            weights: vec![
                vec![vec![weight; MAX_INPUTS as usize]; MAX_WIDTH as usize],
                vec![vec![weight; MAX_WIDTH as usize]; 2],
            ],
            biases: vec![vec![bias; MAX_WIDTH as usize], vec![bias, 0]],
            model,
        };
        let input = vec![255; MAX_INPUTS as usize];
        assert_eq!(network.classify(&input), network.reference(&input));
    }
}

// The model's answer is the highest score, and the lowest class among equal scores.
#[test]
fn a_tie_goes_to_the_lowest_class() {
    // One input; class scores of 5, 9, 9 and 2 for a pixel of 1.
    let network = Network {
        model: Model {
            inputs: 1,
            layers: VecM(vec![Layer {
                outputs: 4,
                shift: 0,
            }]),
        },
        weights: vec![vec![vec![5], vec![9], vec![9], vec![2]]],
        biases: vec![vec![0; 4]],
    };
    assert_eq!(network.classify(&[1]), 1);
    // A dark pixel scores every class 0.
    assert_eq!(network.classify(&[0]), 0);
}

// A hidden layer passes on a ReLU scaled back to a byte: negative sums become 0, and large ones
// 255.
#[test]
fn a_hidden_layer_clamps_to_a_byte() {
    // Hidden unit 0 is the pixel shifted right by 1, unit 1 its negation. The last layer scores
    // class 0 at 1 for each step of unit 0, class 1 at a flat 100.
    let network = Network {
        model: Model {
            inputs: 1,
            layers: VecM(vec![
                Layer {
                    outputs: 2,
                    shift: 1,
                },
                Layer {
                    outputs: 2,
                    shift: 0,
                },
            ]),
        },
        weights: vec![vec![vec![1], vec![-1]], vec![vec![1, 1], vec![0, 0]]],
        biases: vec![vec![0, 0], vec![0, 100]],
    };
    // 200 >> 1 is 100: a tie, to class 0. The negated unit clamps to 0 and adds nothing.
    assert_eq!(network.classify(&[200]), 0);
    assert_eq!(network.classify(&[198]), 1);
    // A sum over 255 after the shift clamps to 255.
    let mut louder = Network {
        biases: vec![vec![1_000, 0], vec![0, 255]],
        ..network
    };
    assert_eq!(louder.classify(&[0]), 0);
    louder.biases[1][1] = 256;
    assert_eq!(louder.classify(&[0]), 1);
}

#[test]
fn shapes_are_checked() {
    let shape = |inputs, layers: &[(u32, u32)]| Model {
        inputs,
        layers: VecM(
            layers
                .iter()
                .map(|&(outputs, shift)| Layer { outputs, shift })
                .collect(),
        ),
    };
    let w = MAX_WIDTH;
    assert!(shape(MAX_INPUTS, &[(w, 31), (w, 8), (w, 8), (w, 0)]).valid());
    assert!(shape(1, &[(2, 0)]).valid());

    assert!(!shape(MAX_INPUTS, &[]).valid());
    assert!(!shape(0, &[(2, 0)]).valid());
    assert!(!shape(MAX_INPUTS + 1, &[(2, 0)]).valid());
    // One class, or more than the most.
    assert!(!shape(4, &[(1, 0)]).valid());
    assert!(!shape(4, &[(w + 1, 0)]).valid());
    // An empty or too-wide hidden layer.
    assert!(!shape(4, &[(0, 8), (2, 0)]).valid());
    assert!(!shape(4, &[(w + 1, 8), (2, 0)]).valid());
    // A shift of 32 or more, or any shift on the last layer.
    assert!(!shape(4, &[(4, 32), (2, 0)]).valid());
    assert!(!shape(4, &[(4, 8), (2, 1)]).valid());
    // Too many layers.
    assert!(!shape(4, &[(4, 8), (4, 8), (4, 8), (4, 8), (2, 0)]).valid());

    // The largest model fills exactly `MAX_CHUNKS`.
    let largest = shape(MAX_INPUTS, &[(w, 8), (w, 8), (w, 8), (w, 0)]);
    assert_eq!(largest.weights(), 784 * 128 + 3 * 128 * 128);
    assert_eq!(largest.chunks(), MAX_CHUNKS);
}

#[test]
fn reach_is_checked_pixel_by_pixel() {
    let reference = [100, 100, 100, 100];
    // Each pixel may move by up to 10, and two pixels may move.
    let within = |candidate: &[u8]| within(&reference, candidate, 10, 2);
    assert!(within(&[100, 100, 100, 100]));
    assert!(within(&[90, 110, 100, 100]));
    assert!(!within(&[89, 100, 100, 100]));
    assert!(!within(&[100, 111, 100, 100]));
    assert!(!within(&[99, 101, 99, 100]));
    // A different size is never within reach.
    assert!(!within(&[100, 100, 100]));
    // A pixel cannot wrap around: 0 and 255 are 255 apart.
    assert!(!adversary::model::within(&[0], &[255], 254, 1));
    assert!(adversary::model::within(&[0], &[255], 255, 1));
}
