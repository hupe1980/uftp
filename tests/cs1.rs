//! CS1 against libsodium: vectors produced by PyNaCl 1.6.2 (tests/vectors/cs1.json).
#![cfg(feature = "cs1")]

use uftp::*;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn seal_equals_libsodium_crypto_sign() {
    let v: serde_json::Value = serde_json::from_str(include_str!("vectors/cs1.json")).unwrap();
    let vectors = v["vectors"].as_array().unwrap();
    assert!(vectors.len() >= 4);
    for (i, t) in vectors.iter().enumerate() {
        let seed: [u8; 32] = unhex(t["seed"].as_str().unwrap()).try_into().unwrap();
        let secret: [u8; 64] = unhex(t["libsodium_secret"].as_str().unwrap())
            .try_into()
            .unwrap();
        let public = unhex(t["public"].as_str().unwrap());
        let message = unhex(t["message"].as_str().unwrap());
        let sealed = unhex(t["sealed"].as_str().unwrap());

        let k = SigningKey::from_seed(&seed);
        assert_eq!(
            k.verifying_key().to_bytes().to_vec(),
            public,
            "vector {i}: public key"
        );
        let from_secret = SigningKey::from_libsodium_secret(&secret).unwrap();
        assert_eq!(
            from_secret.verifying_key(),
            k.verifying_key(),
            "vector {i}: libsodium secret import"
        );

        // Our seal of the message must be libsodium's, byte for byte (Ed25519 is deterministic).
        let key = k.public_keys([0; 32]);
        let doc = SignedMessage {
            sender_domain: "dso.example".parse().unwrap(),
            sender_role: Role::Dso,
            body: sealed.clone(),
        };
        if let Ok(xml) = std::str::from_utf8(&message)
            && xml.starts_with("<?xml")
        {
            {
                // The XML vector is a TestMessage: libsodium's sealed body must open with our code.
                let opened = open(doc.to_xml().as_bytes(), &OpenOptions::default(), |_, _| {
                    Ok(key)
                })
                .unwrap();
                assert_eq!(opened.sealed(), &sealed[..]);
                assert_eq!(opened.message().type_name(), "TestMessage");
                // And our encoder reproduces the exact bytes libsodium signed.
                assert_eq!(
                    opened.message().encode().unwrap().as_bytes(),
                    &message[..],
                    "vector {i}: canonical encoding"
                );
                let ours = seal(opened.message(), Role::Dso, &k).unwrap();
                assert_eq!(ours.body, sealed, "vector {i}: sealed bytes");
            }
        }
    }
}

#[test]
fn libsodium_secret_with_wrong_public_half_is_refused() {
    let mut secret = [3u8; 64];
    secret[40] ^= 0xff;
    assert!(SigningKey::from_libsodium_secret(&secret).is_err());
}
