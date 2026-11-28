//! The fixed participants both targets open against.

use uftp::*;

/// DSO, AGR and CRO with the seeds the test suite uses.
pub const PARTIES: [(&str, Role, u8); 3] = [
    ("dso.example", Role::Dso, 1),
    ("agr.example", Role::Agr, 2),
    ("cro.example", Role::Cro, 3),
];

pub fn key(seed: u8) -> SigningKey {
    SigningKey::from_seed(&[seed; 32])
}

pub fn directory() -> Directory {
    PARTIES
        .iter()
        .fold(Directory::new(), |d, &(domain, role, seed)| {
            d.with(Participant::new(
                domain.parse().expect("a domain"),
                role,
                key(seed).public_keys([0; 32]),
            ))
        })
}

/// Every message `open` accepts must seal and open again to the same message, and every
/// Rejected response a bounce yields must encode: decoding never admits what encoding
/// would refuse.
pub fn check(outcome: Result<Opened, Rejection>, directory: &Directory) {
    let id = MessageUuid::from_bytes([9; 16]);
    let now = "2026-11-30T12:00:00Z".parse().expect("a timestamp");
    match outcome {
        Ok(opened) => {
            let (_, role, seed) = PARTIES
                .iter()
                .copied()
                .find(|&(_, r, _)| r == opened.sender_role())
                .expect("a known role");
            let again = seal(opened.message(), role, &key(seed))
                .expect("an opened message re-seals")
                .to_xml();
            let reopened = open(
                again.as_bytes(),
                &OpenOptions::default(),
                directory.lookup(),
            )
            .expect("a re-sealed message opens");
            assert_eq!(reopened.message(), opened.message(), "round trip");
            if let Some(response) = opened.reply(Reply::accepted(id, now)) {
                response.encode().expect("an Accepted response encodes");
            }
        }
        Err(rejection) => {
            if let Some(response) = rejection.response(id, now) {
                response.encode().expect("a Rejected response encodes");
            }
        }
    }
}
