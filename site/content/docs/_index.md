+++
title = "Documentation"
description = "How to build, sign, send and receive UFTP 3.1 messages in Rust with uftp: the protocol, the receive pipeline, interoperability with Shapeshifter, and the specification's gaps."
sort_by = "weight"
template = "section.html"
+++

`uftp` implements [UFTP 3.1](https://github.com/shapeshifter/shapeshifter-specification),
the USEF Flex Trading Protocol, in Rust. UFTP is maintained by LF Energy as Shapeshifter. The
crate covers the 26 messages, their XML and signatures, the rules a receiver must apply, and the
order to apply them in. It does no I/O of its own: you bring the clock, the ids, the keys and
the network.

- New to the protocol? Read **[What UFTP is](@/docs/what-is-uftp.md)**.
- Want code running? Start with **[Getting started](@/docs/getting-started.md)**.
- Writing an endpoint? Read **[Receiving](@/docs/receiving.md)**, then
  **[Sending](@/docs/sending.md)**.
- Connecting to a party that runs LF Energy's Java library? Read
  **[Interoperability](@/docs/interoperability.md)** first. It lists what that library
  refuses that it should not.
