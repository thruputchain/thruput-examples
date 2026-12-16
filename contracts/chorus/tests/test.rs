mod common;

use chorus::ring::{self, Point};
use chorus::*;
use common::*;
use curve25519_dalek::ristretto::CompressedRistretto;
use thruput_sdk::*;
use xdrs::cxs;

const AMOUNT: i128 = 500;
const TIP: i128 = 10;

/// The group's order, ℓ, little-endian: a response this large is not a scalar the host call takes.
const ORDER: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

// `a + b`, as 256-bit little-endian numbers.
fn add(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut sum = [0u8; 32];
    let mut carry = 0u16;
    for i in 0..32 {
        let s = u16::from(a[i]) + u16::from(b[i]) + carry;
        sum[i] = s as u8;
        carry = s >> 8;
    }
    assert_eq!(carry, 0);
    sum
}

/////////////////////// Approving and paying /////////////////////////////////////////////////////

// Three of eight members approve, each sent by a relayer who takes the tip. The motion pays from
// the block after the third.
#[test]
fn a_quorum_of_approvals_pays_the_motion() {
    let f = Fixture::new(8, 3);
    let proposer = f.balance("proposer");
    let id = f.propose(f.proposal(AMOUNT, TIP));
    assert_eq!(f.balance("proposer"), proposer - 8 * TIP);
    assert_eq!(f.escrow(id), 8 * TIP);

    f.approve_all(id, [1, 4]);
    assert_eq!(f.approvals(id), 2);
    f.refused("anyone", ChorusError::NoQuorum, move |c| {
        c.try_execute(id).unwrap_err()
    });

    f.approve_all(id, [6]);
    assert_eq!(f.approvals(id), 3);
    f.call("anyone", move |c| c.execute(id));
    f.next();

    assert!(f.motion(id).paid);
    assert_eq!(f.balance(PAYEE), AMOUNT);
    assert_eq!(f.treasury(), TREASURY - AMOUNT);
    assert_eq!(f.balance("relayer"), PURSE + TREASURY + 3 * TIP);
    assert_eq!(f.escrow(id), 5 * TIP);
}

// Every member of the ring can approve.
#[test]
fn every_member_can_approve() {
    let f = Fixture::new(8, 8);
    let id = f.propose(f.proposal(AMOUNT, 0));
    f.approve_all(id, 0..8);
    assert_eq!(f.approvals(id), 8);
    f.call("anyone", move |c| c.execute(id));
}

// A ring of 34 fills one page and starts a second: members at each end of each page approve.
#[test]
fn a_ring_reads_across_pages() {
    let f = Fixture::new(34, 4);
    let id = f.propose(f.proposal(AMOUNT, 0));
    assert_eq!(
        f.ring(id),
        f.members.iter().map(|m| m.key).collect::<Vec<_>>()
    );
    f.approve_all(id, [0, 31, 32, 33]);
    assert_eq!(f.approvals(id), 4);
}

// Approvals from a crowd land in one block: each writes only its own tag, and adds to the count
// and takes from the escrow, which merge.
#[test]
fn a_crowd_approves_in_one_block() {
    let relayers = names("relayer", 24);
    let people: Vec<&str> = relayers.iter().map(String::as_str).collect();
    let f = Fixture::with(Storage::Free, Code::Native, 24, 20, &people);
    let id = f.propose(f.proposal(AMOUNT, TIP));
    let txs = relayers
        .iter()
        .enumerate()
        .map(|(index, relayer)| {
            let approval = f.sign(id, index);
            f.pending(relayer, move |c| {
                c.approve(id, approval);
            })
        })
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 24);
    f.next();
    assert_eq!(f.approvals(id), 24);
    assert_eq!(f.escrow(id), 0);
    for relayer in &relayers {
        assert_eq!(f.balance(relayer), PURSE + TREASURY + TIP);
    }
    f.call("anyone", move |c| c.execute(id));
}

// The base point is hashed from the motion's id, and a client finds the same one off the chain.
#[test]
fn a_client_finds_the_motions_base() {
    let f = Fixture::new(3, 1);
    let proposal = f.proposal(AMOUNT, TIP);
    let id = f.propose(proposal);
    let preimage = motion_preimage(&f.chorus, &addr("proposer"), &proposal);
    assert_eq!(id, sha256(&preimage));

    let seed = sha256(&[BASE_DOMAIN, &*id].concat());
    let base = (0..=u8::MAX)
        .map(|counter| {
            let mut candidate = *sha256(&[&*seed, &[counter][..]].concat());
            candidate[0] &= 0xfe;
            candidate[31] &= 0x7f;
            candidate
        })
        .find(|candidate| CompressedRistretto(*candidate).decompress().is_some())
        .unwrap();
    assert_eq!(f.motion(id).base, base);
}

