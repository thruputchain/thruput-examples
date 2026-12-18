//! A Secret Santa draw from start to finish, and the ways a run fails and recovers.
//!
//! Members are simulated in [`common`]: each makes their keys, posts and letters off chain, as a
//! wallet would. Time is frozen, and each phase is entered by pinning the next block's time.

// Each test target uses part of the shared harness.
#[allow(dead_code)]
mod common;

use common::{BOND, Draw, FUNDS, Member, WINDOW, error, sha256};
use curve25519_dalek::scalar::Scalar;
use secret_santa::*;
use std::panic::AssertUnwindSafe;
use thruput_sdk::*;

// Five friends draw names. Every phase's posts land together in one block: each member writes only
// their own slots, and adds to the sums without reading them. Then each friend opens the letters
// to their place on the circle: exactly one is real, from the friend they give to, and following
// who gives to whom goes once round all five.
#[test]
fn everyone_learns_whom_they_give_to() {
    let draw = Draw::native(&["ann", "bob", "cat", "dan", "eve"]);
    let everyone = [0, 1, 2, 3, 4];
    assert_eq!(draw.phase(), Phase::Joining);
    draw.join(&everyone);

    draw.enter(0);
    assert_eq!(draw.phase(), Phase::Keys);
    draw.post_keys(&everyone);
    // Everyone posted keys, so mixing opens without waiting out the window.
    assert_eq!(draw.phase(), Phase::Mixing);
    draw.mix(&everyone, |_, post| post);
    assert_eq!(draw.phase(), Phase::Decoding);

    // Anyone can find the pseudonyms from the sums, and the contract checks them. Out of order,
    // or with one changed, they are refused.
    let pseudonyms = draw.solve().expect("the sums solve");
    let mut expected: Vec<Point> = draw.members.iter().map(|m| m.pseudonym).collect();
    expected.sort();
    assert_eq!(pseudonyms.to_vec(), expected);
    let stranger = ContractAddress::named("stranger");
    let mut swapped = pseudonyms.to_vec();
    swapped.swap(0, 1);
    let swapped = Points::try_from(swapped).unwrap();
    let mut changed = pseudonyms.to_vec();
    changed[4] = Member::new("mallory").pseudonym;
    changed.sort();
    let changed = Points::try_from(changed).unwrap();
    draw.call(&stranger, |c| {
        assert_eq!(error(c.try_decode(swapped)), Some(SantaError::NotSorted));
        assert_eq!(error(c.try_decode(changed)), Some(SantaError::Mismatch));
    })
    .assert_success();
    draw.decode();
    // Every friend finds their pseudonym on the circle, and accepts it, in one block.
    assert_eq!(draw.phase(), Phase::Accepting);
    draw.accept(&everyone);
    assert_eq!(draw.phase(), Phase::Drawn);
    let circle = draw.view(|c| c.circle()).to_vec();
    assert_eq!(circle, expected);

    // A member who has not sent their letters cannot take the bond back yet.
    draw.call(&draw.members[0].account, |c| {
        assert_eq!(error(c.try_withdraw()), Some(SantaError::LettersFirst));
    })
    .assert_success();

    // Everyone sends a letter to every place, in one block.
    let mut letters = Vec::new();
    for (i, member) in draw.members.iter().enumerate() {
        let wish = format!("wish number {i}");
        let sealed = member.letters(&draw.address(), &circle, &wish);
        let sent = draw.call(&member.account, |c| c.send_letters(sealed));
        sent.assert_success();
        for (to, event) in sent
            .filter_events::<Letter>(&draw.address())
            .iter()
            .enumerate()
        {
            letters.push((member.account, to as u32, event.payload().sealed));
        }
    }
    draw.env.advance_block();
    assert_eq!(letters.len(), 25);
    // A dishonest member's decoy need not even be a ciphertext. Wallets skip it.
    let garbage = Sealed {
        ephemeral: [0xff; 32],
        body: [0; 128],
    };
    for place in 0..5 {
        letters.push((draw.members[0].account, place, garbage));
    }

    // Each Santa opens the five letters to their place. One is real, and it comes from whoever
    // holds the next place: the person they give to.
    let mut gives_to = std::collections::HashMap::new();
    for member in &draw.members {
        let real = member.open(&draw.address(), &circle, &letters);
        assert_eq!(real.len(), 1, "exactly one letter to each place is real");
        let (recipient, wish) = &real[0];
        assert_ne!(*recipient, member.account);
        let sender = draw
            .members
            .iter()
            .position(|m| m.account == *recipient)
            .unwrap();
        assert_eq!(*wish, format!("wish number {sender}"));
        let next = circle[(member.place(&circle) + 1) % circle.len()];
        let holder = draw.members.iter().find(|m| m.pseudonym == next).unwrap();
        assert_eq!(*recipient, holder.account);
        gives_to.insert(member.account, *recipient);
    }
    // One circle through everyone: from Ann, following who gives to whom meets all five before
    // it comes back to her. No pairs, and nobody left out.
    let ann = draw.members[0].account;
    let (mut at, mut steps) = (ann, 0);
    while steps == 0 || (at != ann && steps <= 5) {
        at = gives_to[&at];
        steps += 1;
    }
    assert_eq!(steps, 5);

    for member in &draw.members {
        draw.call(&member.account, |c| c.withdraw())
            .assert_success();
    }
    draw.env.advance_block();
    for member in &draw.members {
        assert_eq!(draw.balance(&member.account), FUNDS);
    }
}

