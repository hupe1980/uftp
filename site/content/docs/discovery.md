+++
title = "Keys and discovery"
description = "How uftp finds a sender's CS1 key: a static Directory, the DNS records of UFTP Appendix 4, key rollover, and a new key pair with its TXT record."
weight = 80
+++

## The key lookup

`open` and `Endpoint::receive` take a closure from (domain, role) to that participant's public
keys. Return one key, or two during a rollover. Return an error and the sender gets 419, which
tells it to retry later.

## A static directory

For configured deployments and tests:

```rust
let directory = Directory::new()
    .with(Participant::new("dso.example".parse()?, Role::Dso, dso_keys))
    .with(Participant::new("agr.example".parse()?, Role::Agr, agr_keys)
        .with_next_key(agr_next_keys)?); // a rollover: both verify until the old one is removed
endpoint.receive(body, now, directory.lookup())?;
```

## DNS

Appendix 4 publishes participants in DNS. The library builds the names and parses the
answers, and resolves nothing itself. Query the names with a DNSSEC-validating resolver of
your choice:

| Record | Name | Holds |
|---|---|---|
| version | `_usef.<domain>` | the UFTP version |
| keys | `_<role>._usef.<domain>` | TXT: one or two `cs1.` keys |
| endpoint | `_http._<role>._usef.<domain>` | CNAME of the HTTPS endpoint |
| authorisation | `_usef.<domain>.<suffix>` | the regulator's zone vouching for the participant |

```rust
let name = dns::keys_record(&domain, Role::Agr);   // "_agr._usef.agr.example"
let keys = dns::parse_keys_txt(&txt_value)?;       // one or two keys
```

A `cs1.` key is the Base64 of the 32-byte Ed25519 public key followed by the 32-byte
encryption key.

## A new key pair

```sh
cargo run --example keygen -- dso.example DSO
```

It draws both secrets from the operating system, prints them in libsodium's Base64 form
(`SigningKey::from_libsodium_secret` reads the signing one), and prints the record to
publish:

```text
_dso._usef.dso.example. IN TXT "cs1.…"
```

Keep the secrets in your key store, never in DNS or logs.
