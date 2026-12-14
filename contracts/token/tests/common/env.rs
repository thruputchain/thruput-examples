use super::contract_test::{Token, token_admin_test, token_test, token_test_setup};
use super::model;
use thruput_sdk::{ContractAddress, ContractHash, Named, TestEnvironmentHandle};

pub fn test_token_contract(env: TestEnvironmentHandle, code: &ContractHash<Token>) {
    let code = *code;

    let result = env.transact(|tx| {
        tx.call(&ContractAddress::named("token_test")).run(move || {
            let deployed_addr = token_test_setup(&code);
            let model = token_test(&deployed_addr);
            token_admin_test(&code, &deployed_addr);
            // The model itself isn't XDR-able; its expected event log is,
            // and it's all the post-commit check needs.
            model.events
        })
    });
    result.assert_success();

    print_events(&result);

    // Check that the event log matches the model
    let expected: Vec<thruput_token_if::StdTokenEvent> = result.assert_return_as();
    model::check_events(&expected, result.events());
}

// Print out a transaction's event log
fn print_events(result: &thruput_sdk::TransactResult) {
    use thruput_sdk::EmittedEvent;
    use thruput_token_if::*;

    for (i, event) in result.events().iter().enumerate() {
        let event: EmittedEvent = event.into();
        match TokenEvent::try_from(event) {
            Ok(event) => eprintln!("\tevent {:?}: {}", i, event),
            Err(_) => eprintln!("\tevent {:?}: <non-Token event>", i),
        }
    }
}