// A member's slots are written exclusively, so a second post in the same block cannot land beside
// the first: without that, both would add to the sums. Different members' posts merge.
#[test]
fn a_second_post_in_one_block_does_not_land() {
    let draw = Draw::native(&["ann", "bob", "cat", "dan"]);
    draw.join(&[0, 1, 2, 3]);
    draw.enter(0);
    draw.post_keys(&[0, 1, 2, 3]);

    let members = draw.view(|c| c.members());
    let post = draw.members[0].post(&draw.address(), 1, 0, &members);
    let again = post.clone();
    draw.call(&draw.members[0].account, |c| c.mix(post))
        .assert_success();
    draw.call(&draw.members[0].account, |c| c.mix(again))
        .assert_commit_failed();
    draw.mix(&[1], |_, post| post);

    let post = draw.members[0].post(&draw.address(), 1, 0, &members);
    draw.call(&draw.members[0].account, |c| {
        assert_eq!(error(c.try_mix(post)), Some(SantaError::AlreadyDone));
    })
    .assert_success();
    draw.mix(&[2, 3], |_, post| post);
    draw.decode();
    draw.accept(&[0, 1, 2, 3]);
    assert_eq!(draw.phase(), Phase::Drawn);
}

// A member who posts keys and then never mixes holds the run up. Once the mixing window closes,
// anyone may restart it: the member is ejected, forfeiting the bond, and the others draw without
// them.
#[test]
fn a_member_who_does_not_mix_is_left_out() {
    let mut draw = Draw::native(&["ann", "bob", "cat", "dan", "eve"]);
    let everyone = [0, 1, 2, 3, 4];
    draw.join(&everyone);
    draw.enter(0);
    draw.post_keys(&everyone);
    draw.mix(&[0, 1, 2, 3], |_, post| post);
    assert_eq!(draw.phase(), Phase::Mixing);
    assert!(
        draw.spoiled(&[0, 1, 2, 3]),
        "the pads cancel only once everyone has mixed"
    );

    draw.enter(2);
    assert_eq!(draw.phase(), Phase::Stalled);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.view(|c| c.seat(4)).unwrap().status, Status::Ejected);
    assert_eq!(draw.run().number, 2);
    assert_eq!(draw.phase(), Phase::Keys);

    // A fresh run, with fresh secrets.
    for member in &mut draw.members {
        member.renew();
    }
    draw.call(&draw.members[4].account, |c| {
        let keys = Keys {
            exchange: BASEPOINT,
            commitment: BASEPOINT,
        };
        assert_eq!(error(c.try_post_keys(keys)), Some(SantaError::NotInvited));
    })
    .assert_success();
    draw.post_keys(&[0, 1, 2, 3]);
    assert_eq!(draw.phase(), Phase::Mixing);
    draw.mix(&[0, 1, 2, 3], |_, post| post);
    draw.decode();
    draw.accept(&[0, 1, 2, 3]);
    assert_eq!(draw.view(|c| c.circle()).len(), 4);

    // The ejected member's bond stays in the contract.
    draw.call(&draw.members[4].account, |c| {
        assert_eq!(error(c.try_withdraw()), Some(SantaError::NotInvited));
    })
    .assert_success();
    assert_eq!(draw.balance(&draw.address()), 5 * i128::from(BOND));
}

