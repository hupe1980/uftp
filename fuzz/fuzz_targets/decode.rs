//! decode-unverified/SR-006.
//!
//! Arbitrary bytes straight into `Message::decode_unverified`, without a signature per
//! input. Oracle: anything read encodes, and the encoding reads back equal.
//! `cargo +nightly fuzz run decode`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use uftp::{DecodeOptions, Message};

fuzz_target!(|data: &[u8]| {
    if let Ok(message) = Message::decode_unverified(data, DecodeOptions::default()) {
        let xml = message.encode().expect("a message that was read encodes");
        let again = Message::decode_unverified(&xml, DecodeOptions::default())
            .expect("an encoding reads back");
        assert_eq!(again, message);
    }
});
