//! edges-and-ergonomics/SR-005.
//!
//! Arbitrary bytes as the inner XML under a valid signature, so the fuzzer reaches the
//! inner decoder and the rules through the public `open`. The first byte picks the
//! signing party (DSO, AGR, CRO). `cargo +nightly fuzz run open_signed`.
#![no_main]

mod common;

use base64::Engine as _;
use ed25519_dalek::Signer as _;
use libfuzzer_sys::fuzz_target;
use uftp::{OpenOptions, open};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, inner)) = data.split_first() else {
        return;
    };
    let (domain, role, seed) = common::PARTIES[usize::from(pick % 3)];
    let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
    let mut body = key.sign(inner).to_bytes().to_vec();
    body.extend_from_slice(inner);
    let document = format!(
        r#"<SignedMessage SenderDomain="{domain}" SenderRole="{role}" Body="{}"/>"#,
        base64::engine::general_purpose::STANDARD.encode(body)
    );
    let directory = common::directory();
    common::check(
        open(
            document.as_bytes(),
            &OpenOptions::default(),
            directory.lookup(),
        ),
        &directory,
    );
});