// A jammer posts something other than the powers of one pseudonym. The sums then solve to
// nothing, and nobody can decode the run. Once the decoding window closes, members reveal their
// secrets, and the contract checks each post: the jammer's does not open, and the jammer is
// ejected. The run is unmasked, so the next one starts with fresh secrets.
#[test]
fn a_jammer_is_found_and_left_out() {
    let mut draw = Draw::native(&["ann", "bob", "cat", "dan", "eve"]);
    let everyone = [0, 1, 2, 3, 4];
    draw.join(&everyone);
    draw.enter(0);
    draw.post_keys(&everyone);
    draw.mix(&everyone, |i, post| {
        if i != 2 {
            return post;
        }
        // Cat adds one to her last value.
        let mut values = post.to_vec();
        let last = curve25519_dalek::scalar::Scalar::from_canonical_bytes(values[4]).unwrap();
        values[4] = (last + curve25519_dalek::scalar::Scalar::ONE).to_bytes();
        Points::try_from(values).unwrap()
    });
    assert_eq!(draw.phase(), Phase::Decoding);
    assert!(draw.spoiled(&[0, 1, 3, 4]));
    let mut honest: Vec<Point> = draw.members.iter().map(|m| m.pseudonym).collect();
    honest.sort();
    let honest = Points::try_from(honest).unwrap();
    draw.call(&ContractAddress::named("anyone"), |c| {
        assert_eq!(error(c.try_decode(honest)), Some(SantaError::Mismatch));
    })
    .assert_success();

    draw.enter(3);
    assert_eq!(draw.phase(), Phase::Revealing);
    for i in [0, 1, 3, 4] {
        let (secret, pseudonym, salt) = draw.members[i].reveal();
        draw.call(&draw.members[i].account, |c| {
            c.reveal(secret, pseudonym, salt)
        })
        .assert_success();
    }
    let (secret, pseudonym, salt) = draw.members[2].reveal();
    draw.call(&draw.members[2].account, |c| {
        assert_eq!(
            error(c.try_reveal(secret, pseudonym, salt)),
            Some(SantaError::Mismatch)
        );
    })
    .assert_success();
    draw.env.advance_block();

    draw.enter(4);
    assert_eq!(draw.phase(), Phase::Stalled);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.view(|c| c.seat(2)).unwrap().status, Status::Ejected);
    for i in [0, 1, 3, 4] {
        assert_eq!(draw.view(|c| c.seat(i)).unwrap().status, Status::Joined);
    }

    for member in &mut draw.members {
        member.renew();
    }
    draw.post_keys(&[0, 1, 3, 4]);
    draw.mix(&[0, 1, 3, 4], |_, post| post);
    draw.decode();
    draw.accept(&[0, 1, 3, 4]);
    assert_eq!(draw.phase(), Phase::Drawn);
}

// Two colluders who post the same pseudonym also make the sums unsolvable, though each post is
// well formed. Their pseudonym can be claimed only once in the reveal, so one of them is ejected.
#[test]
fn a_pseudonym_is_revealed_once() {
    let mut draw = Draw::native(&["ann", "bob", "cat", "dan"]);
    let everyone = [0, 1, 2, 3];
    draw.join(&everyone);
    draw.enter(0);
    let (left, right) = draw.members.split_at_mut(3);
    right[0].copy_pseudonym_of(&left[2]);
    draw.post_keys(&everyone);
    draw.mix(&everyone, |_, post| post);
    // A repeated pseudonym is a repeated root, so these sums never solve.
    assert_eq!(draw.solve(), None);

    draw.enter(3);
    for i in [0, 1, 2] {
        let (secret, pseudonym, salt) = draw.members[i].reveal();
        draw.call(&draw.members[i].account, |c| {
            c.reveal(secret, pseudonym, salt)
        })
        .assert_success();
    }
    draw.env.advance_block();
    let (secret, pseudonym, salt) = draw.members[3].reveal();
    draw.call(&draw.members[3].account, |c| {
        assert_eq!(
            error(c.try_reveal(secret, pseudonym, salt)),
            Some(SantaError::Duplicate)
        );
    })
    .assert_success();

    draw.enter(4);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.view(|c| c.seat(3)).unwrap().status, Status::Ejected);
}

