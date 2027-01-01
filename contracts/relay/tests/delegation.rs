//! The delegation rule's claims, checked on small assemblies against a brute-force search of every
//! chain of delegations, and on large random ones.

mod common;
use common::{Act, Elector, NO, Rng, Seat, YES, count_votes, electors, random_acts, resolve};

/// The chain breadth-first delegation should choose for `start`, found the long way: every simple
/// chain from `start` to a voter, the shortest of them, and of those the one whose ranks, read from
/// `start` outward, come first. Returns the chain's seats, `start` first.
fn shortest_then_highest(acts: &[Act], start: usize) -> Option<Vec<usize>> {
    all_chains(acts, start)
        .into_iter()
        .min_by_key(|(chain, ranks)| (chain.len(), ranks.clone()))
        .map(|(chain, _)| chain)
}

/// The chain a depth-first rule chooses: of every simple chain, the one whose ranks come first,
/// however long it is.
fn highest_first(acts: &[Act], start: usize) -> Option<Vec<usize>> {
    all_chains(acts, start)
        .into_iter()
        .min_by_key(|(_, ranks)| ranks.clone())
        .map(|(chain, _)| chain)
}

/// A chain of seats, `start` first, and the rank of each hop.
type Chain = (Vec<usize>, Vec<usize>);

/// Every chain of delegations from `start` that ends at a voter and visits nobody twice.
fn all_chains(acts: &[Act], start: usize) -> Vec<Chain> {
    let mut found = Vec::new();
    let mut chain = vec![start];
    let mut ranks = Vec::new();
    extend(acts, &mut chain, &mut ranks, &mut found);
    found
}

/// `all_chains`'s recursion: every way to finish `chain`, whose hops had `ranks`.
fn extend(acts: &[Act], chain: &mut Vec<usize>, ranks: &mut Vec<usize>, found: &mut Vec<Chain>) {
    let last = *chain.last().unwrap();
    let delegates = match &acts[last] {
        Act::Vote(_) => {
            found.push((chain.clone(), ranks.clone()));
            return;
        }
        Act::Delegate(delegates) => delegates,
    };
    for (rank, &delegate) in delegates.iter().enumerate() {
        let delegate = to_index(delegate);
        if chain.contains(&delegate) {
            continue;
        }
        chain.push(delegate);
        ranks.push(rank);
        extend(acts, chain, ranks, found);
        chain.pop();
        ranks.pop();
    }
}

fn to_index(seat: Seat) -> usize {
    usize::try_from(seat).unwrap()
}

fn to_seat(index: usize) -> Seat {
    Seat::try_from(index).unwrap()
}

// On every small assembly tried, each member's voter, distance and next hop are those of the
// shortest chain with the highest ranks, found by trying every chain.
#[test]
fn the_shortest_chain_with_the_highest_ranks_wins() {
    const ASSEMBLIES: u32 = 3_000;
    let mut rng = Rng::new(7);
    for _ in 0..ASSEMBLIES {
        let members = 1 + u32::try_from(rng.below(8)).unwrap();
        let acts = random_acts(&mut rng, members, 3, 3);
        let electors = electors(&acts);
        let resolution = resolve(&electors);
        for start in 0..acts.len() {
            let chain = shortest_then_highest(&acts, start);
            let seat = to_seat(start);
            let voter = chain.as_ref().map(|c| to_seat(*c.last().unwrap()));
            let hops = chain.as_ref().map(|c| u32::try_from(c.len() - 1).unwrap());
            let next = chain.as_ref().and_then(|c| c.get(1)).map(|&n| to_seat(n));
            let found = (
                resolution.voter(seat),
                resolution.hops(seat),
                resolution.next_hop(seat),
            );
            assert_eq!(found, (voter, hops, next), "{acts:?}, seat {start}");
        }
    }
}

