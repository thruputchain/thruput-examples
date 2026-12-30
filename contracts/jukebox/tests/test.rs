mod common;
use common::*;
use jukebox::JukeboxError;

fn jukebox_hash(env: &TestEnvironmentHandle) -> ContractHash<JukeboxClient> {
    ContractHash::of_mock(&env.register_mock(jukebox::Jukebox::__mock))
}

fn fixture() -> Test {
    Test::new(jukebox_hash)
}

// Ana plays one indie artist ten times; Ben plays a pop star a thousand. Each listener's fee goes
// to their own artist. Pooled, Ben's listening would take almost all of Ana's fee too.
#[test]
fn a_fee_follows_its_listener() {
    let t = fixture();
    let (ana, ben, indie, pop) = (who("ana"), who("ben"), who("indie"), who("pop"));
    t.fund(&[ana, ben], 1);
    t.subscribe(ana).assert_success();
    t.subscribe(ben).assert_success();
    t.at(0, 10);
    t.play(ana, indie, 10).assert_success();
    t.play(ben, pop, 1_000).assert_success();
    t.at(1, 0);
    t.settle(ana).assert_success();
    t.settle(ben).assert_success();
    t.at(1, 1);

    let (indie_tally, pop_tally) = (t.tally(0, indie), t.tally(0, pop));
    assert_eq!(indie_tally.paid, u128::from(FEE));
    assert_eq!(pop_tally.paid, u128::from(FEE));
    // 2,000 in fees over 1,010 plays.
    assert_eq!(indie_tally.pro_rata, 19);
    assert_eq!(pop_tally.pro_rata, 1_980);
    assert_eq!(t.earnings(indie), u128::from(FEE));
}

#[test]
fn a_click_farm_gets_back_only_its_own_fees() {
    click_farm(jukebox_hash);
}

// A fee of ten split over three artists played once each: the running total is rounded, so the
// parts are 3, 3 and 4, and add up to the fee.
#[test]
fn a_split_adds_up_to_the_fee() {
    let t = Test::with_fee(jukebox_hash, 10);
    let ana = who("ana");
    let artists = people("artist", 3);
    t.fund(&[ana], 1);
    t.subscribe(ana).assert_success();
    for (i, &artist) in artists.iter().enumerate() {
        t.at(0, 10 + i as u64);
        t.play(ana, artist, 1).assert_success();
    }
    t.at(1, 0);
    t.settle(ana).assert_success();
    t.at(1, 1);
    let paid: Vec<u128> = artists.iter().map(|&a| t.earnings(a)).collect();
    assert_eq!(paid, [3, 3, 4]);
}

// A listener who played nothing gets the fee back.
#[test]
fn silence_is_refunded() {
    let t = fixture();
    let ana = who("ana");
    t.fund(&[ana], 1);
    t.subscribe(ana).assert_success();
    t.at(0, 10);
    assert_eq!(t.balance(ana), 0);
    t.at(1, 0);
    t.settle(ana).assert_success();
    t.at(1, 1);
    assert_eq!(t.balance(ana), i128::from(FEE));
    assert_eq!(t.ledger(ana), None);
    assert_eq!(t.held(), 0);
}

// Renewing settles the last period first, so a listener who renews every month pays their
// artists with nobody cranking.
#[test]
fn renewing_settles_the_last_period() {
    let t = fixture();
    let (ana, folk, rock) = (who("ana"), who("folk"), who("rock"));
    t.fund(&[ana], 2);
    t.subscribe(ana).assert_success();
    t.at(0, 10);
    t.play(ana, folk, 2).assert_success();
    t.at(0, 11);
    t.play(ana, rock, 1).assert_success();
    t.at(1, 5);
    assert_eq!(t.call(ana, |_, c| c.subscribe()), 1);
    t.at(1, 6);
    assert_eq!(t.earnings(folk), 666);
    assert_eq!(t.earnings(rock), 334);
    let ledger = t.ledger(ana).unwrap();
    assert_eq!((ledger.period, ledger.total), (1, 0));
    assert!(ledger.artists.is_empty());
    assert_eq!(t.held(), i128::from(2 * FEE));
}

#[test]
fn a_crowd_pays_one_artist_in_one_block() {
    crowd(jukebox_hash, 64);
}

// Two plays by one listener in one block: the second is refused at commit. Were the ledger
// written without the lock, two identical plays would write identical ledgers, which merge, and
// count once there but twice in the totals.
#[test]
fn a_listeners_plays_go_one_a_block() {
    let t = fixture();
    let (ana, folk) = (who("ana"), who("folk"));
    t.fund(&[ana], 1);
    t.subscribe(ana).assert_success();
    t.at(0, 10);
    t.play(ana, folk, 1).assert_success();
    t.play(ana, folk, 1).assert_commit_failed();
    t.at(0, 11);
    assert_eq!(t.ledger(ana).unwrap().total, 1);
    assert_eq!(t.tally(0, folk).plays, 1);
}

