//! Measure a full histogram and one marginal settlement on a local node.
use prediction_market_batch::{
    BatchMarketRemote, Clearing, Config, OrderId, PAR, Settlement, Side,
};
use std::path::PathBuf;
use thruput_testkit::rpc_types::responses::{ReceiptExecution, TransactionReceipt};
use thruput_testkit::xdr::types::ContractAddress;
use thruput_testkit::xdrs::{self, ReadXDR};
use thruput_testkit::{
    Agent, AgentContext, BlockDriverConfig, Caller, ContractCall, DeployOptions,
    LocalNetworkConfig, NetworkConfig, Result, Scenario,
};

async fn deploy(ctx: &mut AgentContext, name: &str) -> Result<ContractAddress> {
    let tx = ctx
        .submit_deploy_artifact(name, DeployOptions::funded(100_000_000))
        .await?;
    tx.await_pending().await?;
    ctx.network().produce_block().await?;
    Ok(tx.await_receipt().await?.address)
}

async fn call<R>(ctx: &AgentContext, call: ContractCall<R>) -> Result<TransactionReceipt> {
    let tx = call.submit().await?;
    tx.await_pending().await?;
    ctx.network().produce_block().await?;
    let receipt = tx.await_receipt().await?;
    assert!(
        matches!(receipt.execution, ReceiptExecution::Return { .. }),
        "{:?}",
        receipt.execution
    );
    Ok(receipt)
}

fn returned<R: for<'a> ReadXDR<'a>>(receipt: &TransactionReceipt) -> R {
    let ReceiptExecution::Return { return_data } = &receipt.execution else {
        panic!("{:?}", receipt.execution)
    };
    let outputs: Vec<Vec<u8>> = xdrs::cxs::decode(&return_data.0).unwrap();
    xdrs::cxs::decode(&outputs[0]).unwrap()
}

async fn measure(mut ctx: AgentContext) -> Result<()> {
    let owner = ctx.address();
    let collateral = deploy(&mut ctx, "erc20").await?;
    let address = deploy(&mut ctx, "batch").await?;
    let token = thruput_erc20_if::ERC20Remote::<Caller>::new(ctx.caller().clone(), &collateral);
    let market = BatchMarketRemote::new(ctx.caller().clone(), &address);
    let mut native_address = [0; 32];
    native_address[31] = 1;
    let native = thruput_erc20_if::ERC20Remote::<Caller>::new(
        ctx.caller().clone(),
        &ContractAddress::from(native_address),
    );
    call(&ctx, token.initialize(&owner)).await?;
    // Exercise wide multiplication as well as all 198 price levels.
    let unit = 1_i128 << 100;
    let funding = 10_050 * unit;
    call(&ctx, token.mint(&owner, funding)).await?;
    call(&ctx, token.adjust_allowance(&address, funding)).await?;
    call(
        &ctx,
        market.initialize(Config {
            question: "Will the home team win?".try_into().unwrap(),
            collateral: collateral.into(),
            resolver: owner,
            window: 2,
            close: 1000,
            deadline: 1001,
        }),
    )
    .await?;

    let before = native.get_balance_of(&address).await?;
    let mut pending = Vec::new();
    for side in [Side::Yes, Side::No] {
        for tick in 1..PAR {
            let marginal = side == Side::No && tick == 50;
            let tx = market
                .submit(0, side, tick, if tick == 50 { 2 * unit } else { unit })
                .submit()
                .await?;
            pending.push((marginal, tx));
        }
    }
    pending.push((false, market.submit(0, Side::No, 50, unit).submit().await?));
    for (_, tx) in &pending {
        tx.await_pending().await?;
    }
    ctx.network().produce_block().await?;
    let mut id = None;
    for (marginal, tx) in pending {
        let receipt = tx.await_receipt().await?;
        let order: OrderId = returned(&receipt);
        if marginal {
            println!("submit gas={}", receipt.gas_used);
            id = Some(order);
        }
    }
    let after = native.get_balance_of(&address).await?;
    println!(
        "market native balance before={before} after={after} difference={}",
        before - after
    );
    let receipt = call(&ctx, market.clear(0)).await?;
    let clearing: Clearing = returned(&receipt);
    assert_eq!((clearing.pairs, clearing.yes_price), (51 * unit, Some(50)));
    println!(
        "clear gas={} clearing bytes={}",
        receipt.gas_used,
        xdrs::cxs::encode(&clearing).unwrap().len()
    );
    let receipt = call(&ctx, market.settle(&id.unwrap())).await?;
    let s: Settlement = returned(&receipt);
    assert_eq!(s.refund, 100 * unit / 3);
    assert_eq!(s.win + s.refund, 500 * unit / 3);
    println!("settle gas={}", receipt.gas_used);
    Ok(())
}

#[tokio::test]
#[ignore = "run via bench/run.sh"]
async fn dense_batch() -> Result<()> {
    let root = PathBuf::from(std::env::var_os("THRUPUT_TESTKIT_ARTIFACT_ROOT").unwrap());
    let mut config = LocalNetworkConfig::default();
    config.block_driver = BlockDriverConfig::manual();
    config.initial_account_tokens = 1_000_000_000_000;
    config.hog_devnode_binary = std::env::var_os("THRUPUT_DEVNODE_BINARY").map(Into::into);
    let scenario = Scenario::builder("dense-auction")
        .network(NetworkConfig::local(config))
        .artifact("erc20", root.join("erc20.rv32a"))
        .artifact("batch", root.join("prediction_market_batch.rv32a"))
        .build()
        .await?;
    let result = scenario.run_agents([Agent::new("buyer", measure)]).await;
    scenario.stop().await?;
    result?;
    Ok(())
}
