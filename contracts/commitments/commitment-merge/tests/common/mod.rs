mod prover;

use commitment_merge::{CommitmentMergeClient, MergeError, Proof};
use curve25519_dalek::scalar::Scalar;
use prover::prove;
use thruput_sdk::*;
use thruput_trace::transaction_trace::SyscallTraceBody;

pub fn exercise(rv32: bool) {
    let network = NetworkHash::new(SHA256Hash::new([31; 32]));
    let env = TestEnvironment::builder()
        .with_network_hash(network)
        .no_cost()
        .build();
    let code: ContractHash<CommitmentMergeClient> = if rv32 {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
        ContractHash::new(env.setup_create_contract(&load_rv32_contract(
            root.join(target).join("thruput/commitment_merge.rv32a"),
        )))
    } else {
        ContractHash::of_mock(&commitment_merge::register_mock_contract(&env))
    };
    let owner = ContractAddress::named("owner");
    let deploy = |nonce| {
        env.transact(|tx| {
            tx.call(&owner).run(|| {
                let addr = code.deploy(&DeployNonce::new(nonce));
                addr.client().initialize();
                *addr.address()
            })
        })
        .assert_return_as::<ContractAddress>()
    };
    let direct_addr = deploy(sha256_static!("direct"));
    let addr = deploy(sha256_static!("merge"));
    env.advance_block();
    let (output, proof) = prove(3 + 4, network, addr, owner);
    let client = CommitmentMergeClient::new(&addr);
    let other = ContractAddress::named("other");
    let direct = CommitmentMergeClient::new(&direct_addr);
    let expected = prover::commitment(3 + 4, Scalar::from(11u64 + 17));
    env.transact(|tx| {
        tx.call(&other).run(|| {
            assert_eq!(
                direct.try_merge_direct().unwrap_err().try_as(),
                Some(MergeError::WrongOwner)
            );
        })
    })
    .assert_success();
    let direct_call = env.transact(|tx| {
        tx.call(&owner).run(|| {
            let before = stats::gas_remaining();
            direct.merge_direct();
            before - stats::gas_remaining()
        })
    });
    direct_call.assert_success();
    // A valid proof for this same deployment competes for the same pair.
    let (alternative, valid) = prove(7, network, direct_addr, owner);
    env.transact(|tx| {
        tx.call(&owner)
            .run(|| direct.merge(alternative, valid.clone()))
    })
    .assert_commit_failed_nondeterministically();

    let invalid_cases = [
        prove(8, network, addr, owner),
        prove(7, NetworkHash::new(SHA256Hash::default()), addr, owner),
        prove(7, network, other, owner),
        prove(7, network, addr, other),
        (
            output,
            Proof {
                nonce_point: SHA256Hash::new([0xff; 32]),
                ..proof.clone()
            },
        ),
        (
            output,
            Proof {
                response: SHA256Hash::new([0xff; 32]),
                ..proof.clone()
            },
        ),
        (
            output,
            Proof {
                response: SHA256Hash::new(
                    (Scalar::from_bytes_mod_order(proof.response.into_inner()) + Scalar::ONE)
                        .to_bytes(),
                ),
                ..proof.clone()
            },
        ),
    ];
    env.transact(|tx| {
        tx.call(&other).run(|| {
            assert_eq!(
                client
                    .try_merge(output, proof.clone())
                    .unwrap_err()
                    .try_as(),
                Some(MergeError::WrongOwner)
            );
        })
    })
    .assert_success();
    env.transact(|tx| {
        tx.call(&owner).run(|| {
            for (candidate, invalid) in &invalid_cases {
                assert_eq!(
                    client
                        .try_merge(*candidate, invalid.clone())
                        .unwrap_err()
                        .try_as(),
                    Some(MergeError::InvalidProof)
                );
            }
            assert_eq!(
                client
                    .try_merge(invalid_cases[0].0, proof.clone())
                    .unwrap_err()
                    .try_as(),
                Some(MergeError::InvalidProof)
            );
            assert_eq!(client.output(), SHA256Hash::default());
        })
    })
    .assert_success();
    let merge = env.transact(|tx| {
        tx.call(&owner).run(|| {
            let before = stats::gas_remaining();
            client.merge(output, proof.clone());
            before - stats::gas_remaining()
        })
    });
    merge.assert_success();
    let gas: u64 = merge.assert_return_as();
    if rv32 {
        let direct_gas: u64 = direct_call.assert_return_as();
        for (call, terms, point) in [
            (&direct_call, 2, expected.into_inner()),
            (&merge, 5, [0; 32]),
        ] {
            let root = call.frame().trace().unwrap();
            let child = root
                .system_calls
                .iter()
                .find_map(|call| match &call.body {
                    SyscallTraceBody::kInvoke { invoke } => {
                        invoke.outputs.as_ref()?.child_trace.as_ref()
                    }
                    _ => None,
                })
                .unwrap();
            let mut calls = child
                .system_calls
                .iter()
                .filter_map(|call| match &call.body {
                    SyscallTraceBody::kRistretto255Msm { ristretto255_msm } => {
                        Some(ristretto255_msm)
                    }
                    _ => None,
                });
            let msm = calls.next().expect("merge must use host MSM");
            assert_eq!(msm.inputs.terms.len(), terms * 64);
            assert_eq!(msm.outputs.as_ref().unwrap().point.into_inner(), point);
            assert!(calls.next().is_none());
        }
        println!("RV32 direct merge: {direct_gas} gas, one two-term MSM");
        println!("RV32 merge with proof: {gas} gas, one five-term MSM");
    }
    // Both calls read the unspent snapshot. Only one exclusive write can commit.
    env.transact(|tx| tx.call(&owner).run(|| client.merge(output, proof.clone())))
        .assert_commit_failed_nondeterministically();
    env.advance_block();
    env.transact(|tx| {
        tx.call(&owner).run(|| {
            assert_eq!(direct.output(), expected);
            assert_eq!(
                direct
                    .try_merge(alternative, valid.clone())
                    .unwrap_err()
                    .try_as(),
                Some(MergeError::AlreadySpent)
            );
            assert_eq!(
                client.try_merge_direct().unwrap_err().try_as(),
                Some(MergeError::AlreadySpent)
            );
            assert_eq!(client.output(), output);
            assert_eq!(
                client
                    .try_merge(output, proof.clone())
                    .unwrap_err()
                    .try_as(),
                Some(MergeError::AlreadySpent)
            );
        })
    })
    .assert_success();
}
