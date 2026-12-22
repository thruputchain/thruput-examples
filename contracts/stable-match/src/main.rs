//! RV32 binary wrapper for the `stable-match` contract library.
//!
//! `thruput build` builds this bin with the `entrypoints` feature, so that the `#[contract]` macro
//! emits the RV32 entry symbols. Referencing the library links them in.

#![no_std]
#![no_main]

extern crate stable_match;