// Whoever carries your weight carries it the way they carry their own: a member's voter is its next
// hop's voter, one hop further on. Checked on large random assemblies, where chains are long.
#[test]
fn whoever_carries_your_weight_carries_it_as_their_own() {
    let mut rng = Rng::new(11);
    for members in [50, 300, 1_000] {
        for vote_one_in in [2, 10, 100] {
            let acts = random_acts(&mut rng, members, vote_one_in, 3);
            let electors = electors(&acts);
            let resolution = resolve(&electors);
            for seat in 0..members {
                let Some(next) = resolution.next_hop(seat) else {
                    continue;
                };
                assert_eq!(resolution.voter(seat), resolution.voter(next));
                assert_eq!(resolution.hops(seat), resolution.hops(next).map(|h| h + 1));
            }
        }
    }
}

// The rule the `delegation` module docs warn against. Seats 0 to 4 are Ana, Ben, Cal, Dee and Eve;
// Dee votes yes and Eve no. Ben ranks Cal, then Eve. Cal ranks Ana, then Dee. Ana ranks Ben, then
// Dee.
//
// Following first choices as far as they go, Ben's weight goes Ben, Cal, Ana, Dee: yes. Cal's own
// weight goes Cal, Ana, and then Ben, since Ben is not yet on its chain, and on to Eve: no. So Ben's
// weight passes through Cal and ends at a vote Cal's own weight does not reach. Breadth-first
// delegation sends each of the three one hop, to the nearest vote it ranked.
#[test]
fn first_choices_first_can_carry_your_weight_where_your_delegate_does_not_go() {
    const ANA: Seat = 0;
    const BEN: Seat = 1;
    const CAL: Seat = 2;
    const DEE: Seat = 3;
    const EVE: Seat = 4;
    let acts = [
        Act::Delegate(vec![BEN, DEE]),
        Act::Delegate(vec![CAL, EVE]),
        Act::Delegate(vec![ANA, DEE]),
        Act::Vote(YES),
        Act::Vote(NO),
    ];

    let ben = highest_first(&acts, to_index(BEN)).unwrap();
    let cal = highest_first(&acts, to_index(CAL)).unwrap();
    assert_eq!(ben, [BEN, CAL, ANA, DEE].map(to_index));
    assert_eq!(cal, [CAL, ANA, BEN, EVE].map(to_index));

    let electors = electors(&acts);
    let resolution = resolve(&electors);
    let routes: Vec<_> = [ANA, BEN, CAL]
        .into_iter()
        .map(|seat| (resolution.next_hop(seat), resolution.voter(seat)))
        .collect();
    assert_eq!(
        routes,
        [
            (Some(DEE), Some(DEE)),
            (Some(EVE), Some(EVE)),
            (Some(DEE), Some(DEE))
        ]
    );
}

// A cycle, or a delegate who neither votes nor delegates, loses the weight behind it unless a
// member ranked someone else too.
#[test]
fn a_second_choice_rescues_a_vote_from_a_cycle_or_an_absent_delegate() {
    // Seats 0 and 1 rank each other; seat 2 votes; seat 3 ranks seat 4, who does nothing.
    let lost = [
        Act::Delegate(vec![1]),
        Act::Delegate(vec![0]),
        Act::Vote(YES),
        Act::Delegate(vec![4]),
        Act::Delegate(vec![]),
    ];
    assert_eq!(count_votes(&electors(&lost), 2).unrepresented, 4);

    let rescued = [
        Act::Delegate(vec![1, 2]),
        Act::Delegate(vec![0]),
        Act::Vote(YES),
        Act::Delegate(vec![4, 2]),
        Act::Delegate(vec![]),
    ];
    let outcome = count_votes(&electors(&rescued), 2);
    assert_eq!((outcome.totals[0], outcome.unrepresented), (4, 1));
}

// A member's first choice loses to its second if the first's weight would go further.
#[test]
fn a_shorter_chain_wins_over_a_higher_rank() {
    // Seat 0 ranks seat 1, then seat 3. Seat 1 ranks seat 2, who votes no; seat 3 votes yes.
    let acts = [
        Act::Delegate(vec![1, 3]),
        Act::Delegate(vec![2]),
        Act::Vote(NO),
        Act::Vote(YES),
    ];
    let electors = electors(&acts);
    let resolution = resolve(&electors);
    assert_eq!(
        (resolution.next_hop(0), resolution.hops(0)),
        (Some(3), Some(1))
    );
}