/////////////////////// One approval a member ////////////////////////////////////////////////////

// A member who signs again signs differently, but with the same tag, which counts once.
#[test]
fn a_member_approves_a_motion_once() {
    let f = Fixture::new(5, 2);
    let id = f.propose(f.proposal(AMOUNT, TIP));
    let first = f.sign(id, 2);
    let base = f.motion(id).base;
    let again = sign(
        &f.context(id),
        &base,
        &f.ring(id),
        2,
        &f.members[2].secret,
        b"fresh randomness",
    );
    assert_ne!(first.responses, again.responses);
    assert_eq!(first.tag, again.tag);
    assert_eq!(first.tag, f.members[2].tag(&base));

    f.approve("relayer", id, first);
    f.next();
    f.refused("relayer", ChorusError::AlreadyApproved, move |c| {
        c.try_approve(id, again).unwrap_err()
    });
    assert_eq!(f.approvals(id), 1);
    f.refused("anyone", ChorusError::NoQuorum, move |c| {
        c.try_execute(id).unwrap_err()
    });
}

// Two approvals with one tag in one block both find it free, and both write it exclusively: one
// lands.
#[test]
fn one_tag_twice_in_one_block_lands_once() {
    let f = Fixture::with(Storage::Free, Code::Native, 5, 2, &["other"]);
    let id = f.propose(f.proposal(AMOUNT, TIP));
    let approval = f.sign(id, 3);
    let copy = approval.clone();
    let results = commit_all(vec![
        f.pending("relayer", move |c| {
            c.approve(id, approval);
        }),
        f.pending("other", move |c| {
            c.approve(id, copy);
        }),
    ]);
    assert_eq!(results[0], TryCommitResult::Ok);
    assert_ne!(results[1], TryCommitResult::Ok);
    f.next();
    assert_eq!(f.approvals(id), 1);
    assert_eq!(f.escrow(id), 4 * TIP);
}

// A member's tags on two motions differ from each other and from their key, and each counts on
// its own motion.
#[test]
fn tags_differ_from_motion_to_motion() {
    let f = Fixture::new(4, 1);
    let first = f.propose(f.proposal(AMOUNT, TIP));
    let second = f.propose(f.proposal(AMOUNT + 1, TIP));
    let a = f.sign(first, 0);
    let b = f.sign(second, 0);
    assert_ne!(a.tag, b.tag);
    assert_ne!(a.tag, f.members[0].key);
    f.approve("relayer", first, a);
    f.approve("relayer", second, b);
    f.next();
    assert_eq!((f.approvals(first), f.approvals(second)), (1, 1));
}

/////////////////////// Forgeries ////////////////////////////////////////////////////////////////

// Only a member's key closes the ring. Everything else is refused: an outsider's key, any
// changed byte, a response written past ℓ, a challenge too large to be one, a tag that is not a
// point or is the identity, and a ring of the wrong size.
#[test]
fn forged_approvals_are_refused() {
    let f = Fixture::new(6, 2);
    let id = f.propose(f.proposal(AMOUNT, TIP));
    let base = f.motion(id).base;
    let ring = f.ring(id);
    let good = f.sign(id, 1);

    let outsider = Member::new("outsider");
    let mut forgeries = vec![sign(
        &f.context(id),
        &base,
        &ring,
        1,
        &outsider.secret,
        b"x",
    )];

    let mut changed = good.clone();
    changed.responses[4][0] ^= 1;
    forgeries.push(changed);

    let mut changed = good.clone();
    changed.challenge[0] ^= 1;
    forgeries.push(changed);

    // Another member's tag: the ring was closed under this one.
    let mut changed = good.clone();
    changed.tag = f.members[2].tag(&base);
    forgeries.push(changed);

    // The same scalar, written as itself plus ℓ: the host call takes only the canonical form.
    let mut changed = good.clone();
    changed.responses[0] = add(&changed.responses[0], &ORDER);
    forgeries.push(changed);

    let mut changed = good.clone();
    changed.challenge[31] |= 0x10;
    forgeries.push(changed);

    let mut changed = good.clone();
    changed.tag = [0xff; 32];
    forgeries.push(changed);

    let mut changed = good.clone();
    changed.tag = ring::IDENTITY;
    forgeries.push(changed);

    for forgery in forgeries {
        f.refused("relayer", ChorusError::BadSignature, move |c| {
            c.try_approve(id, forgery).unwrap_err()
        });
    }

    let mut short = good.clone();
    short.responses.pop();
    f.refused("relayer", ChorusError::WrongRing, move |c| {
        c.try_approve(id, short).unwrap_err()
    });

    f.approve("relayer", id, good);
}