// The last member to mix sees everyone else's total. Posting the difference between the power
// sums of a circle of their own and that total makes the sums solve to it, and it decodes. But
// nobody else finds their pseudonym on it, so nobody else accepts it. The run is revealed, every
// other post opens, the forger's does not, and the forger is ejected.
#[test]
fn the_last_to_mix_cannot_forge_the_circle() {
    let draw = Draw::native(&["ann", "bob", "cat", "dan"]);
    let everyone = [0, 1, 2, 3];
    draw.join(&everyone);
    draw.enter(0);
    draw.post_keys(&everyone);
    draw.mix(&[0, 1, 2], |_, post| post);

    // Dan makes up four pseudonyms, and posts what turns the others' total into their power sums.
    let mut forged: Vec<Point> = (0..4)
        .map(|i| Member::new(&format!("forged {i}")).pseudonym)
        .collect();
    forged.sort();
    let scalars: Vec<Scalar> = forged
        .iter()
        .map(|p| Scalar::from_canonical_bytes(*p).unwrap())
        .collect();
    let totals = draw.view(|c| c.sums());
    let post: Vec<Point> = totals
        .iter()
        .enumerate()
        .map(|(slot, total)| {
            let target: Scalar = scalars
                .iter()
                .map(|m| dcnet::powers(*m, slot + 1).last().unwrap())
                .sum();
            (target - Scalar::from_canonical_bytes(*total).unwrap()).to_bytes()
        })
        .collect();
    let post = Points::try_from(post).unwrap();
    draw.call(&draw.members[3].account, |c| c.mix(post))
        .assert_success();
    draw.env.advance_block();

    // The forged circle checks out against the sums.
    assert_eq!(draw.solve().unwrap().to_vec(), forged);
    draw.decode();
    assert_eq!(draw.phase(), Phase::Accepting);
    let circle = draw.view(|c| c.circle()).to_vec();
    for i in [0, 1, 2] {
        assert!(!draw.members[i].accepts(&circle));
    }
    draw.call(&draw.members[3].account, |c| c.accept())
        .assert_success();

    // Not everyone accepted, so the run is revealed.
    draw.enter(4);
    assert_eq!(draw.phase(), Phase::Revealing);
    for i in [0, 1, 2] {
        let (secret, pseudonym, salt) = draw.members[i].reveal();
        draw.call(&draw.members[i].account, |c| {
            c.reveal(secret, pseudonym, salt)
        })
        .assert_success();
    }
    let (secret, pseudonym, salt) = draw.members[3].reveal();
    draw.call(&draw.members[3].account, |c| {
        assert_eq!(
            error(c.try_reveal(secret, pseudonym, salt)),
            Some(SantaError::Mismatch)
        );
    })
    .assert_success();
    draw.env.advance_block();

    draw.enter(5);
    assert_eq!(draw.phase(), Phase::Stalled);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.view(|c| c.seat(3)).unwrap().status, Status::Ejected);
    for i in [0, 1, 2] {
        assert_eq!(draw.view(|c| c.seat(i)).unwrap().status, Status::Joined);
    }
}

// A member who refuses a fair circle spoils the run, but not for free. When the run is revealed,
// every post opens, so the circle held every member's pseudonym, and the one who did not accept it
// is ejected.
#[test]
fn a_member_who_refuses_a_fair_circle_is_left_out() {
    let draw = Draw::native(&["ann", "bob", "cat", "dan", "eve"]);
    let everyone = [0, 1, 2, 3, 4];
    draw.join(&everyone);
    draw.enter(0);
    draw.post_keys(&everyone);
    draw.mix(&everyone, |_, post| post);
    draw.decode();
    draw.accept(&[0, 1, 2, 3]);
    assert_eq!(draw.phase(), Phase::Accepting);

    draw.enter(4);
    assert_eq!(draw.phase(), Phase::Revealing);
    for i in everyone {
        let (secret, pseudonym, salt) = draw.members[i].reveal();
        draw.call(&draw.members[i].account, |c| {
            c.reveal(secret, pseudonym, salt)
        })
        .assert_success();
    }
    draw.env.advance_block();

    draw.enter(5);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.view(|c| c.seat(4)).unwrap().status, Status::Ejected);
    for i in [0, 1, 2, 3] {
        assert_eq!(draw.view(|c| c.seat(i)).unwrap().status, Status::Joined);
    }
    assert_eq!(draw.run().number, 2);
}

