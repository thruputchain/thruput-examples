mod wallet;

use payment_change::{PaymentError, Point, START, WalletClient};
use prover_dalek::scalar::Scalar;
use thruput_sdk::*;
use wallet::{Opening, Prepared, Prover};

// Use the payment ID from the confirmed call. Recompute it from the private
// opening before looking up the owner's live note in this contract.
fn invoice_matches(
    client: &WalletClient,
    payment_id: &Point,
    invoice: u64,
    opening: &Opening,
    recipient: ContractAddress,
) -> bool {
    opening.amount == invoice
        && opening.commitment() == *payment_id
        && client
            .note(payment_id)
            .is_some_and(|n| !n.spent && n.owner == recipient)
}

pub fn exercise(rv32: bool) {
    let network = NetworkHash::new(SHA256Hash::new([31; 32]));
    let env = TestEnvironment::builder()
        .with_network_hash(network)
        .no_cost()
        .build();
    let code: ContractHash<WalletClient> = if rv32 {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
        ContractHash::new(env.setup_create_contract(&load_rv32_contract(
            root.join(target).join("thruput/payment_change.rv32a"),
        )))
    } else {
        ContractHash::of_mock(&payment_change::register_mock_contract(&env))
    };
    let shop = ContractAddress::named("shop");
    let supplier = ContractAddress::named("supplier");
    let courier = ContractAddress::named("courier");
    let deploy = env.transact(|tx| {
        tx.call(&shop).run(|| {
            let addr = code.deploy(&DeployNonce::new(sha256_static!("payment-change")));
            addr.client().initialize();
            *addr.address()
        })
    });
    let address: ContractAddress = deploy.assert_return_as();
    env.advance_block();
    let client = WalletClient::new(&address);
    let wallet = Prover {
        network,
        contract: address,
    };
    let seed = Opening {
        amount: 7,
        blind: 28u64.into(),
    };
    assert_eq!(seed.commitment(), START);
    let mut good = wallet.prepare(&seed, shop, supplier, 5);
    let reject = |sender, candidate: &Prepared, expected| {
        env.transact(|tx| {
            tx.call(&sender).run(|| {
                let err = client
                    .try_pay(
                        &candidate.public,
                        &candidate.balance,
                        &candidate.proofs[0],
                        &candidate.proofs[1],
                    )
                    .unwrap_err();
                assert_eq!(err.try_as::<PaymentError>(), Some(expected));
            })
        })
        .assert_success();
    };
    reject(supplier, &good, PaymentError::WrongOwner);
    good.public.recipient = courier;
    reject(shop, &good, PaymentError::InvalidRange);
    good.public.recipient = supplier;
    let inflated = wallet.with_values(&seed, shop, supplier, [6, 2], [6u64.into(), 2u64.into()]);
    reject(shop, &inflated, PaymentError::NotConserved);
    let negative = wallet.with_values(&seed, shop, supplier, [8, 1], [8u64.into(), -Scalar::ONE]);
    reject(shop, &negative, PaymentError::InvalidRange);

    let mut altered = wallet.prepare(&seed, shop, supplier, 5);
    let response: [u8; 32] = altered.proofs[1][640..].try_into().unwrap();
    altered.proofs[1][640..]
        .copy_from_slice(&(Scalar::from_bytes_mod_order(response) + Scalar::ONE).to_bytes());
    reject(shop, &altered, PaymentError::InvalidRange);

    let call = env.transact(|tx| {
        tx.call(&shop).run(|| {
            let before = stats::gas_remaining();
            client.pay(
                &good.public,
                &good.balance,
                &good.proofs[0],
                &good.proofs[1],
            );
            before - stats::gas_remaining()
        })
    });
    call.assert_success();
    if rv32 {
        let gas: u64 = call.assert_return_as();
        println!(
            "Payment with change: {gas} gas, {} stack bytes",
            call.rv32_stack_usage().unwrap().bytes_used().unwrap()
        );
    }
    env.transact(|tx| {
        tx.call(&shop).run(|| {
            client.pay(
                &good.public,
                &good.balance,
                &good.proofs[0],
                &good.proofs[1],
            )
        })
    })
    .assert_commit_failed_nondeterministically();
    env.advance_block();
    reject(shop, &good, PaymentError::Spent);
    env.transact(|tx| {
        tx.call(&supplier).run(|| {
            let opening = &good.supplier_opening;
            assert!(invoice_matches(
                &client,
                &good.public.payment,
                5,
                opening,
                supplier
            ));
            assert!(!invoice_matches(
                &client,
                &good.public.payment,
                6,
                opening,
                supplier
            ));
            assert!(!invoice_matches(
                &client,
                &good.public.change,
                5,
                opening,
                supplier
            ));
        })
    })
    .assert_success();
    env.transact(|tx| {
        tx.call(&shop).run(|| {
            assert!(invoice_matches(
                &client,
                &good.public.change,
                2,
                &good.change_opening,
                shop
            ));
            assert!(client.note(&START).unwrap().spent);
        })
    })
    .assert_success();
    // Each owner can now spend its own note, including in the same block.
    let next = wallet.prepare(&good.supplier_opening, supplier, courier, 3);
    let change = wallet.prepare(&good.change_opening, shop, courier, 1);
    reject(shop, &next, PaymentError::WrongOwner);
    reject(supplier, &change, PaymentError::WrongOwner);
    for (owner, spend) in [(supplier, next), (shop, change)] {
        env.transact(|tx| {
            tx.call(&owner).run(|| {
                client.pay(
                    &spend.public,
                    &spend.balance,
                    &spend.proofs[0],
                    &spend.proofs[1],
                )
            })
        })
        .assert_success();
    }
}
