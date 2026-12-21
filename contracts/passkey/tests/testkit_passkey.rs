//! The account on a live `hog-devnode`: the chain's own check of the session key, and the
//! account's methods reached through their encoded entrypoints.
//!
//! An `admin` agent deploys the account, takes a passkey, funds it, and relays a passkey operation
//! that opens a session. Then the session key signs transactions of its own, invoking the
//! account's `pay` with encoded calldata, as a client would: one within the limit lands, one past
//! what remains is refused by the account, and one signed by another key is refused by the chain.
//!
//! `#[ignore]`d because it needs a devnode binary and the built artifact. [`live.sh`](../live.sh)
//! builds it and runs this:
//!
//! ```text
//! bash contracts/passkey/live.sh
//! ```

mod common;

use common::*;
use ed25519_dalek::{Signer as _, SigningKey};
use passkey::{Action, PasskeyAccountRemote, Request, SessionTerms};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use thruput_domain_separator::transaction_signature_preimage;
use thruput_json_rpc_client::DecodedResponse;
use thruput_json_rpc_types::{
    requests::EmptyRequest, responses::ReceiptExecution as ExecutionResult,
};
use thruput_sdk::{Address, Ed25519PublicKey, Ed25519Signature, Signature, TimePoint, TimeSpan};
use thruput_signing::{
    BuildCallTransaction, build_call_transaction, encode_signed_transaction_xdr,
};
use thruput_testkit::xdr::auth_claim::{AuthClaim, AuthClaim_source_address_claim};
use thruput_testkit::xdr::transaction::{DecoratedSignature, SignedTransaction};
use thruput_testkit::xdr::types::{ContractAddress, NetworkHash};
use thruput_testkit::{
    Agent, AgentContext, Caller, DeployOptions, LocalNetworkConfig, NetworkConfig, Scenario,
    entrypoint_id, xdrs,
};

type ERC20Remote = thruput_erc20_if::ERC20Remote<Caller>;

/// The account's interface name, from which `session_tx` derives the selector of `pay`.
const ACCOUNT_INTERFACE: &str = "PasskeyAccount";

/// The account's interface version: its crate's.
const ACCOUNT_VERSION: &str = env!("CARGO_PKG_VERSION");

const SESSION_SEED: [u8; 32] = [0x51; 32];
const STRANGER_SEED: [u8; 32] = [0x52; 32];

/// What the account starts with: deployment storage, its own writes, the tip, and the fees of the
/// session key's transactions.
const STARTING_BALANCE: i128 = 50_000_000_000;

/// What the deployment sends the new account, for its own storage.
const DEPLOY_FUNDING: u128 = 1_000_000_000;

/// What the session may pay, in native tokens.
const LIMIT: i128 = 1_000;

/// The gas each of the session key's transactions may use.
const GAS_LIMIT: u64 = 10_000_000;

/// How many blocks past the tip an operation or a transaction stays valid.
const HORIZON: i64 = 1_000;

/// What the shop holds before the session pays it.
const SHOP_FUNDS: i128 = 1_000_000_000;

/// What the node gives the agent's account at the start.
const INITIAL_ACCOUNT_TOKENS: u64 = 1_000_000_000_000;

fn native_token(ctx: &AgentContext) -> ERC20Remote {
    let mut bytes = [0u8; 32];
    bytes[31] = 1;
    ERC20Remote::new(ctx.caller().clone(), &ContractAddress::from(bytes))
}

async fn network_hash(ctx: &AgentContext) -> NetworkHash {
    let client = ctx
        .network()
        .client()
        .expect("a local network has an RPC client");
    let DecodedResponse::Known(info) = client
        .get_network_info(EmptyRequest {})
        .await
        .expect("getNetworkInfo answers")
    else {
        panic!("unsupported network identity")
    };
    NetworkHash::new(info.network_hash.0)
}

async fn height(ctx: &AgentContext) -> i64 {
    let tip = ctx.network().chain_tip().await.expect("chain tip");
    tip.block_height.as_blocks()
}

/// A transaction invoking `pay(to, amount)` on `account`, signed by `seed` as the key in the
/// session slot.
async fn session_tx(
    ctx: &AgentContext,
    network: &NetworkHash,
    account: ContractAddress,
    to: ContractAddress,
    amount: i128,
    seed: &[u8; 32],
    nonce: u64,
) -> String {
    let tx = build_call_transaction(BuildCallTransaction {
        invoked_address: account,
        entrypoint: entrypoint_id(ACCOUNT_INTERFACE, ACCOUNT_VERSION, "pay"),
        calldata: xdrs::cxs::encode(&(to, amount)).expect("encode args"),
        gas_limit: GAS_LIMIT,
        block_expiry_height: height(ctx).await + HORIZON,
        nonce,
        auth_claim: AuthClaim::kSourceAddressAuthData {
            source_address_claim: AuthClaim_source_address_claim {
                allowed_keys: 1 << passkey::SESSION_SLOT,
                required_weight: passkey::SESSION_WEIGHT,
            },
        },
    });
    let preimage = transaction_signature_preimage(network, &tx).expect("preimage");
    let key = SigningKey::from_bytes(seed);
    let signature = DecoratedSignature {
        public_key_id: passkey::SESSION_SLOT,
        signature: Signature::Ed25519 {
            ed25519: Ed25519Signature::from(key.sign(&preimage).to_bytes()),
        },
    };
    let stx = SignedTransaction {
        tx,
        signatures: vec![signature].try_into().expect("fits"),
        pubkey_claim_key: None,
    };
    format!(
        "0x{}",
        hex::encode(encode_signed_transaction_xdr(&stx).expect("encode"))
    )
}