// Ann posts Dan's exchange key as her own. A wallet that found its seat by its key would find
// Ann's, and post as her: Dan's post would not open, and Dan would lose his bond. Dan's wallet
// asks the contract for his seat instead. Ann cannot compute pads for a key she has no secret
// for, so her post jams the run, she cannot reveal, and she is the one ejected.
#[test]
fn a_copied_exchange_key_fools_no_wallet() {
    let draw = Draw::native(&["ann", "bob", "cat", "dan"]);
    let everyone = [0, 1, 2, 3];
    draw.join(&everyone);
    draw.enter(0);
    let address = draw.address();
    let copied = Keys {
        exchange: draw.members[3].keys(&address, 1).exchange,
        commitment: draw.members[0].keys(&address, 1).commitment,
    };
    draw.call(&draw.members[0].account, |c| c.post_keys(copied))
        .assert_success();
    draw.post_keys(&[1, 2, 3]);
    // Ann mixes as best she can, with a secret that is not her key's.
    let ann_post = draw.members[0].post(&address, 1, 0, &swap_key(&draw, 3));
    draw.call(&draw.members[0].account, |c| c.mix(ann_post))
        .assert_success();
    draw.mix(&[1, 2, 3], |_, post| post);
    assert!(draw.spoiled(&[1, 2, 3]));

    draw.enter(3);
    for i in [1, 2, 3] {
        let (secret, pseudonym, salt) = draw.members[i].reveal();
        draw.call(&draw.members[i].account, |c| {
            c.reveal(secret, pseudonym, salt)
        })
        .assert_success();
    }
    let (secret, pseudonym, salt) = draw.members[0].reveal();
    draw.call(&draw.members[0].account, |c| {
        assert_eq!(
            error(c.try_reveal(secret, pseudonym, salt)),
            Some(SantaError::Mismatch)
        );
    })
    .assert_success();
    draw.env.advance_block();

    draw.enter(4);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.view(|c| c.seat(0)).unwrap().status, Status::Ejected);
    assert_eq!(draw.view(|c| c.seat(3)).unwrap().status, Status::Joined);
}

// The run's members, as Ann's wallet would see them if seat 0 held her own key rather than the
// copy of `of`'s she posted.
fn swap_key(draw: &Draw, of: usize) -> Vec<secret_santa::Member> {
    let address = draw.address();
    let theirs = draw.members[of].keys(&address, 1).exchange;
    let mine = draw.members[0].keys(&address, 1).exchange;
    draw.view(|c| c.members())
        .iter()
        .map(|member| secret_santa::Member {
            exchange: if member.seat == 0 && member.exchange == theirs {
                mine
            } else {
                member.exchange
            },
            ..*member
        })
        .collect()
}

