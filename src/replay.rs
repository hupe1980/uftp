//! Duplicate and replay detection for opened messages `[UFTP §3.5]`.

use std::collections::{BTreeSet, HashMap};

use jiff::{SignedDuration, Timestamp};

use crate::envelope::Opened;
use crate::error::{RejectKind, Rejection};
use crate::reason::RejectionReason;
use crate::types::{InternetDomain, MessageUuid};

/// What is remembered of one accepted message, from [`Opened::receipt`].
///
/// Store it in the same transaction as the message. After a restart,
/// [`ReplayGuard::with_receipts`] takes the stored ones back.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Receipt {
    /// The verified sender.
    pub sender_domain: InternetDomain,
    /// The message's id.
    pub message_id: MessageUuid,
    /// The message's own TimeStamp. A receipt older than the guard's maximum age is no
    /// longer needed.
    pub timestamp: Timestamp,
    /// The SHA-256 of the signed content.
    pub digest: [u8; 32],
}

/// Remembers the accepted messages of each verified sender, and refuses replays.
///
/// - The same MessageID with the same content is `Already Submitted`: a retry whose first
///   answer was lost. It counts as delivered ([`Disposition::Acknowledge`]).
/// - The same MessageID with other content is `Duplicate Identifier`.
/// - A TimeStamp older than the maximum age, or further ahead than the clock skew, is
///   refused and not remembered.
///
/// The maximum age is how long a sender's retries are accepted: the TimeStamp is signed, so
/// a retry carries the original one. The specification has senders retry for at least an
/// hour, and keep a replaced key published for about a day `[UFTP App. 4 §2, §3]`.
///
/// Memory is bounded per sender. A sender that fills its quota is refused with 429
/// (temporary) and never evicts another sender's entries.
///
/// [`Disposition::Acknowledge`]: crate::Disposition::Acknowledge
///
/// ```
/// # use uftp::*;
/// # use uftp::jiff::{SignedDuration, Timestamp};
/// # fn demo(opened: &Opened, stored: Vec<Receipt>, now: Timestamp) -> Result<(), Rejection> {
/// let mut guard = ReplayGuard::new()
///     .with_max_age(SignedDuration::from_hours(48)) // 24 hours unless set
///     .with_receipts(stored); // after a restart
/// guard.check(opened, now)?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct ReplayGuard {
    max_age: SignedDuration,
    max_skew: SignedDuration,
    per_sender: usize,
    senders: HashMap<InternetDomain, Seen>,
}

#[derive(Debug, Clone, Default)]
struct Seen {
    entries: HashMap<MessageUuid, (Timestamp, [u8; 32])>,
    /// The same entries ordered by TimeStamp, so the oldest leaves first.
    order: BTreeSet<(Timestamp, MessageUuid)>,
}

impl Seen {
    fn insert(&mut self, id: MessageUuid, at: Timestamp, digest: [u8; 32]) {
        if let Some((previous, _)) = self.entries.insert(id, (at, digest)) {
            self.order.remove(&(previous, id));
        }
        self.order.insert((at, id));
    }
}

impl Default for ReplayGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayGuard {
    /// The default number of entries remembered per sender.
    pub const DEFAULT_PER_SENDER: usize = 100_000;
    /// The default maximum age of a message.
    pub const DEFAULT_MAX_AGE: SignedDuration = SignedDuration::from_hours(24);
    /// The default for how far a TimeStamp may be ahead of the receiver's clock.
    pub const DEFAULT_MAX_SKEW: SignedDuration = SignedDuration::from_mins(5);

    /// An empty guard with the default limits.
    #[must_use]
    pub fn new() -> Self {
        Self {
            max_age: Self::DEFAULT_MAX_AGE,
            max_skew: Self::DEFAULT_MAX_SKEW,
            per_sender: Self::DEFAULT_PER_SENDER,
            senders: HashMap::new(),
        }
    }

    /// Sets how old a message may be, and so how long it is remembered.
    #[must_use]
    pub fn with_max_age(mut self, max_age: SignedDuration) -> Self {
        self.max_age = max_age.abs();
        self
    }

    /// Sets how far ahead of `now` a TimeStamp may be, for clocks that differ.
    #[must_use]
    pub fn with_max_skew(mut self, max_skew: SignedDuration) -> Self {
        self.max_skew = max_skew.abs();
        self
    }

    /// Sets how many entries are remembered per verified sender domain (at least 1).
    #[must_use]
    pub fn with_capacity(mut self, per_sender: usize) -> Self {
        self.per_sender = per_sender.max(1);
        self
    }

    /// Adds the receipts stored before a restart, all of them, even beyond the quota.
    #[must_use]
    pub fn with_receipts(mut self, receipts: impl IntoIterator<Item = Receipt>) -> Self {
        for r in receipts {
            self.senders.entry(r.sender_domain).or_default().insert(
                r.message_id,
                r.timestamp,
                r.digest,
            );
        }
        self
    }

