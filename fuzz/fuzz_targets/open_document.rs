//! edges-and-ergonomics/SR-005.
//!
//! Arbitrary bytes as the whole received document: the wrapper parser, Base64, the key
//! lookup and the signature check. `cargo +nightly fuzz run open_document`.
#![no_main]

mod common;

use libfuzzer_sys::fuzz_target;
use uftp::{OpenOptions, open};

fuzz_target!(|data: &[u8]| {
    let directory = common::directory();
    common::check(
        open(data, &OpenOptions::default(), directory.lookup()),
        &directory,
    );
});