// Ann posts Dan's commitment as her own, and later Dan's pseudonym as her message. The two make
// the sums unsolvable, and the run is revealed. Dan's reveal shows his salt, and Ann races to use
// it first. A commitment is bound to its member's account, though, so Ann's does not open: she is
// ejected, and Dan keeps his pseudonym and his bond.
#[test]
fn a_copied_commitment_does_not_open() {
    let mut draw = Draw::native(&["ann", "bob", "cat", "dan"]);
    let everyone = [0, 1, 2, 3];
    draw.join(&everyone);
    draw.enter(0);
    let address = draw.address();
    let copied = Keys {
        exchange: draw.members[0].keys(&address, 1).exchange,
        commitment: draw.members[3].keys(&address, 1).commitment,
    };
    let (ann, rest) = draw.members.split_at_mut(1);
    ann[0].copy_pseudonym_of(&rest[2]);
    draw.call(&draw.members[0].account, |c| c.post_keys(copied))
        .assert_success();
    draw.post_keys(&[1, 2, 3]);
    draw.mix(&everyone, |_, post| post);
    // A repeated pseudonym is a repeated root, so these sums never solve.
    assert_eq!(draw.solve(), None);

    draw.enter(3);
    let (secret, _, _) = draw.members[0].reveal();
    let (_, pseudonym, salt) = draw.members[3].reveal();
    draw.call(&draw.members[0].account, |c| {
        assert_eq!(
            error(c.try_reveal(secret, pseudonym, salt)),
            Some(SantaError::Mismatch)
        );
    })
    .assert_success();
    for i in [1, 2, 3] {
        let (secret, pseudonym, salt) = draw.members[i].reveal();
        draw.call(&draw.members[i].account, |c| {
            c.reveal(secret, pseudonym, salt)
        })
        .assert_success();
    }
    draw.env.advance_block();

    draw.enter(4);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.view(|c| c.seat(0)).unwrap().status, Status::Ejected);
    assert_eq!(draw.view(|c| c.seat(3)).unwrap().status, Status::Joined);
}

// With fewer than four members, nobody's draw would be secret: with three, knowing whom you give to
// tells you who gives to you. The run stalls, the draw is called off, and those who joined take
// their bonds back.
#[test]
fn too_few_members_call_the_draw_off() {
    let draw = Draw::native(&["ann", "bob", "cat", "dan"]);
    draw.join(&[0, 1]);
    draw.enter(0);
    draw.post_keys(&[0, 1]);
    assert_eq!(draw.phase(), Phase::Stalled);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.phase(), Phase::Canceled);

    for i in [0, 1] {
        draw.call(&draw.members[i].account, |c| c.withdraw())
            .assert_success();
    }
    draw.call(&draw.members[2].account, |c| {
        assert_eq!(error(c.try_withdraw()), Some(SantaError::NotInvited));
    })
    .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.balance(&draw.members[0].account), FUNDS);
    assert_eq!(draw.balance(&draw.address()), 0);
}

// Five join, but only three post keys before the window closes. Nobody is at fault, and another run
// would most likely find the same three, so the draw is called off at once rather than after
// eight runs, and everyone takes their bond back.
#[test]
fn a_run_with_too_few_keys_calls_the_draw_off() {
    let draw = Draw::native(&["ann", "bob", "cat", "dan", "eve"]);
    let everyone = [0, 1, 2, 3, 4];
    draw.join(&everyone);
    draw.enter(0);
    draw.post_keys(&[0, 1, 2]);
    assert_eq!(draw.phase(), Phase::Keys);

    draw.enter(1);
    assert_eq!(draw.phase(), Phase::Stalled);
    draw.call(&ContractAddress::named("anyone"), |c| c.restart())
        .assert_success();
    draw.env.advance_block();
    assert_eq!(draw.phase(), Phase::Canceled);
    for i in everyone {
        draw.call(&draw.members[i].account, |c| c.withdraw())
            .assert_success();
    }
    draw.env.advance_block();
    assert_eq!(draw.balance(&draw.address()), 0);
}

#[test]
fn a_bad_setup_is_refused() {
    let env = TestEnvironment::no_cost();
    let code = ContractHash::<SecretSantaClient>::of_mock(&register_mock_contract(&env));
    let ann = ContractAddress::named("ann");
    let bob = ContractAddress::named("bob");
    let cat = ContractAddress::named("cat");
    let dan = ContractAddress::named("dan");
    let cases = [
        (vec![ann, bob, cat], WINDOW),
        (vec![ann, bob, cat, ann], WINDOW),
        (vec![ann, bob, cat, dan], TimeSpan::ZERO),
    ];
    for (nonce, (invitees, window)) in cases.into_iter().enumerate() {
        let invitees = Invitees::try_from(invitees).unwrap();
        env.transact(|tx| {
            tx.call(&ann).run(AssertUnwindSafe(|| {
                let santa = code.deploy(&DeployNonce::new(SHA256Hash::new(sha256(&[nonce as u8]))));
                assert_eq!(
                    error(santa.client().try_initialize(invitees, BOND, window)),
                    Some(SantaError::BadSetup)
                );
            }))
        })
        .assert_success();
    }
}