// Two settlements of one ledger in one block: the second is refused at commit, and so is a renewal
// beside a settlement. Were the ledger deleted without the lock, both deletes would merge and both
// would credit its artists.
#[test]
fn a_ledger_is_settled_once() {
    let t = fixture();
    let (ana, folk) = (who("ana"), who("folk"));
    t.fund(&[ana], 2);
    t.subscribe(ana).assert_success();
    t.at(0, 10);
    t.play(ana, folk, 1).assert_success();
    t.at(1, 0);
    t.settle(ana).assert_success();
    t.settle(ana).assert_commit_failed();
    t.subscribe(ana).assert_commit_failed();
    t.at(1, 1);
    assert_eq!(t.earnings(folk), u128::from(FEE));
    assert_eq!(t.held(), i128::from(FEE));
}

// Two subscriptions by one listener in one block: the second is refused at commit, and in a later
// block of the same period, refused outright.
#[test]
fn a_period_is_paid_for_once() {
    let t = fixture();
    let ana = who("ana");
    t.fund(&[ana], 2);
    t.subscribe(ana).assert_success();
    t.subscribe(ana).assert_commit_failed();
    t.at(0, 10);
    t.tx(ana, |_, c| {
        assert_eq!(
            c.try_subscribe().unwrap_err().try_as(),
            Some(JukeboxError::AlreadySubscribed)
        );
    })
    .assert_success();
    assert_eq!(t.balance(ana), i128::from(FEE));
    assert_eq!(t.held(), i128::from(FEE));
}

// Two withdrawals by one artist in one block would take the same earnings twice: the runtime
// commits only one.
#[test]
fn earnings_are_withdrawn_once() {
    let t = fixture();
    let (ana, folk) = (who("ana"), who("folk"));
    t.fund(&[ana], 1);
    t.subscribe(ana).assert_success();
    t.at(0, 10);
    t.play(ana, folk, 1).assert_success();
    t.at(1, 0);
    t.settle(ana).assert_success();
    t.at(1, 1);
    t.withdraw(folk).assert_success();
    t.withdraw(folk).assert_commit_failed();
    t.at(1, 2);
    assert_eq!(t.balance(folk), i128::from(FEE));
    assert_eq!(t.earnings(folk), 0);
    assert_eq!(t.held(), 0);
    assert_eq!(t.call(folk, |_, c| c.withdraw()), 0);
}

// A ledger holds at most `MAX_ARTISTS` artists, which bounds what settling it costs; more plays of
// artists already in it are fine.
#[test]
fn a_listener_plays_at_most_max_artists_a_period() {
    let t = fixture();
    let ana = who("ana");
    let artists = people("artist", MAX_ARTISTS + 1);
    t.fund(&[ana], 1);
    t.subscribe(ana).assert_success();
    for (i, &artist) in artists[..MAX_ARTISTS as usize].iter().enumerate() {
        t.at(0, 10 + i as u64);
        t.play(ana, artist, 1).assert_success();
    }
    t.at(0, 100);
    // A full ledger is under the chain's 1 KiB limit on a stored value.
    let full = t.ledger(ana).unwrap();
    assert_eq!(xdr::cxs::encode(&full).unwrap().len(), 795);
    let extra = artists[MAX_ARTISTS as usize];
    t.tx(ana, move |_, c| {
        assert_eq!(
            c.try_play(extra, 1).unwrap_err().try_as(),
            Some(JukeboxError::TooManyArtists)
        );
    })
    .assert_success();
    t.play(ana, artists[0], 5).assert_success();
    t.at(1, 0);
    t.settle(ana).assert_success();
    t.at(1, 1);
    let paid: Vec<u128> = artists.iter().map(|&a| t.earnings(a)).collect();
    assert_eq!(paid.iter().sum::<u128>(), u128::from(FEE));
    // Six of 29 plays, and one of 29 each.
    assert_eq!(paid[0], 206);
    assert!(
        paid[1..MAX_ARTISTS as usize]
            .iter()
            .all(|&p| p == 34 || p == 35)
    );
    assert_eq!(paid[MAX_ARTISTS as usize], 0);
}

// A period holds at most `max_plays` plays a listener, whatever the count asked for.
#[test]
fn a_listener_plays_at_most_max_plays_a_period() {
    let t = fixture();
    let (ana, ben, folk) = (who("ana"), who("ben"), who("folk"));
    t.fund(&[ana, ben], 1);
    t.subscribe(ana).assert_success();
    t.subscribe(ben).assert_success();
    t.at(0, 10);
    t.play(ana, folk, MAX_PLAYS).assert_success();
    for count in [MAX_PLAYS + 1, u32::MAX] {
        t.tx(ben, move |_, c| {
            assert_eq!(
                c.try_play(folk, count).unwrap_err().try_as(),
                Some(JukeboxError::TooManyPlays)
            );
        })
        .assert_success();
    }
    t.at(0, 11);
    t.tx(ana, move |_, c| {
        assert_eq!(
            c.try_play(folk, 1).unwrap_err().try_as(),
            Some(JukeboxError::TooManyPlays)
        );
        assert_eq!(
            c.try_play(folk, 0).unwrap_err().try_as(),
            Some(JukeboxError::ZeroPlays)
        );
    })
    .assert_success();
}