// An approval is bound to its motion, its chorus and its network: replayed anywhere else, its
// ring does not close.
#[test]
fn an_approval_counts_only_where_it_was_signed() {
    let f = Fixture::new(4, 1);
    let id = f.propose(f.proposal(AMOUNT, TIP));
    let other = f.propose(f.proposal(AMOUNT, TIP + 1));
    let base = f.motion(id).base;
    let ring = f.ring(id);
    let secret = f.members[0].secret;

    // Signed for `id`, sent for `other`.
    let approval = f.sign(id, 0);
    f.refused("relayer", ChorusError::BadSignature, move |c| {
        c.try_approve(other, approval).unwrap_err()
    });

    let mut elsewhere = f.context(id);
    elsewhere.chorus = addr("another chorus");
    let approval = sign(&elsewhere, &base, &ring, 0, &secret, b"x");
    f.refused("relayer", ChorusError::BadSignature, move |c| {
        c.try_approve(id, approval).unwrap_err()
    });

    let mut elsewhere = f.context(id);
    elsewhere.network = sha256(b"another network");
    let approval = sign(&elsewhere, &base, &ring, 0, &secret, b"x");
    f.refused("relayer", ChorusError::BadSignature, move |c| {
        c.try_approve(id, approval).unwrap_err()
    });
}

/////////////////////// The roll ////////////////////////////////////////////////////////////////

// A motion's ring is the roll as it was when it was proposed: a member enrolled later counts only
// for later motions.
#[test]
fn a_motion_keeps_its_ring() {
    let f = Fixture::new(3, 1);
    let early = f.propose(f.proposal(AMOUNT, TIP));
    let late = Member::new("late");
    let key = late.key;
    f.call("organizer", move |c| c.enroll(vec![key]));
    f.next();
    let later = f.propose(f.proposal(AMOUNT + 1, TIP));
    assert_eq!(f.motion(early).ring, 3);
    assert_eq!(f.motion(later).ring, 4);
    assert_eq!(f.escrow(early), 3 * TIP);

    // In the early ring, the late member's key is not there to close it.
    let ring = f.ring(early);
    let base = f.motion(early).base;
    let approval = sign(&f.context(early), &base, &ring, 0, &late.secret, b"x");
    f.refused("relayer", ChorusError::BadSignature, move |c| {
        c.try_approve(early, approval).unwrap_err()
    });
    // A ring of four does not fit a motion of three.
    let ring = f.ring(later);
    let approval = sign(&f.context(early), &base, &ring, 3, &late.secret, b"x");
    f.refused("relayer", ChorusError::WrongRing, move |c| {
        c.try_approve(early, approval).unwrap_err()
    });

    let base = f.motion(later).base;
    let approval = sign(&f.context(later), &base, &ring, 3, &late.secret, b"x");
    f.approve("relayer", later, approval);
}

// Only the organizer enrolls, only points other than the identity, up to the most a roll holds,
// and nobody once the roll is sealed.
#[test]
fn the_organizer_keeps_the_roll() {
    let f = Fixture::new(2, 1);
    let key = Member::new("new").key;
    f.refused("member-0", ChorusError::NotOrganizer, move |c| {
        c.try_enroll(vec![key]).unwrap_err()
    });
    f.refused("member-0", ChorusError::NotOrganizer, |c| {
        c.try_seal().unwrap_err()
    });
    for bad in [ring::IDENTITY, [0xff; 32]] {
        f.refused("organizer", ChorusError::BadKey, move |c| {
            c.try_enroll(vec![key, bad]).unwrap_err()
        });
    }
    let too_many = vec![key; (MAX_MEMBERS - 1) as usize];
    f.refused("organizer", ChorusError::RollFull, move |c| {
        c.try_enroll(too_many).unwrap_err()
    });
    assert_eq!(f.roll().size, 2);

    f.call("organizer", |c| c.seal());
    f.next();
    assert!(f.roll().sealed);
    f.refused("organizer", ChorusError::Sealed, move |c| {
        c.try_enroll(vec![key]).unwrap_err()
    });
}