// Every unit of weight is counted once: for an option, or as unrepresented. A late vote moves its
// member's weight, and nobody else's.
#[test]
fn a_late_vote_moves_its_own_weight_and_no_more() {
    let mut rng = Rng::new(13);
    for _ in 0..200 {
        let members = 2 + u32::try_from(rng.below(60)).unwrap();
        let acts = random_acts(&mut rng, members, 4, 3);
        let weights: Vec<u32> = acts
            .iter()
            .map(|_| 1 + u32::try_from(rng.below(100)).unwrap())
            .collect();
        let elector = |act: &Act, weight: u32, late: Option<u32>| match act {
            Act::Vote(option) => Elector::new(weight, &[], Some(*option), late),
            Act::Delegate(delegates) => Elector::new(weight, delegates, None, late),
        };
        let mut electors: Vec<Elector> = acts
            .iter()
            .zip(&weights)
            .map(|(act, &weight)| elector(act, weight, None))
            .collect();
        let total: u64 = weights.iter().copied().map(u64::from).sum();
        let before = count_votes(&electors, 3);
        assert_eq!(
            before.totals.iter().sum::<u64>() + before.unrepresented,
            total
        );

        let late = to_index(rng.seat(members));
        let option = u32::try_from(rng.below(3)).unwrap();
        let was = resolve(&electors).choice(to_seat(late));
        electors[late] = elector(&acts[late], weights[late], Some(option));
        let after = count_votes(&electors, 3);

        // Only the late voter's weight moved: from wherever it went, to `option`.
        let weight = u64::from(weights[late]);
        let mut expected = before.totals.to_vec();
        let mut unrepresented = before.unrepresented;
        match was {
            Some(old) => expected[to_index(old)] -= weight,
            None => unrepresented -= weight,
        }
        expected[to_index(option)] += weight;
        assert_eq!(after.totals.to_vec(), expected, "{acts:?}");
        assert_eq!(after.unrepresented, unrepresented, "{acts:?}");
    }
}

// The winner is the option with the most weight; a tie, or nothing counted, has none.
#[test]
fn a_tie_has_no_winner() {
    let winner = |acts: &[Act]| count_votes(&electors(acts), 3).winner;
    assert_eq!(winner(&[Act::Vote(0), Act::Vote(1), Act::Vote(1)]), Some(1));
    assert_eq!(winner(&[Act::Vote(0), Act::Vote(1), Act::Vote(2)]), None);
    assert_eq!(
        winner(&[Act::Delegate(vec![1]), Act::Delegate(vec![])]),
        None
    );
}

// A member who voted decides its own weight: its delegations are not followed, and nobody's weight
// passes through it to another vote.
#[test]
fn a_voter_is_the_end_of_every_chain_through_it() {
    // Seat 0 ranks seat 1. Seat 1 votes no, and also ranks seat 2, who votes yes.
    let electors = [
        Elector::new(1, &[1], None, None),
        Elector::new(1, &[2], Some(NO), None),
        Elector::new(1, &[], Some(YES), None),
    ];
    let resolution = resolve(&electors);
    assert_eq!(
        (resolution.voter(0), resolution.next_hop(1)),
        (Some(1), None)
    );
    assert_eq!(count_votes(&electors, 2).totals.to_vec(), [1, 2]);
}

// The most weight one member decided counts its late vote for itself, and its vote from before the
// freeze for everyone whose chain ends there.
#[test]
fn heaviest_counts_what_each_member_decided() {
    // Seats 0 and 1 rank seat 2, who votes yes and then, late, no. Seat 3 votes late, alone.
    let electors = [
        Elector::new(2, &[2], None, None),
        Elector::new(3, &[2], None, None),
        Elector::new(1, &[], Some(YES), Some(NO)),
        Elector::new(4, &[], None, Some(NO)),
    ];
    let outcome = count_votes(&electors, 2);
    assert_eq!((outcome.totals.to_vec(), outcome.heaviest), (vec![5, 5], 6));
}
