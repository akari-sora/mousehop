//! A held key whose peer keeps confirming it.
//!
//! The system repeats a held key by itself, a quarter of a second after the
//! press at the earliest. If the network stalls just then, the key-up is
//! stuck in it and the letter runs on until the network is back. A peer that
//! announces `CAP_CONFIRMED_KEYS` says at least every 50 ms that a key is
//! still held. When that stops, the key is let go here, and pressed again
//! only if the peer goes on confirming it once the network has settled.

use std::time::{Duration, Instant};

/// Longer than three confirmations, shorter than the delay before any usual
/// auto-repeat.
const SILENT: Duration = Duration::from_millis(180);
/// What was stuck in a stalled network arrives at once. A key that is still
/// confirmed this long after it is really held.
const SETTLED: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub(crate) struct Held {
    confirmed: Instant,
    /// It was let go, and since when it is confirmed again.
    paused: Option<Option<Instant>>,
}

impl Held {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            confirmed: now,
            paused: None,
        }
    }

    /// The peer says that the key is held. Returns whether it was let go and
    /// has to be pressed again now.
    pub(crate) fn confirm(&mut self, now: Instant) -> bool {
        let stalled = now.duration_since(self.confirmed) >= SILENT;
        self.confirmed = now;
        let Some(again) = &mut self.paused else {
            return false;
        };
        match *again {
            Some(since) if !stalled => {
                if now.duration_since(since) < SETTLED {
                    return false;
                }
                self.paused = None;
                true
            }
            _ => {
                *again = Some(now);
                false
            }
        }
    }

    /// When to let go of it, unless it is confirmed before.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        (!self.is_paused()).then_some(self.confirmed + SILENT)
    }

    /// Whether its key-up was lost for good, given that the peer is heard
    /// steadily.
    pub(crate) fn is_gone(&self, now: Instant) -> bool {
        self.is_paused() && now.duration_since(self.confirmed) >= SILENT
    }

    pub(crate) fn pause(&mut self) {
        self.paused = Some(None);
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.paused.is_some()
    }
}

/// Tells a peer that does not hold a key any more from a stalled network.
#[derive(Debug)]
pub(crate) struct Heard {
    last: Instant,
    without_gap_since: Instant,
}

impl Heard {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            last: now,
            without_gap_since: now,
        }
    }

    /// Input came from the peer. Returns whether it is heard steadily: what
    /// was stuck in the network has arrived, and a held key would have been
    /// confirmed.
    pub(crate) fn hear(&mut self, now: Instant) -> bool {
        if now.duration_since(self.last) >= SILENT {
            self.without_gap_since = now;
        }
        self.last = now;
        now.duration_since(self.without_gap_since) >= SILENT
    }
}