// The roll fills page by page, and the last page's unused keys read as zeros.
#[test]
fn the_roll_fills_page_by_page() {
    let f = Fixture::new(33, 1);
    assert_eq!(f.roll().size, 33);
    let second: Page = f.call("viewer", |c| c.page(1)).assert_return_as();
    assert_eq!(second.keys[0], f.members[32].key);
    assert!(second.keys[1..].iter().all(|key| *key == [0; 32]));
    let empty: Page = f.call("viewer", |c| c.page(2)).assert_return_as();
    assert!(empty.keys.iter().all(|key| *key == [0; 32]));
}

/////////////////////// Motions /////////////////////////////////////////////////////////////////

// A proposal pays something, tips nothing or more, and closes later than now; a proposer proposes
// each once; and the roll must hold the quorum.
#[test]
fn proposals_are_checked() {
    let f = Fixture::new(3, 2);
    let breaks: Vec<fn(&mut Proposal)> = vec![
        |p| p.amount = 0,
        |p| p.tip = -1,
        |p| p.tip = i128::MAX,
        |p| p.closes = TimePoint::UNIX_EPOCH,
    ];
    for broken in breaks {
        let mut proposal = f.proposal(AMOUNT, TIP);
        broken(&mut proposal);
        f.refused("proposer", ChorusError::InvalidProposal, move |c| {
            c.try_propose(proposal).unwrap_err()
        });
    }

    let proposal = f.proposal(AMOUNT, TIP);
    f.propose(proposal);
    f.refused("proposer", ChorusError::AlreadyProposed, move |c| {
        c.try_propose(proposal).unwrap_err()
    });

    let small = Fixture::new(2, 3);
    let proposal = small.proposal(AMOUNT, TIP);
    small.refused("proposer", ChorusError::RollTooSmall, move |c| {
        c.try_propose(proposal).unwrap_err()
    });
}

// Approvals stop when a motion closes, and once it has paid.
#[test]
fn approvals_stop_when_a_motion_closes_or_pays() {
    let f = Fixture::new(4, 1);
    let mut proposal = f.proposal(AMOUNT, TIP);
    proposal.closes = f.now() + TimeSpan::from_secs(3);
    let short = f.propose(proposal);
    let late = f.sign(short, 0);
    f.next();
    f.next();
    f.refused("relayer", ChorusError::Closed, move |c| {
        c.try_approve(short, late).unwrap_err()
    });

    let id = f.propose(f.proposal(AMOUNT, TIP));
    f.approve_all(id, [0]);
    f.call("anyone", move |c| c.execute(id));
    f.next();
    let after = f.sign(id, 1);
    f.refused("relayer", ChorusError::Paid, move |c| {
        c.try_approve(id, after).unwrap_err()
    });
}

// An approval counts from the block after it lands: in its own block, the count is still short.
#[test]
fn an_approval_counts_from_the_next_block() {
    let f = Fixture::new(4, 2);
    let id = f.propose(f.proposal(AMOUNT, TIP));
    f.approve_all(id, [0]);
    let approval = f.sign(id, 1);
    f.approve("relayer", id, approval);
    f.refused("anyone", ChorusError::NoQuorum, move |c| {
        c.try_execute(id).unwrap_err()
    });
    f.next();
    f.call("anyone", move |c| c.execute(id));
}

// Two executions of one motion in one block both find it unpaid, and both write it exclusively:
// one lands, and it pays once.
#[test]
fn a_motion_pays_once() {
    let f = Fixture::new(3, 1);
    let id = f.propose(f.proposal(AMOUNT, TIP));
    f.approve_all(id, [2]);
    let results = commit_all(vec![
        f.pending("anyone", move |c| c.execute(id)),
        f.pending("someone", move |c| c.execute(id)),
    ]);
    assert_eq!(admitted(&results), 1);
    f.next();
    f.refused("anyone", ChorusError::Paid, move |c| {
        c.try_execute(id).unwrap_err()
    });
    assert_eq!(f.balance(PAYEE), AMOUNT);
    assert_eq!(f.treasury(), TREASURY - AMOUNT);
}

