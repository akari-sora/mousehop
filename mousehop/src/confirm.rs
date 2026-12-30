//! Tells the peer the latest state of a key or button more than once.
//!
//! Input travels in datagrams, and a key or button changes in just one of
//! them. A network that loses one packet in a hundred therefore loses one
//! key-up in a hundred, and the peer then types that letter until the key is
//! pressed again. So every change is told again after a few growing delays,
//! until a newer change of the same key replaces it. A held key is told again
//! as long as it is held (see `held.rs` of input-emulation for what the
//! receiver makes of it). The receiver ignores what it already knows.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use input_event::{Event, KeyboardEvent, PointerEvent};

/// Counted from the change. The first ones make up for a single lost packet
/// before anybody notices, the last ones outlast a short gap in the network.
const DELAYS: [Duration; 5] = [
    Duration::from_millis(15),
    Duration::from_millis(40),
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(600),
];
/// Between two confirmations of a held key.
const HELD: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Input {
    Key(u32),
    Button(u32),
}

#[derive(Debug)]
struct Change {
    event: Event,
    at: Instant,
    told_again: usize,
}

impl Change {
    fn held_key(&self) -> bool {
        matches!(
            self.event,
            Event::Keyboard(KeyboardEvent::Key { state: 1.., .. })
        )
    }

    /// `None` when it has been told often enough.
    fn due(&self) -> Option<Instant> {
        let delay = match self.told_again {
            n @ 2.. if self.held_key() => DELAYS[1] + HELD * (n as u32 - 1),
            n => *DELAYS.get(n)?,
        };
        Some(self.at + delay)
    }
}

/// The changes that were sent lately, by key and button.
#[derive(Debug, Default)]
pub(crate) struct Confirmations(HashMap<Input, Change>);

impl Confirmations {
    /// `event` has been sent and changed what the peer knows.
    pub(crate) fn sent(&mut self, event: &Event, now: Instant) {
        let input = match event {
            Event::Keyboard(KeyboardEvent::Key { key, .. }) => Input::Key(*key),
            Event::Pointer(PointerEvent::Button { button, .. }) => Input::Button(*button),
            _ => return,
        };
        let change = Change {
            event: event.clone(),
            at: now,
            told_again: 0,
        };
        self.0.insert(input, change);
    }

    /// When the next one has to be told again.
    pub(crate) fn next_due(&self) -> Option<Instant> {
        self.0.values().filter_map(Change::due).min()
    }

    /// What has to be told again now, oldest change first.
    pub(crate) fn take_due(&mut self, now: Instant) -> Vec<Event> {
        let mut due = Vec::new();
        self.0.retain(|_, change| {
            if change.due().is_some_and(|due| due > now) {
                return true;
            }
            due.push((change.at, change.event.clone()));
            // After a stall one is enough for all the delays that have passed.
            while change.due().is_some_and(|due| due <= now) {
                change.told_again += 1;
            }
            change.due().is_some()
        });
        due.sort_by_key(|(at, _)| *at);
        due.into_iter().map(|(_, event)| event).collect()
    }

    /// The peer is left: it lets go of everything by itself.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn key(key: u32, state: u8) -> Event {
        Event::Keyboard(KeyboardEvent::Key {
            time: 0,
            key,
            state,
        })
    }

    fn button(button: u32, state: u32) -> Event {
        Event::Pointer(PointerEvent::Button {
            time: 0,
            button,
            state,
        })
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn a_change_is_told_again_after_each_delay_and_then_forgotten() {
        let (start, mut c) = (Instant::now(), Confirmations::default());
        assert_eq!(c.next_due(), None);
        c.sent(&key(32, 0), start);
        for delay in DELAYS {
            assert_eq!(c.next_due(), Some(start + delay));
            assert!(c.take_due(start + delay - ms(1)).is_empty());
            assert_eq!(c.take_due(start + delay), vec![key(32, 0)]);
        }
        assert_eq!(c.next_due(), None);
    }

    #[test]
    fn a_newer_change_replaces_the_older_one_of_the_same_key_only() {
        let (start, mut c) = (Instant::now(), Confirmations::default());
        c.sent(&key(32, 1), start);
        c.sent(&button(32, 1), start + ms(1));
        c.sent(&key(32, 0), start + ms(10));
        assert_eq!(c.take_due(start + ms(20)), vec![button(32, 1)]);
        assert_eq!(c.take_due(start + ms(25)), vec![key(32, 0)]);
        c.clear();
        assert_eq!(c.next_due(), None);
    }

    #[test]
    fn after_a_stall_each_change_is_told_once_in_order() {
        let (start, mut c) = (Instant::now(), Confirmations::default());
        c.sent(&key(42, 1), start);
        c.sent(&key(30, 1), start + ms(5));
        assert_eq!(c.take_due(start + ms(150)), vec![key(42, 1), key(30, 1)]);
        c.sent(&key(42, 0), start + ms(200));
        c.sent(&key(30, 0), start + ms(205));
        assert_eq!(c.take_due(start + ms(5000)), vec![key(42, 0), key(30, 0)]);
        assert_eq!(c.next_due(), None);
    }

    #[test]
    fn a_held_key_is_confirmed_until_it_is_let_go() {
        let (start, mut c) = (Instant::now(), Confirmations::default());
        c.sent(&key(32, 1), start);
        let mut before = start;
        while before < start + ms(3000) {
            let due = c.next_due().expect("still held");
            assert!(due - before <= HELD, "{:?}", due - before);
            assert_eq!(c.take_due(due), vec![key(32, 1)]);
            before = due;
        }
        c.sent(&key(32, 0), before);
        assert_eq!(c.take_due(before + ms(700)), vec![key(32, 0)]);
        assert_eq!(c.next_due(), None);
    }

    #[test]
    fn pointer_motion_is_not_told_again() {
        let mut c = Confirmations::default();
        let motion = PointerEvent::Motion {
            time: 0,
            dx: 1.,
            dy: 0.,
        };
        c.sent(&Event::Pointer(motion), Instant::now());
        assert_eq!(c.next_due(), None);
    }

    /// Types on a network that loses every pattern of the six packets of a
    /// key-up except all of them: the peer never keeps the key.
    #[test]
    fn a_peer_lets_go_of_the_key_whichever_packets_are_lost() {
        for lost in 0..(1 << (DELAYS.len() + 1)) - 1_u32 {
            let (start, mut c) = (Instant::now(), Confirmations::default());
            let mut down = HashSet::from([32]);
            let mut arrives = |n: usize, event: Event| match event {
                Event::Keyboard(KeyboardEvent::Key { key, state: 0, .. })
                    if lost & (1 << n) == 0 =>
                {
                    down.remove(&key);
                }
                _ => {}
            };
            arrives(0, key(32, 0));
            c.sent(&key(32, 0), start);
            for (n, delay) in DELAYS.into_iter().enumerate() {
                for event in c.take_due(start + delay) {
                    arrives(n + 1, event);
                }
            }
            assert!(down.is_empty(), "lost {lost:06b}");
        }
    }
}