/// What became of a transaction.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// The chain did not admit it: its signatures did not reach the weight.
    Refused,
    /// It was admitted, and the account refused it.
    Reverted,
    /// It was admitted, and returned.
    Returned,
}

async fn submit(ctx: &AgentContext, tx_hex: String) -> Outcome {
    let Ok(hash) = ctx.network().submit_raw(tx_hex).await else {
        return Outcome::Refused;
    };
    let receipt = ctx.network().await_receipt(hash).await.expect("receipt");
    match receipt.execution {
        ExecutionResult::Return { .. } => Outcome::Returned,
        _ => Outcome::Reverted,
    }
}

fn admin() -> Agent {
    Agent::new("admin", |mut ctx| async move {
        let native = native_token(&ctx);
        let deployed = ctx
            .deploy_artifact("passkey", DeployOptions::funded(DEPLOY_FUNDING))
            .await?
            .address;
        let account = PasskeyAccountRemote::new(ctx.caller().clone(), &deployed);
        let passkey = Signer::new(b"a passkey on a live node");
        account
            .initialize(passkey.public_key(), RP_ID.as_bytes(), ORIGIN.as_bytes())
            .await?;
        native.transfer(&deployed, STARTING_BALANCE).await?;
        let network = network_hash(&ctx).await;

        // The passkey opens a session, and this agent relays it.
        let session_key = SigningKey::from_bytes(&SESSION_SEED);
        let now = TimePoint::from_unix_nanos(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos() as u64,
        );
        let request = Request {
            relayer: ctx.caller().address(),
            tip: 0,
            action: Action::OpenSession(SessionTerms {
                key: Ed25519PublicKey::from(session_key.verifying_key().to_bytes()),
                token: Address::new(native.address()),
                limit: LIMIT,
                expires: now + TimeSpan::from_hours(1),
            }),
        };
        let op = operation(&request, height(&ctx).await + HORIZON, 1);
        let assertion = Browser::default().assert(&passkey, &challenge_on(network, deployed, &op));
        account
            .execute(
                copy(&op),
                &assertion.authenticator_data,
                &assertion.client_data_json,
                assertion.signature,
            )
            .await?;
        assert_eq!(account.session().await?.unwrap().remaining, LIMIT);

        // A shop that already holds native tokens. (A new holder pays for its balance out of the
        // first amount it receives, which a payment of 300 would not cover.)
        let shop = ContractAddress::from([0x77; 32]);
        native.transfer(&shop, SHOP_FUNDS).await?;
        let before = native.get_balance_of(&shop).await?;

        // The session key pays, in a transaction the chain admits on its signature alone.
        let tx = session_tx(&ctx, &network, deployed, shop, 300, &SESSION_SEED, 1).await;
        assert_eq!(submit(&ctx, tx).await, Outcome::Returned);
        assert_eq!(native.get_balance_of(&shop).await?, before + 300);
        assert_eq!(account.session().await?.unwrap().remaining, LIMIT - 300);

        // Past what remains, the chain admits the transaction, and the account refuses it.
        let tx = session_tx(&ctx, &network, deployed, shop, LIMIT, &SESSION_SEED, 2).await;
        assert_eq!(submit(&ctx, tx).await, Outcome::Reverted);

        // Another key, signing for the session slot: the chain refuses it.
        let tx = session_tx(&ctx, &network, deployed, shop, 1, &STRANGER_SEED, 3).await;
        assert_eq!(submit(&ctx, tx).await, Outcome::Refused);

        assert_eq!(native.get_balance_of(&shop).await?, before + 300);
        assert_eq!(account.session().await?.unwrap().remaining, LIMIT - 300);
        println!("admin: a session opened by a passkey paid 300 through the chain's own check");
        Ok(())
    })
}

#[tokio::test]
#[ignore = "needs THRUPUT_DEVNODE_BINARY and a built passkey artifact in THRUPUT_TESTKIT_ARTIFACT_ROOT"]
async fn a_session_key_pays_on_a_live_node() {
    let Ok(root) = std::env::var("THRUPUT_TESTKIT_ARTIFACT_ROOT") else {
        eprintln!("skipping: set THRUPUT_TESTKIT_ARTIFACT_ROOT (see module docs)");
        return;
    };

    let mut config = LocalNetworkConfig::default();
    config.initial_account_tokens = INITIAL_ACCOUNT_TOKENS;
    if let Ok(bin) = std::env::var("THRUPUT_DEVNODE_BINARY") {
        config.hog_devnode_binary = Some(bin.into());
    }

    let scenario = Scenario::builder("passkey-live")
        .network(NetworkConfig::local(config))
        .artifact("passkey", PathBuf::from(&root).join("passkey.rv32a"))
        .build()
        .await
        .expect("local node starts");

    scenario
        .run_agents([admin()])
        .await
        .expect("agent runs to completion");
    scenario.stop().await.expect("clean teardown");
}
