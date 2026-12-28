//! The receive pipeline, in one call.

use jiff::Timestamp;

use crate::directory::{IntoKeys, KeyLookupError};
use crate::envelope::{OpenOptions, Opened, open};
use crate::error::Rejection;
use crate::flow::Market;
use crate::msg::Message;
use crate::outbox::Outbox;
use crate::replay::ReplayGuard;
use crate::types::{InternetDomain, Role};

/// A receiver: every check the library knows, in the order the specification needs.
///
/// [`receive`](Self::receive) runs:
/// 1. [`open`]: wrapper, key lookup, strict signature check, schema, sender binding,
///    role, the rules of the message type, recipient;
/// 2. the [`ReplayGuard`]: the message's age, and whether it was accepted before. This
///    comes before the rules, so the retry of an accepted offer is a copy even after the
///    offer expired;
/// 3. [`Market::check`], if a market is set;
/// 4. [`Message::check_time`](crate::Message::check_time) at `now`;
/// 5. [`Outbox::check`], if an outbox is set: a response must answer a request this
///    endpoint [`sent`](Self::sent).
///
/// Only a message that passes them all is remembered. A refused message's correction, sent
/// with the same MessageID, is judged afresh, not answered `Duplicate Identifier`. Every
/// refusal after step 1 carries the message, so [`Rejection::response`] gives the Rejected
/// response to send, if one is due.
///
/// `Ok` means: act on this message, once. A copy of an accepted message is an `Err` with
/// [`Disposition::Acknowledge`](crate::Disposition::Acknowledge): HTTP 200 and no response.
///
/// ```
/// # use uftp::*;
/// # use uftp::jiff::Timestamp;
/// # fn store(_: &Opened, _: Receipt) -> Result<(), std::io::Error> { Ok(()) }
/// # fn handle(body: &[u8], directory: &Directory, now: Timestamp, id: MessageUuid) -> Result<u16, Rejection> {
/// let mut endpoint = Endpoint::new(OpenOptions::for_recipient("agr.example".parse()?))
///     .with_market(Market { isp_duration: IspDuration::PT15M, time_zone: "Europe/Amsterdam".parse()? });
/// match endpoint.receive(body, now, directory.lookup()) {
///     // Store the message and its receipt in one transaction, then answer 200.
///     Ok(opened) if store(&opened, opened.receipt()).is_ok() => Ok(200),
///     Ok(opened) => {
///         endpoint.forget(&opened); // the sender's retry is judged afresh
///         Ok(503)
///     }
///     Err(e) => {
///         if let Some(_answer) = e.response(id, now) { /* seal and send */ }
///         Ok(e.http_status())
///     }
/// }
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Endpoint {
    options: OpenOptions,
    guard: ReplayGuard,
    market: Option<Market>,
    outbox: Option<Outbox>,
}

impl Endpoint {
    /// A receiver with these options and a [`ReplayGuard`] with its default limits.
    #[must_use]
    pub fn new(options: OpenOptions) -> Self {
        Self {
            options,
            guard: ReplayGuard::new(),
            market: None,
            outbox: None,
        }
    }

    /// Replaces the replay guard: one with other limits, or one restored from the
    /// [receipts](Opened::receipt) stored before a restart.
    #[must_use]
    pub fn with_replay_guard(mut self, guard: ReplayGuard) -> Self {
        self.guard = guard;
        self
    }

    /// Adds the market's ISP duration and time zone rules.
    #[must_use]
    pub fn with_market(mut self, market: Market) -> Self {
        self.market = Some(market);
        self
    }

    /// Adds an [`Outbox`]: a response is accepted only if it answers a request recorded
    /// with [`sent`](Self::sent).
    #[must_use]
    pub fn with_outbox(mut self, outbox: Outbox) -> Self {
        self.outbox = Some(outbox);
        self
    }

    /// Records a message this endpoint sends at `now`, if it has an outbox. To rebuild the
    /// outbox after a restart, record the stored messages again with the time each was sent.
    pub fn sent(&mut self, message: &Message, now: Timestamp) {
        if let Some(outbox) = &mut self.outbox {
            outbox.record(message, now);
        }
    }

    /// The outbox, to find the request a response answers.
    #[must_use]
    pub fn outbox(&self) -> Option<&Outbox> {
        self.outbox.as_ref()
    }

    /// Forgets a message [`receive`](Self::receive) returned, because you do not keep it:
    /// storing it failed, or you refused it for a reason of your own. A retry, or a
    /// correction with its MessageID, is then judged afresh. See [`ReplayGuard::forget`].
    pub fn forget(&mut self, opened: &Opened) -> bool {
        self.guard.forget(opened)
    }

    /// The options `open` runs with.
    #[must_use]
    pub fn options(&self) -> &OpenOptions {
        &self.options
    }

    /// Receives a SignedMessage document: see [`Endpoint`] for the checks and their order.
    ///
    /// # Errors
    /// The first check that fails, as its [`Rejection`]: a transport error (400, 401,
    /// 411, 419, 429), or a rule (200, answered with [`Rejection::response`]).
    pub fn receive<F, K>(
        &mut self,
        document: &[u8],
        now: Timestamp,
        lookup: F,
    ) -> Result<Opened, Rejection>
    where
        F: FnOnce(&InternetDomain, Role) -> Result<K, KeyLookupError>,
        K: IntoKeys,
    {
        let opened = open(document, &self.options, lookup)?;
        let receipt = self.guard.admit(&opened, now)?;
        if let Some(market) = &self.market {
            market
                .check(opened.message())
                .map_err(|e| opened.reject(e))?;
        }
        opened
            .message()
            .check_time(now)
            .map_err(|e| opened.reject(e))?;
        if let Some(outbox) = &mut self.outbox {
            outbox.check(&opened, now)?;
        }
        self.guard.remember(receipt, now)?;
        Ok(opened)
    }
}