// The treasury pays only what it holds. Two motions that each fit it, but not together, both
// find enough as the block begins: the runtime lets one of them land.
#[test]
fn the_treasury_pays_only_what_it_holds() {
    let f = Fixture::new(3, 1);
    let greedy = f.propose(f.proposal(TREASURY + 1, TIP));
    let first = f.propose(f.proposal(TREASURY / 2 + 1, TIP));
    let second = f.propose(f.proposal(TREASURY / 2 + 2, TIP));
    for id in [greedy, first, second] {
        f.approve_all(id, [0]);
    }
    f.refused("anyone", ChorusError::TreasuryShort, move |c| {
        c.try_execute(greedy).unwrap_err()
    });
    let results = commit_all(vec![
        f.pending("anyone", move |c| c.execute(first)),
        f.pending("anyone", move |c| c.execute(second)),
    ]);
    assert_eq!(results[0], TryCommitResult::Ok);
    assert_ne!(results[1], TryCommitResult::Ok);
    f.next();
    assert_eq!(f.treasury(), TREASURY - (TREASURY / 2 + 1));
    f.refused("anyone", ChorusError::TreasuryShort, move |c| {
        c.try_execute(second).unwrap_err()
    });

    // Funding again pays it.
    f.call("funder", |c| c.fund(TREASURY));
    f.next();
    f.call("anyone", move |c| c.execute(second));
}

// Funders land together: funding only adds.
#[test]
fn funders_land_in_one_block() {
    let funders = names("funder", 10);
    let people: Vec<&str> = funders.iter().map(String::as_str).collect();
    let f = Fixture::with(Storage::Free, Code::Native, 2, 1, &people);
    let txs = funders
        .iter()
        .map(|funder| f.pending(funder, |c| c.fund(7)))
        .collect();
    assert_eq!(admitted(&commit_all(txs)), 10);
    f.next();
    assert_eq!(f.treasury(), TREASURY + 70);
    f.refused("funder-0", ChorusError::InvalidAmount, |c| {
        c.try_fund(0).unwrap_err()
    });
}

/////////////////////// Tips and escrow /////////////////////////////////////////////////////////

// The proposer escrows a tip for every member of the ring. Approvals spend it, and once the
// motion has paid, the proposer gets the rest back, once.
#[test]
fn the_proposer_gets_back_what_tips_did_not_spend() {
    let f = Fixture::new(10, 2);
    let proposer = f.balance("proposer");
    let id = f.propose(f.proposal(AMOUNT, TIP));
    f.approve_all(id, [3, 7]);
    f.refused("anyone", ChorusError::StillOpen, move |c| {
        c.try_release(id).unwrap_err()
    });
    f.call("anyone", move |c| c.execute(id));
    f.next();

    let released: i128 = f.call("anyone", move |c| c.release(id)).assert_return_as();
    assert_eq!(released, 8 * TIP);
    f.next();
    assert_eq!(f.balance("proposer"), proposer - 2 * TIP);
    assert_eq!(f.escrow(id), 0);
    f.refused("anyone", ChorusError::NothingToRelease, move |c| {
        c.try_release(id).unwrap_err()
    });
}

// A motion that closes short of the quorum never pays, and its escrow goes back.
#[test]
fn a_motion_that_fails_returns_its_escrow() {
    let f = Fixture::new(5, 3);
    let proposer = f.balance("proposer");
    let mut proposal = f.proposal(AMOUNT, TIP);
    proposal.closes = f.now() + TimeSpan::from_secs(4);
    let id = f.propose(proposal);
    f.approve_all(id, [0, 1]);
    f.next();
    f.next();
    f.refused("anyone", ChorusError::NoQuorum, move |c| {
        c.try_execute(id).unwrap_err()
    });
    f.call("anyone", move |c| c.release(id));
    f.next();
    assert_eq!(f.balance("proposer"), proposer - 2 * TIP);
    assert_eq!(f.treasury(), TREASURY);
}

// A motion with no tip escrows nothing, and has nothing to release.
#[test]
fn a_motion_may_tip_nothing() {
    let f = Fixture::new(3, 1);
    let proposer = f.balance("proposer");
    let id = f.propose(f.proposal(AMOUNT, 0));
    assert_eq!(f.balance("proposer"), proposer);
    f.approve_all(id, [1]);
    assert_eq!(f.balance("relayer"), PURSE + TREASURY);
    f.call("anyone", move |c| c.execute(id));
    f.next();
    f.refused("anyone", ChorusError::NothingToRelease, move |c| {
        c.try_release(id).unwrap_err()
    });
}

