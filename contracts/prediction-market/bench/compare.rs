//! Replay both contracts in the native executor with the same funded traders.
#[path = "../batch/tests/common/fixture.rs"]
mod fixture;
use fixture::*;
use prediction_market_batch::{Clearing, Settlement};
use prediction_market_orderbook as book;

fn register_market(env: &TestEnvironmentHandle) -> ContractHash<BatchMarketClient> {
    ContractHash::of_mock(&prediction_market_batch::register_mock_contract(env))
}

fn bid(i: u8, side: book::Side, price: u32) -> book::Bid {
    book::Bid {
        maker: ContractAddress::new([i; 32]),
        side,
        price,
    }
}

#[test]
#[ignore = "run via bench/run.sh"]
fn compare() {
    let mut buyers = vec![bid(10, book::Side::Yes, 62)];
    buyers.extend((11..=75).map(|i| bid(i, book::Side::No, 38)));
    for scale in [1, 10_000] {
        replay(&buyers, scale, Some(64));
    }
    let mut seed = 274_u32;
    let orders: Vec<_> = (10..210)
        .map(|i| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let side = if i % 2 == 0 {
                book::Side::Yes
            } else {
                book::Side::No
            };
            bid(i, side, 25 + (seed >> 16) % 51)
        })
        .collect();
    replay(&orders, 10_000, None);
}

fn replay(bids: &[book::Bid], unit: i128, capacity: Option<i128>) {
    let users: Vec<_> = bids.iter().map(|b| b.maker).collect();
    let t = Test::new(&users);
    let hash = ContractHash::<book::PredictionMarketClient>::of_mock(
        &book::register_mock_contract(&t.env),
    );
    let nonce = DeployNonce::new([3; 32].into());
    let address = t
        .tx(ADMIN, |_, _| *hash.deploy_address(&nonce))
        .assert_return_as::<ContractAddress>();
    t.env.setup_grant_storage_tokens(&address, 1_000_000_000);
    let token = t.token;
    let deployed = t.tx(ADMIN, |m, _| {
        let cfg = m.config();
        let market = hash.deploy(&nonce);
        market.client().initialize(book::Config {
            question: cfg.question,
            collateral: token,
            resolver: ADMIN,
            close: cfg.close,
            deadline: cfg.deadline,
        });
        market
    });
    deployed.assert_success();
    let book: Address<book::PredictionMarketClient> = deployed.assert_return_as();
    for &user in &users {
        t.tx(user, |_, token| token.adjust_allowance(&book, INITIAL))
            .assert_success();
    }
    t.env.advance_block();

    let mut escrow = 0;
    let mut ids = Vec::new();
    for (i, &b) in bids.iter().enumerate() {
        let q = if i == 0 {
            capacity.unwrap_or(1) * unit
        } else {
            unit
        };
        escrow += q * i128::from(b.price);
        let side = match b.side {
            book::Side::Yes => Yes,
            book::Side::No => No,
        };
        ids.push(t.submit(b.maker, side, b.price, q));
        if capacity.is_none() || i == 0 {
            t.tx(b.maker, |_, _| book.client().post(b.side, b.price, q))
                .assert_success();
        }
    }
    t.env.advance_block();
    let mut holders = Vec::new();
    let mut prices = Vec::new();
    let yes_price = |tx: TransactResult| {
        tx.assert_success();
        let trades = tx.filter_events::<book::Trade>(&book);
        assert_eq!(trades.len(), 1);
        let trade = trades[0].payload();
        assert_eq!(trade.side, book::Side::Yes);
        trade.price
    };
    let n = bids.len();
    let (exclusions, book_txs, book_peak) = if let Some(cap) = capacity {
        holders.push(users[0]);
        for (i, &user) in users[1..].iter().enumerate() {
            let tx = t.tx(user, |_, _| book.client().buy(bids[0], unit));
            if (i as i128) < cap {
                prices.push(yes_price(tx));
                holders.push(user);
            } else {
                tx.assert_commit_failed_nondeterministically();
            }
        }
        (n - holders.len(), n, cap * unit * i128::from(book::PAR))
    } else {
        // Highest YES takes the lowest compatible NO. Save higher NO limits for weaker bids.
        let (mut yes, mut no): (Vec<&book::Bid>, Vec<&book::Bid>) =
            bids.iter().partition(|b| b.side == book::Side::Yes);
        yes.sort_by_key(|b| std::cmp::Reverse(b.price));
        no.sort_by_key(|b| b.price);
        for y in yes {
            if let Some(i) = no.iter().position(|b| y.price + b.price >= book::PAR) {
                let b = no.remove(i);
                let tx = t.tx(ADMIN, |_, _| book.client().cross(*y, *b, unit));
                prices.push(yes_price(tx));
                holders.extend([y.maker, b.maker]);
            } else {
                t.tx(y.maker, |_, _| book.client().cancel(y.side, y.price, unit))
                    .assert_success();
            }
        }
        for b in no {
            t.tx(b.maker, |_, _| book.client().cancel(b.side, b.price, unit))
                .assert_success();
        }
        (0, 2 * n - prices.len(), escrow)
    };
    t.env.advance_block();
    let market = t.market;
    let book_pairs = prices.len() as i128 * unit;
    let book_collateral = i128::from(book::PAR) * book_pairs;
    t.tx(ADMIN, |_, token| {
        assert_eq!(token.get_balance_of(&market), escrow);
        assert_eq!(token.get_balance_of(&book), book_collateral);
    })
    .assert_success();
    let clear = t.tx(ADMIN, |m, _| m.clear(0));
    clear.assert_success();
    let c: Clearing = clear.assert_return_as();
    t.env.advance_block();
    let mut refunds = 0;
    let mut filled = Vec::new();
    for (&owner, id) in users.iter().zip(ids) {
        let tx = t.tx(ADMIN, |m, _| m.settle(&id));
        tx.assert_success();
        let s: Settlement = tx.assert_return_as();
        refunds += s.refund;
        if s.win > 0 {
            filled.push(owner);
        }
    }
    t.close();
    t.tx(ADMIN, |m, token| {
        assert_eq!(token.get_balance_of(&market), escrow - refunds);
        m.resolve(Outcome::No);
        book.client().resolve(book::Outcome::No);
    })
    .assert_success();
    t.env.advance_block();
    for &u in &holders {
        t.tx(u, |_, _| book.client().redeem()).assert_success();
    }
    for &u in &filled {
        t.tx(u, |m, _| m.redeem()).assert_success();
    }
    t.env.advance_block();
    let balance = t.tx(ADMIN, |_, token| {
        assert_eq!(token.get_balance_of(&book), 0);
        token.get_balance_of(&market)
    });
    balance.assert_success();
    let remainder = balance.assert_return_as::<i128>();
    assert!(remainder < n as i128);
    println!("orders={n} unit={unit}");
    println!(
        "book committed={} excluded={exclusions} fills={} pairs={book_pairs} prices={}..{} peak={book_peak} refunds={} txs={book_txs}",
        n - exclusions,
        holders.len(),
        prices.iter().min().unwrap(),
        prices.iter().max().unwrap(),
        book_peak - book_collateral
    );
    println!(
        "batch committed={n} fills={} pairs={} price={} peak={escrow} refunds={refunds} txs={} remainder={remainder}",
        filled.len(),
        c.pairs,
        c.yes_price.unwrap(),
        2 * n + 1
    );
}
