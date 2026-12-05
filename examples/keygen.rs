//! A new participant's CS1 keys and the DNS TXT record that publishes them.
//! Run with `cargo run --example keygen -- dso.example DSO`.
//!
//! Prints two secrets: keep them in your key store, never in DNS or logs. The record
//! value is what peers look up with `dns::parse_keys_txt`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use uftp::*;

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: keygen <domain> <DSO|AGR|CRO>";
    let domain: InternetDomain = args.next().ok_or(usage)?.parse()?;
    let role: Role = args.next().ok_or(usage)?.parse()?;

    // The operating system's CSPRNG; the library reads no randomness itself.
    let (mut seed, mut box_secret) = ([0u8; 32], [0u8; 32]);
    getrandom::fill(&mut seed)?;
    getrandom::fill(&mut box_secret)?;
    let key = SigningKey::from_seed(&seed);
    // crypto_box public key: X25519 of the secret (libsodium crypto_scalarmult_base).
    let box_public = curve25519_dalek::MontgomeryPoint::mul_base_clamped(box_secret).to_bytes();
    let published = key.public_keys(box_public);

    // libsodium's 64-byte crypto_sign secret key: seed, then public key.
    let mut sign_secret = seed.to_vec();
    sign_secret.extend_from_slice(&key.verifying_key().to_bytes());
    println!(
        "signing secret (libsodium, Base64):    {}",
        STANDARD.encode(&sign_secret)
    );
    println!(
        "encryption secret (crypto_box, Base64): {}",
        STANDARD.encode(box_secret)
    );
    println!();
    println!(
        "{}. IN TXT \"{published}\"",
        dns::keys_record(&domain, role)
    );

    // What a peer reads back must be the key just made.
    assert_eq!(
        dns::parse_keys_txt(&published.to_string())?,
        vec![published]
    );
    let secret: [u8; 64] = sign_secret.try_into().expect("64 bytes");
    assert_eq!(
        SigningKey::from_libsodium_secret(&secret)?.verifying_key(),
        key.verifying_key()
    );
    Ok(())
}
