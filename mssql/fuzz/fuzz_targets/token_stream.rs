//! Arbitrary bytes through the TDS token decoder (`TokenStream`), framed
//! as the TABULAR RESULT packets a server would send. Finds panics,
//! hangs and unbounded allocations on hostile or corrupt server responses.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    mssql::fuzz::decode_token_stream(data);
});
