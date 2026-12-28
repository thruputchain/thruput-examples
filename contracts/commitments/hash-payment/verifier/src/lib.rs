use triton_vm::prelude::*;
mod input;
use input::MAX_CALLDATA;
static mut INPUT: [u8; MAX_CALLDATA] = [0; MAX_CALLDATA];
#[unsafe(no_mangle)]
pub extern "C" fn proof_ptr() -> *mut u8 {
    (&raw mut INPUT).cast()
}
fn words(bytes: &[u8]) -> Option<Vec<BFieldElement>> {
    if !bytes.len().is_multiple_of(8) {
        return None;
    }
    bytes
        .chunks_exact(8)
        .map(|w| {
            let n = u64::from_le_bytes(w.try_into().unwrap());
            (n < BFieldElement::P).then(|| BFieldElement::new(n))
        })
        .collect()
}
/// Safety: the RV32 contract supplies the network, contract, caller and recipient
/// in invoice order, together with its ordered commitments. The
/// wallet cannot select the program, verifier parameters, or encoded Claim.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn verify_payment(n: u32, context: *const u8, digests: *const u8) -> u32 {
    let n = n as usize;
    if n > MAX_CALLDATA {
        return 0;
    }
    let Some(proof) = words(unsafe { core::slice::from_raw_parts(proof_ptr(), n) }) else {
        return 0;
    };
    // Context identifiers occupy 32 bytes;
    // each Tip5 commitment occupies five 8-byte words.
    let (ids_count, notes_count) = (7, 6);
    let ids = unsafe { core::slice::from_raw_parts(context, 32 * ids_count) };
    let outputs = unsafe { core::slice::from_raw_parts(digests, 40 * notes_count) };
    let Some(output) = words(outputs) else {
        return 0;
    };
    let program_bytes = include_bytes!("program-digest.bin");
    let program: [BFieldElement; 5] = words(program_bytes).unwrap().try_into().unwrap();
    let input: Vec<_> = ids
        .chunks_exact(4)
        .map(|c| BFieldElement::from(u32::from_le_bytes(c.try_into().unwrap())))
        .collect();
    let claim = Claim::new(Digest::new(program))
        .with_input(input)
        .with_output(output);
    Stark::default().verify(&claim, &Proof(proof)).is_ok() as u32
}