/////////////////////// Storage /////////////////////////////////////////////////////////////////

#[test]
fn the_items_fit_their_sizes() {
    let motion = Motion {
        proposal: Proposal {
            to: addr("payee"),
            amount: i128::MAX,
            tip: i128::MAX,
            closes: TimePoint::new(u64::MAX),
            memo: sha256(b"memo"),
        },
        proposer: addr("proposer"),
        ring: MAX_MEMBERS,
        base: [0xff; 32],
        paid: true,
    };
    // What an item holds is the CXS encoding of its value.
    assert_eq!(cxs::encode(&motion).unwrap().len(), MOTION_BYTES as usize);
    let page = Page {
        keys: [[0xff; 32]; PAGE_KEYS as usize],
    };
    assert_eq!(cxs::encode(&page).unwrap().len(), PAGE_BYTES as usize);
    assert_eq!(cxs::encode(&true).unwrap().len(), TAG_BYTES as usize);
}

// With storage priced, each call pays for what it stores: the organizer for the roll's pages, the
// proposer for a motion, and whoever sends an approval for its tag. The chorus's native balance
// never falls.
#[test]
fn everyone_pays_for_what_they_store() {
    let f = Fixture::with(Storage::Priced, Code::Native, 40, 2, &[]);
    let fee = f.terms.item_fee;
    assert!(fee.base > 0 && fee.per_byte > 0);
    let float = f.native(&f.chorus);

    let organizer = f.native(&addr("organizer"));
    let keys: Vec<Point> = (40..60)
        .map(|i| Member::new(&format!("member-{i}")).key)
        .collect();
    f.call("organizer", move |c| c.enroll(keys));
    f.next();
    // 60 members fill a second page, and start no third.
    assert_eq!(organizer - f.native(&addr("organizer")), 0);
    let keys: Vec<Point> = (60..70)
        .map(|i| Member::new(&format!("member-{i}")).key)
        .collect();
    f.call("organizer", move |c| c.enroll(keys));
    f.next();
    assert_eq!(organizer - f.native(&addr("organizer")), fee.of(PAGE_BYTES));
    assert!(f.native(&f.chorus) >= float);

    let proposer = f.native(&addr("proposer"));
    let id = f.propose(f.proposal(AMOUNT, TIP));
    assert_eq!(
        proposer - f.native(&addr("proposer")),
        fee.of(MOTION_BYTES) + 2 * fee.of(0)
    );
    assert!(f.native(&f.chorus) >= float);

    let relayer = f.native(&addr("relayer"));
    f.approve_all(id, [5, 6]);
    assert_eq!(relayer - f.native(&addr("relayer")), 2 * fee.of(TAG_BYTES));
    assert!(f.native(&f.chorus) >= float);

    f.call("anyone", move |c| c.execute(id));
    f.next();
    f.call("anyone", move |c| c.release(id));
    f.next();
    assert!(f.native(&f.chorus) >= float);
}

/////////////////////// Starting ////////////////////////////////////////////////////////////////

#[test]
fn a_chorus_starts_once_on_terms_it_can_run() {
    let f = Fixture::new(2, 1);
    let terms = f.terms;
    f.refused("organizer", ChorusError::AlreadyInitialized, move |c| {
        c.try_initialize(terms).unwrap_err()
    });

    let env = TestEnvironment::no_cost();
    let code = register_mock_contract(&env);
    let hash = *code.as_hash();
    let breaks: Vec<fn(&mut Terms)> = vec![
        |t| t.organizer = ContractAddress::default(),
        |t| t.currency = Address::new(thruput_sdk::genesis_addresses::ADDRESS_NATIVE_TOKEN),
        |t| t.quorum = 0,
        |t| t.quorum = MAX_MEMBERS + 1,
        |t| t.item_fee.base = -1,
        |t| t.item_fee.per_byte = i128::MAX,
    ];
    for (i, broken) in breaks.into_iter().enumerate() {
        let mut terms = f.terms;
        broken(&mut terms);
        env.transact(|tx| {
            tx.call(&addr("organizer")).run(move || {
                let chorus = deploy_contract(&sha256(&i.to_be_bytes()), &hash);
                let thrown = ChorusClient::new(&chorus)
                    .try_initialize(terms)
                    .unwrap_err();
                assert_eq!(
                    thrown.try_as::<ChorusError>(),
                    Some(ChorusError::InvalidTerms)
                );
            })
        })
        .assert_success();
    }
}
