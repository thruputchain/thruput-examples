mod common;
use common::*;

#[test]
fn initializing_twice_is_refused() {
    transact_assert_success(|| {
        let etx = setup_etx()?;
        let ctx = etx.ctx;

        let refused = etx.exec_tx(&TEST_ADDR, move || {
            // Any factory: the router is already pointed at one.
            let other_factory = Address::new(ContractAddress::named("another-factory"));
            ctx.router().try_initialize(&other_factory)
        })?;

        assert_eq!(
            refused.unwrap_err().try_as(),
            Some(SwapRouterError::AlreadyInitialized)
        );

        Ok(())
    })
}
