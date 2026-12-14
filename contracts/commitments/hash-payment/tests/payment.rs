use hash_payment::{Opening, prove_payment};
use thruput_native_exec::transaction_handler::TransactionHandler;
use thruput_sdk::*;
use thruput_signing::{
    LocalSigner, PubkeyAccount, SignTransactionParams,
    default_wallet::{
        BuildDefaultWalletCallTransaction, BuildDefaultWalletDeployTransaction, DeploymentCode,
        WalletInitCall, build_default_wallet_call_transaction,
        build_default_wallet_deploy_transaction, decode_default_wallet_call_return,
    },
    derive_deploy_address, derive_dev_account_signer, encode_signed_transaction_xdr,
    sign_transaction, wallet_contract_hash,
};
use thruput_xdr::{
    network_config::ConfigParam,
    transaction::{InvocationFrameOutput, Transaction},
};

const PAY: u64 = 1;
const READ_NOTE: u64 = 2;
const LIVE: u8 = 1;
const SPENT: u8 = 2;

#[test]
fn shop_pays_four_invoices() {
    let shop = Wallet::fixture(0);
    let suppliers = [1, 2, 3, 4].map(Wallet::fixture);
    let mut chain = Chain::deploy(&shop, &suppliers);
    let input = Opening::genesis();
    chain.check_note(&shop, &input.commitment_bytes(), LIVE);

    // The shop knows the 34-unit input and chooses fresh salts for all five outputs.
    let invoices = [5, 6, 3, 8];
    let payments = invoices.map(|amount| Opening::new(amount).unwrap());
    let change = Opening::new(12).unwrap();
    let notes = [
        &input,
        &payments[0],
        &payments[1],
        &payments[2],
        &payments[3],
        &change,
    ];
    let recipients = suppliers.each_ref().map(|s| s.address().into_inner());
    let [a, b, c, d] = recipients;
    let ids = [
        chain.network.into_inner().into_inner(),
        chain.address.into_inner(),
        shop.address().into_inner(),
        a,
        b,
        c,
        d,
    ];
    let proof = prove_payment(ids, notes).unwrap();
    let commitments = notes.map(Opening::commitment_bytes);
    let mut calldata: Vec<_> = recipients.into_iter().flatten().collect();
    calldata.extend(commitments.into_iter().flatten());
    calldata.extend_from_slice(&proof);

    // A supplier can see the public proof, but only the shop can spend its note.
    chain.call(&suppliers[0], PAY, &calldata).assert_abort(3); // WrongOwner

    // Redirect two invoices, keeping the proof, note openings and signer unchanged.
    let mut redirected = calldata.clone();
    redirected[..64].rotate_left(32);
    chain.call(&shop, PAY, &redirected).assert_abort(6); // InvalidProof

    // Keep the statement intact and change the final proof word.
    let mut corrupted = calldata.clone();
    let last_word = corrupted.len() - 8;
    corrupted[last_word] ^= 1;
    chain.call(&shop, PAY, &corrupted).assert_abort(6);

    let payment = chain.call(&shop, PAY, &calldata);
    let result = payment.returned();
    assert_eq!(result.len(), 9);
    assert_eq!(result[0], 1);
    let verifier_gas = u64::from_be_bytes(result[1..].try_into().unwrap());
    println!(
        "Paid four invoices: {} proof bytes, {} calldata bytes, {} signed transaction bytes, {} wallet execution gas, {} verifier gas.",
        proof.len(),
        calldata.len(),
        payment.signed_bytes,
        payment.gas,
        verifier_gas
    );

    // A new signed transaction with the same proof reaches the contract. The input is spent.
    chain.call(&shop, PAY, &calldata).assert_abort(4); // Spent
    chain.check_note(&shop, &commitments[0], SPENT);
    for (i, supplier) in suppliers.iter().enumerate() {
        // Each supplier gets its opening privately, looks up the public commitment and checks its invoice.
        chain.check_note(supplier, &commitments[i + 1], LIVE);
        assert!(payments[i].matches(invoices[i], &commitments[i + 1]));
        assert!(!payments[i].matches(invoices[i] + 1, &commitments[i + 1]));
    }
    chain.check_note(&shop, &commitments[5], LIVE);
    assert!(change.matches(12, &commitments[5]));
    println!(
        "All four suppliers confirmed their notes. The shop owns its 12-unit change. The second spend was rejected."
    );
}

struct Wallet {
    key: LocalSigner,
    account: PubkeyAccount,
}
impl Wallet {
    fn fixture(index: usize) -> Self {
        let key = derive_dev_account_signer("hash-payment-local-fixture", index);
        let account = PubkeyAccount::from_public_key_bytes(key.verifying_key_bytes(), 0);
        Self { key, account }
    }
    fn address(&self) -> ContractAddress {
        self.account.address()
    }
}

struct Receipt {
    outcome: InvocationFrameOutput,
    gas: u64,
    signed_bytes: usize,
}
impl Receipt {
    fn assert_abort(&self, reason: u8) {
        let InvocationFrameOutput::Abort { abort_buffer } = &self.outcome else {
            panic!("expected the contract to reject the payment");
        };
        assert_eq!(abort_buffer.as_slice(), &[reason]);
    }

