//! RV32 binary wrapper for the `jukebox` contract library.
//!
//! `thruput build` builds this bin with the `entrypoints` feature so the `#[contract]` macro emits
//! rv32 method entry symbols. Referencing the contract library links them in.

#![no_std]
#![no_main]

extern crate jukebox;
