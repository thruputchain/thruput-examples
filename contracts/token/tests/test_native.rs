mod common;
use common::*;

extern crate alloc;

#[test]
fn token_test_native() {
    let env = thruput_sdk::TestEnvironment::no_cost();
    let test_contract = token::register_mock_contract(&env);

    env::test_token_contract(env, &thruput_sdk::ContractHash::of_mock(&test_contract));
}
