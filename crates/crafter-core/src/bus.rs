//! Bounded event broadcast.
//!
//! A full subscriber queue loses its oldest progress event first. If it holds only
//! events that must arrive, the queue is cleared and the subscriber is told it lagged,
//! so it reloads the full state. Nothing important is ever lost silently.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use tokio::sync::Notify;

use crate::clock::Clock;
use crate::event::{Envelope, Event};
use crate::ids::RunId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RecvError {
    /// Events were lost. Ask for `state.load`, then keep receiving.
    #[error("the subscriber fell behind and must reload state")]
    Lagged,
    #[error("the event bus is closed")]
    Closed,
}

#[derive(Default)]
struct Queue {
    events: VecDeque<Arc<Envelope>>,
    lagged: bool,
    closed: bool,
}

#[derive(Default)]
struct Subscriber {
    queue: Mutex<Queue>,
    ready: Notify,
}

struct Publisher {
    seq: u64,
    subscribers: Vec<Weak<Subscriber>>,
}

pub struct EventBus {
    clock: Arc<dyn Clock>,
    capacity: usize,
    publisher: Mutex<Publisher>,
}

/// Every critical section here leaves the data valid, so a poisoned lock is safe to use.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl EventBus {
    /// `capacity` is the queue length per subscriber and is at least 1.
    pub fn new(clock: Arc<dyn Clock>, capacity: usize) -> Self {
        Self {
            clock,
            capacity: capacity.max(1),
            publisher: Mutex::new(Publisher {
                seq: 0,
                subscribers: Vec::new(),
            }),
        }
    }

    /// Publishes to every subscriber without blocking, and returns the sequence number.
    pub fn publish(&self, run_id: Option<RunId>, event: Event) -> u64 {
        // Held while queueing, so every subscriber sees events in sequence order.
        let mut publisher = lock(&self.publisher);
        publisher.seq += 1;
        let envelope = Arc::new(Envelope {
            seq: publisher.seq,
            ts: self.clock.now(),
            run_id,
            event,
        });
        publisher.subscribers.retain(|weak| {
            let Some(subscriber) = weak.upgrade() else {
                return false;
            };
            lock(&subscriber.queue).push(self.capacity, envelope.clone());
            subscriber.ready.notify_one();
            true
        });
        publisher.seq
    }

    pub fn subscribe(&self) -> Subscription {
        let subscriber = Arc::new(Subscriber::default());
        lock(&self.publisher)
            .subscribers
            .push(Arc::downgrade(&subscriber));
        Subscription(subscriber)
    }
}

impl Drop for EventBus {
    fn drop(&mut self) {
        for subscriber in lock(&self.publisher)
            .subscribers
            .iter()
            .filter_map(Weak::upgrade)
        {
            lock(&subscriber.queue).closed = true;
            subscriber.ready.notify_one();
        }
    }
}

impl Queue {
    fn push(&mut self, capacity: usize, envelope: Arc<Envelope>) {
        if self.events.len() >= capacity {
            if let Some(oldest) = self.events.iter().position(|e| e.event.is_progress()) {
                self.events.remove(oldest);
            } else if envelope.event.is_progress() {
                return;
            } else {
                self.events.clear();
                self.lagged = true;
            }
        }
        self.events.push_back(envelope);
    }
}

pub struct Subscription(Arc<Subscriber>);

impl Subscription {
    /// Waits for the next event. Safe to cancel.
    pub async fn recv(&mut self) -> Result<Arc<Envelope>, RecvError> {
        loop {
            if let Some(result) = self.try_recv() {
                return result;
            }
            self.0.ready.notified().await;
        }
    }

    /// The next event if one is ready.
    pub fn try_recv(&mut self) -> Option<Result<Arc<Envelope>, RecvError>> {
        let mut queue = lock(&self.0.queue);
        if std::mem::take(&mut queue.lagged) {
            return Some(Err(RecvError::Lagged));
        }
        match queue.events.pop_front() {
            Some(envelope) => Some(Ok(envelope)),
            None if queue.closed => Some(Err(RecvError::Closed)),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SystemClock;

    fn bus(capacity: usize) -> EventBus {
        EventBus::new(Arc::new(SystemClock), capacity)
    }

    fn decision(halted: bool) -> Event {
        Event::Halt { halted }
    }

    fn progress() -> Event {
        Event::UsageUpdate(Default::default())
    }

    fn drain(sub: &mut Subscription) -> Vec<Result<u64, RecvError>> {
        std::iter::from_fn(|| sub.try_recv())
            .map(|r| r.map(|e| e.seq))
            .collect()
    }

    #[test]
    fn every_subscriber_sees_events_in_order() {
        let bus = bus(8);
        let (mut a, mut b) = (bus.subscribe(), bus.subscribe());
        for _ in 0..3 {
            bus.publish(None, decision(true));
        }
        assert_eq!(drain(&mut a), [Ok(1), Ok(2), Ok(3)]);
        assert_eq!(drain(&mut b), [Ok(1), Ok(2), Ok(3)]);
    }

    #[test]
    fn a_full_queue_drops_the_oldest_progress_event_first() {
        let bus = bus(3);
        let mut sub = bus.subscribe();
        bus.publish(None, decision(true)); // 1
        bus.publish(None, progress()); // 2
        bus.publish(None, progress()); // 3
        bus.publish(None, decision(false)); // 4 pushes out 2
        bus.publish(None, decision(true)); // 5 pushes out 3
        bus.publish(None, progress()); // 6 has no room
        assert_eq!(drain(&mut sub), [Ok(1), Ok(4), Ok(5)]);
    }

    #[test]
    fn losing_a_decision_is_always_reported() {
        let bus = bus(2);
        let mut sub = bus.subscribe();
        for _ in 0..3 {
            bus.publish(None, decision(true));
        }
        assert_eq!(drain(&mut sub), [Err(RecvError::Lagged), Ok(3)]);
    }

    #[tokio::test]
    async fn recv_wakes_for_events_and_for_close() {
        let bus = bus(2);
        let mut sub = bus.subscribe();
        let waiting = tokio::spawn(async move {
            let first = sub.recv().await.map(|e| e.seq);
            (first, sub.recv().await.map(|e| e.seq))
        });
        tokio::task::yield_now().await;
        bus.publish(None, decision(true));
        drop(bus);
        assert_eq!(waiting.await.unwrap(), (Ok(1), Err(RecvError::Closed)));
    }
}
