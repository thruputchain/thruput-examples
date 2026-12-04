#![no_main]
#![no_std]

use core::mem::MaybeUninit;
use thruput_sdk::{
    __rv32::Entrypoint, ContractAddress, StorageKey, block, crypto::sha256, get_calldata_len,
    get_caller, get_current_address, stats, sys, sys_exn::bytestring::*,
};

type Digest = [u8; 40];
const GENESIS: &Digest = include_bytes!("genesis.bin");
const MAX_CALLDATA: usize = 1 << 20;

unsafe extern "C" {
    fn proof_ptr() -> *mut u8;
    fn verify_payment(proof_len: u32, context: *const u8, digests: *const u8) -> u32;
    static __heap_base: u8;
    static __heap_end: u8;
}

static mut PAGE_END: usize = 0;
#[unsafe(no_mangle)]
extern "C" fn pq_grow(bank: u32, pages: usize) -> i32 {
    let first = (&raw const __heap_base as usize).div_ceil(65536);
    let limit = &raw const __heap_end as usize / 65536;
    let old = unsafe { PAGE_END }.max(first);
    if bank != 0 || pages > limit.saturating_sub(old) {
        return -1;
    }
    unsafe { PAGE_END = old + pages };
    old as i32
}

#[repr(u8)]
enum Error {
    BadCalldata = 1,
    UnknownInput = 2,
    WrongOwner = 3,
    Spent = 4,
    Duplicate = 5,
    InvalidProof = 6,
}
fn reject(error: Error) -> ! {
    sys::raw_Return(&[error as u8], true, &[])
}

fn read_calldata(out: &mut [MaybeUninit<u8>]) {
    let mut written = MaybeUninit::uninit();
    let mut token_count = MaybeUninit::uninit();
    assert!(sys::uninit_GetCalldata(out, &mut written, &mut token_count).is_ok());
    assert_eq!(unsafe { written.assume_init() } as usize, out.len());
}

// Every slot of this contract holds one note. Retain spent slots permanently.
fn note_key(digest: &Digest) -> StorageKey {
    StorageKey::new(sha256(digest).into_inner())
}

fn write_note(key: &StorageKey, owner: ContractAddress, spent: bool) {
    let mut record = [0; 33];
    record[0] = if spent { 2 } else { 1 };
    record[1..].copy_from_slice(&owner.into_inner());
    bytestring_set_exclusive(key, &record);
}

extern "C" fn initialize() {
    if get_calldata_len() != 0 {
        reject(Error::BadCalldata);
    }
    let owner = get_caller();
    let key = note_key(GENESIS);
    if bytestring_exists(&key) {
        reject(Error::Duplicate);
    }
    write_note(&key, owner, false);
    sys::raw_Return(&[1], false, &[])
}

extern "C" fn note() {
    if get_calldata_len() != 40 {
        reject(Error::BadCalldata);
    }
    let mut bytes = MaybeUninit::<Digest>::uninit();
    read_calldata(unsafe { core::slice::from_raw_parts_mut(bytes.as_mut_ptr().cast(), 40) });
    let key = note_key(&unsafe { bytes.assume_init() });
    if bytestring_exists(&key) {
        sys::raw_Return(&bytestring_get_sized::<33>(&key), false, &[])
    }
    sys::raw_Return(&[0], false, &[])
}

fn check_input(input: &StorageKey, payer: ContractAddress) {
    if !bytestring_exists(input) {
        reject(Error::UnknownInput);
    }
    let record = bytestring_get_sized::<33>(input);
    if record[1..] != payer.into_inner() {
        reject(Error::WrongOwner);
    }
    if record[0] != 1 {
        reject(Error::Spent);
    }
}

fn verify_buffer(len: usize, header: usize, context: &[[u8; 32]], digests: &[Digest]) -> u64 {
    let buffer = unsafe { proof_ptr() };
    let proof_len = len - header;
    unsafe { core::ptr::copy(buffer.add(header), buffer, proof_len) };
    let before = stats::gas_remaining();
    let valid = unsafe {
        verify_payment(
            proof_len as u32,
            context.as_ptr().cast(),
            digests.as_ptr().cast(),
        )
    };
    let gas = before - stats::gas_remaining();
    if valid != 1 {
        reject(Error::InvalidProof);
    }
    gas
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Header {
    recipients: [[u8; 32]; 4],
    notes: [Digest; 6],
}
const HEADER: usize = size_of::<Header>();
const _: () = assert!(HEADER == 368 && align_of::<Header>() == 1);

extern "C" fn pay() {
    let len = get_calldata_len() as usize;
    if len > MAX_CALLDATA {
        reject(Error::BadCalldata);
    }
    let buffer = unsafe { proof_ptr() };
    read_calldata(unsafe { core::slice::from_raw_parts_mut(buffer.cast(), len) });
    sys::raw_Return(&settle_payment(len), false, &[])
}

// This invocation's proof buffer contains exactly len bytes of header and proof.

fn settle_payment(len: usize) -> [u8; 9] {
    if !(HEADER + 8..=MAX_CALLDATA).contains(&len) || !(len - HEADER).is_multiple_of(8) {
        reject(Error::BadCalldata);
    }
    let header = unsafe { proof_ptr().cast::<Header>().read() };
    let keys = header.notes.each_ref().map(note_key);
    let payer = get_caller();
    check_input(&keys[0], payer);
    for (position, key) in keys.iter().enumerate().skip(1) {
        if keys[..position].contains(key) || bytestring_exists(key) {
            reject(Error::Duplicate);
        }
    }
    let [a, b, c, d] = header.recipients;
    let context = [
        block::get_network_hash().into_inner().into_inner(),
        get_current_address().into_inner(),
        payer.into_inner(),
        a,
        b,
        c,
        d,
    ];
    let gas = verify_buffer(len, HEADER, &context, &header.notes);
    write_note(&keys[0], payer, true);
    for (key, recipient) in keys[1..5].iter().zip(header.recipients) {
        write_note(key, ContractAddress::new(recipient), false);
    }
    write_note(&keys[5], payer, false);
    let mut result = [1; 9];
    result[1..].copy_from_slice(&gas.to_be_bytes());
    result
}

#[used]
#[unsafe(link_section = "thruput_rv32_entrypoints")]
static METHODS: [Entrypoint; 3] = [
    Entrypoint {
        method_id: 0,
        wrapper: initialize,
    },
    Entrypoint {
        method_id: 1,
        wrapper: pay,
    },
    Entrypoint {
        method_id: 2,
        wrapper: note,
    },
];