    /// How many entries are remembered in total.
    #[must_use]
    pub fn len(&self) -> usize {
        self.senders.values().map(|s| s.entries.len()).sum()
    }

    /// Whether nothing is remembered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.senders.is_empty()
    }

    /// Checks `opened` and remembers it if it is new.
    ///
    /// # Errors
    /// - [`RejectKind::Rule`] with `Already Submitted`, `Duplicate Identifier`, or a
    ///   TimeStamp too old or too far ahead.
    /// - [`RejectKind::RateLimited`] (429) when this sender's quota is full.
    pub fn check(&mut self, opened: &Opened, now: Timestamp) -> Result<(), Rejection> {
        let receipt = self.admit(opened, now)?;
        self.remember(receipt, now)
    }

    /// Forgets a message, so that it, or a correction with its MessageID, is judged afresh.
    /// Call it when you do not keep a message the guard accepted: storing it failed, or you
    /// refused it for a reason of your own.
    ///
    /// Returns whether it was remembered. Another message with the same MessageID stays.
    pub fn forget(&mut self, opened: &Opened) -> bool {
        let r = opened.receipt();
        let Some(seen) = self.senders.get_mut(&r.sender_domain) else {
            return false;
        };
        if seen.entries.get(&r.message_id) != Some(&(r.timestamp, r.digest)) {
            return false;
        }
        seen.entries.remove(&r.message_id);
        seen.order.remove(&(r.timestamp, r.message_id));
        if seen.entries.is_empty() {
            self.senders.remove(&r.sender_domain);
        }
        true
    }

    /// The checks that need no quota: age, skew, and whether the id is known.
    pub(crate) fn admit(&mut self, opened: &Opened, now: Timestamp) -> Result<Receipt, Rejection> {
        let age = now.duration_since(opened.timestamp());
        let refuse = |why: String| {
            Err(opened.reject(Rejection::because(
                RejectionReason::Other("TimeStamp outside the accepted window".into()),
                why,
            )))
        };
        if age > self.max_age {
            return refuse(format!(
                "The message is stamped {}, over {:#} before {now}.",
                opened.timestamp(),
                self.max_age
            ));
        }
        if -age > self.max_skew {
            return refuse(format!(
                "The message is stamped {}, over {:#} ahead of {now}: the clocks differ.",
                opened.timestamp(),
                self.max_skew
            ));
        }
        self.evict(now);
        let receipt = opened.receipt();
        let id = receipt.message_id;
        let known = self
            .senders
            .get(&receipt.sender_domain)
            .and_then(|s| s.entries.get(&id));
        let (reason, sentence) = match known {
            None => return Ok(receipt),
            Some((_, digest)) if *digest == receipt.digest => (
                RejectionReason::AlreadySubmitted,
                format!("Message {id} was already received; this copy is identical."),
            ),
            Some(_) => (
                RejectionReason::DuplicateIdentifier,
                format!("Message {id} was already received with other content."),
            ),
        };
        Err(opened.reject(Rejection::because(reason, sentence)))
    }

    /// Remembers an admitted message, within its sender's quota.
    pub(crate) fn remember(&mut self, receipt: Receipt, now: Timestamp) -> Result<(), Rejection> {
        if let Some(seen) = self.senders.get(&receipt.sender_domain)
            && seen.entries.len() >= self.per_sender
        {
            let oldest = seen.order.first().map_or(now, |&(t, _)| t);
            let retry_after = oldest
                .checked_add(self.max_age)
                .map_or(self.max_age, |free| free.duration_since(now));
            return Err(Rejection::new(
                RejectKind::RateLimited,
                "[UFTP App. 4 §4] 429 Too Many Requests",
                format!(
                    "{} has reached this endpoint's limit of {} remembered {}; retry when older ones are {:#} old.",
                    receipt.sender_domain,
                    self.per_sender,
                    if self.per_sender == 1 {
                        "message"
                    } else {
                        "messages"
                    },
                    self.max_age
                ),
            )
            .with_retry_after(retry_after));
        }
        self.senders
            .entry(receipt.sender_domain)
            .or_default()
            .insert(receipt.message_id, receipt.timestamp, receipt.digest);
        Ok(())
    }

    /// Drops entries older than the maximum age, whatever order they arrived in: a replay
    /// of them is refused as too old anyway.
    fn evict(&mut self, now: Timestamp) {
        let max_age = self.max_age;
        self.senders.retain(|_, seen| {
            while let Some(&(t, id)) = seen.order.first() {
                if now.duration_since(t) <= max_age {
                    break;
                }
                seen.order.pop_first();
                seen.entries.remove(&id);
            }
            !seen.entries.is_empty()
        });
    }
}