    fn returned(&self) -> Vec<u8> {
        let InvocationFrameOutput::Return { return_buffer } = &self.outcome else {
            panic!("wallet call failed: {:?}", self.outcome);
        };
        decode_default_wallet_call_return(return_buffer.as_slice()).unwrap()
    }
}

const WALLET_GAS: u64 = 1_000_000_000;
const CONTRACT_GAS: u64 = 990_000_000;
const EXPIRY: i64 = 1000;
struct Chain {
    env: TestEnvironmentHandle,
    network: NetworkHash,
    address: ContractAddress,
    nonce: u64,
}
impl Chain {
    fn deploy(shop: &Wallet, suppliers: &[Wallet; 4]) -> Self {
        let artifact = std::env::var("HASH_PAYMENT_ARTIFACT")
            .expect("set HASH_PAYMENT_ARTIFACT to the built .rv32a file");
        let network = NetworkHash::new([0x39; 32].into());
        let env = TestEnvironment::builder()
            .with_network_hash(network)
            .with_max_rv32_memory_bytes(4 * 1024 * 1024 + 512 * 1024)
            .with_max_rv32_code_bytes(336 * 1024)
            .with_config_param(ConfigParam::kConfigParamMaxCalldataLen {
                max_calldata_len: 1 << 20,
            })
            .build();
        // Signed reads also need funds for their wallet transaction records.
        for wallet in suppliers {
            env.setup_grant_storage_tokens(&wallet.address(), 1_000_000);
        }
        env.setup_grant_storage_tokens(&shop.address(), 500_000_000);
        let contract = load_rv32_contract(artifact);
        let salt = SHA256Hash::new([0x31; 32]);
        let address = derive_deploy_address(
            &shop.address(),
            &salt,
            &wallet_contract_hash(&contract).unwrap(),
        )
        .unwrap();
        let deployment =
            build_default_wallet_deploy_transaction(BuildDefaultWalletDeployTransaction {
                account: &shop.account,
                deployment_nonce: salt,
                code: DeploymentCode::Attached(contract),
                amount: 100_000_000,
                initializer: Some(WalletInitCall {
                    entrypoint: [0; 8].into(),
                    calldata: &[],
                    gas_limit: CONTRACT_GAS,
                }),
                gas_limit: WALLET_GAS,
                block_expiry_height: EXPIRY,
                nonce: 1,
            })
            .unwrap();
        let mut chain = Self {
            env,
            network,
            address,
            nonce: 1,
        };
        let receipt = chain.execute(shop, deployment);
        let InvocationFrameOutput::Return { return_buffer } = receipt.outcome else {
            panic!("wallet deployment failed");
        };
        assert_eq!(return_buffer.as_slice(), address.as_ref());
        chain
    }
    fn call(&mut self, wallet: &Wallet, selector: u64, calldata: &[u8]) -> Receipt {
        self.nonce += 1;
        let tx = build_default_wallet_call_transaction(BuildDefaultWalletCallTransaction {
            account: &wallet.account,
            target_address: self.address,
            target_entrypoint: selector.to_be_bytes().into(),
            target_calldata: calldata,
            target_gas_limit: CONTRACT_GAS,
            gas_limit: WALLET_GAS,
            block_expiry_height: EXPIRY,
            nonce: self.nonce,
        })
        .unwrap();
        self.execute(wallet, tx)
    }
    fn execute(&mut self, wallet: &Wallet, tx: Transaction) -> Receipt {
        let signed = sign_transaction(
            tx,
            &wallet.key,
            SignTransactionParams::default(),
            &self.network,
        )
        .unwrap();
        let signed_bytes = encode_signed_transaction_xdr(&signed).unwrap().len();
        // The SDK exposes signature admission separately from root execution.
        assert_eq!(self.env.verify_signed_transaction_auth(&signed).0, 0);
        if self.nonce == 1 {
            let mut changed = signed.clone();
            changed.tx.uniquifier.nonce += 1;
            assert_ne!(self.env.verify_signed_transaction_auth(&changed).0, 0);
        }
        let mut handler = TransactionHandler::new(self.env.clone(), &signed);
        let result = handler.root_invoke();
        let expected = match result.output {
            InvocationFrameOutput::Return { .. } => TryCommitResult::Ok,
            InvocationFrameOutput::Abort { .. } => TryCommitResult::TxRootFrameReverted,
            _ => panic!("wallet transaction faulted: {:?}", result.output),
        };
        assert_eq!(
            handler.try_commit_transaction(),
            expected,
            "transaction {}: {:?}",
            self.nonce,
            result.output
        );
        drop(handler);
        self.env.advance_block();
        Receipt {
            outcome: result.output,
            gas: result.gas_consumed,
            signed_bytes,
        }
    }
    fn check_note(&mut self, owner: &Wallet, commitment: &[u8; 40], status: u8) {
        let record = self.call(owner, READ_NOTE, commitment).returned();
        assert_eq!(record, [&[status][..], owner.address().as_ref()].concat());
    }
}
