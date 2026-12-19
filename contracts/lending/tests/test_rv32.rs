mod common;
use common::*;

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_lifecycle() {
    lifecycle(true);
}

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_crash() {
    crash(true);
}

#[test]
#[ignore = "run via thruput test -p lending"]
fn guest_storm() {
    storm(true, 64, true);
    storm(true, 64, false);
}
