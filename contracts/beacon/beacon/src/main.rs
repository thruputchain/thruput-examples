//! RV32 binary wrapper for the `beacon` contract library: `thruput build` builds it with the
//! `entrypoints` feature, and linking the library brings in the entrypoints `#[contract]` emits.

#![no_std]
#![no_main]

extern crate beacon;