// Plays count only in a period the listener has paid for.
#[test]
fn plays_need_this_periods_fee() {
    let t = fixture();
    let (ana, folk) = (who("ana"), who("folk"));
    t.fund(&[ana], 1);
    let not_subscribed = move |_: Setup, c: JukeboxClient| {
        assert_eq!(
            c.try_play(folk, 1).unwrap_err().try_as(),
            Some(JukeboxError::NotSubscribed)
        );
    };
    t.tx(ana, not_subscribed).assert_success();
    t.subscribe(ana).assert_success();
    t.at(0, 10);
    t.play(ana, folk, 1).assert_success();
    t.at(1, 0);
    t.tx(ana, not_subscribed).assert_success();
}

// A ledger is settled once its period is over, by anyone.
#[test]
fn a_ledger_settles_once_its_period_is_over() {
    let t = fixture();
    let (ana, folk) = (who("ana"), who("folk"));
    t.fund(&[ana], 1);
    t.tx(who("settler"), move |_, c| {
        assert_eq!(
            c.try_settle(ana).unwrap_err().try_as(),
            Some(JukeboxError::NothingToSettle)
        );
    })
    .assert_success();
    t.subscribe(ana).assert_success();
    t.at(0, 10);
    t.play(ana, folk, 1).assert_success();
    t.at(0, PERIOD.as_secs() - 1);
    t.tx(who("settler"), move |_, c| {
        assert_eq!(
            c.try_settle(ana).unwrap_err().try_as(),
            Some(JukeboxError::PeriodNotOver)
        );
    })
    .assert_success();
    t.at(1, 0);
    t.settle(ana).assert_success();
}

// A jukebox starts once, with a fee, a period and a play limit, and takes nothing before its
// first period.
#[test]
fn a_jukebox_starts_once_with_sensible_terms() {
    let t = fixture();
    let config = t.call(who("viewer"), |_, c| c.config());
    t.tx(who("admin"), move |_, c| {
        assert_eq!(
            c.try_initialize(config).unwrap_err().try_as(),
            Some(JukeboxError::AlreadyInitialized)
        );
    })
    .assert_success();

    // A second jukebox, not yet initialized, and then initialized to open a period from now.
    let code = jukebox_hash(&t.env);
    let late = t.call(who("admin"), move |_, _| {
        code.deploy(&DeployNonce::new([3; 32].into()))
    });
    t.at(0, 2);
    t.tx(who("ana"), move |_, _| {
        assert_eq!(
            late.client().try_subscribe().unwrap_err().try_as(),
            Some(JukeboxError::NotInitialized)
        );
        for bad in [
            Config { fee: 0, ..config },
            Config {
                period: TimeSpan::ZERO,
                ..config
            },
            Config {
                max_plays: 0,
                ..config
            },
        ] {
            assert_eq!(
                late.client().try_initialize(bad).unwrap_err().try_as(),
                Some(JukeboxError::InvalidConfig)
            );
        }
        late.client().initialize(Config {
            origin: time(1, 0),
            ..config
        });
    })
    .assert_success();
    t.at(0, 3);
    t.tx(who("ana"), move |_, _| {
        assert_eq!(
            late.client().try_subscribe().unwrap_err().try_as(),
            Some(JukeboxError::NotOpen)
        );
    })
    .assert_success();
}

// Random listeners subscribe, play, renew, settle and withdraw over six periods. After every
// block, the jukebox holds exactly what it owes: every artist's earnings, and a fee for every
// ledger not yet settled.
#[test]
fn the_jukebox_holds_what_it_owes() {
    let t = fixture();
    let listeners = people("listener", 6);
    let artists = people("artist", 5);
    t.fund(&listeners, 6);
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % n as u64).unwrap()
    };
    for period in 0..6 {
        for step in 0..8 {
            t.at(period, 100 + step);
            for &listener in &listeners {
                let _ = match next(5) {
                    0 => t.subscribe(listener),
                    1 | 2 => {
                        let count = u32::try_from(1 + next(500)).unwrap();
                        t.play(listener, artists[next(artists.len())], count)
                    }
                    3 => t.settle(listener),
                    _ => t.withdraw(artists[next(artists.len())]),
                };
            }
            // A new block at the same time, so the reads below see what committed.
            t.at(period, 100 + step);
            let owed: u128 = artists.iter().map(|&a| t.earnings(a)).sum::<u128>()
                + listeners.iter().filter(|&&l| t.ledger(l).is_some()).count() as u128
                    * u128::from(FEE);
            assert_eq!(t.held(), i128::try_from(owed).unwrap());
        }
    }
}
