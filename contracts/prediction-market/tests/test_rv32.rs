mod common;

#[test]
#[ignore = "run via thruput test -p prediction-market"]
fn guest_lifecycle() {
    common::lifecycle(true);
}

#[test]
#[ignore = "run via thruput test -p prediction-market"]
fn guest_contention() {
    common::contention(true, false);
}

#[test]
#[ignore = "run via thruput test -p prediction-market"]
fn guest_crossing() {
    common::crossing(true);
}
