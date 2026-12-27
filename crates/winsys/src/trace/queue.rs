//! The way from Windows' thread to the one that reads the reports. Not more of them wait than
//! fit into a fixed room: a program that makes things faster than they can be read must
//! not use up the memory. The rest counts as lost.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use residue_core::trace::{Change, Event};

/// Bytes. Busy setups stay far below.
const ROOM: usize = 64 * 1024 * 1024;

#[derive(Default)]
struct Waiting {
    bytes: AtomicUsize,
    lost: AtomicU32,
}

pub struct Outbox {
    to: Sender<Event>,
    waiting: Arc<Waiting>,
}

pub struct Inbox {
    from: Receiver<Event>,
    waiting: Arc<Waiting>,
}

pub fn queue() -> (Outbox, Inbox) {
    let (to, from) = channel();
    let waiting = Arc::new(Waiting::default());
    let out = Outbox {
        to,
        waiting: waiting.clone(),
    };
    (out, Inbox { from, waiting })
}

/// About how much memory a report takes.
fn size(e: &Event) -> usize {
    let text = match &e.change {
        Change::Started { image, .. } => image.len(),
        Change::Ended => 0,
        Change::Created { path, .. } | Change::Deleted { path } => path.len(),
        Change::Renamed { from, to } => from.as_ref().map_or(0, String::len) + to.len(),
        Change::KeyCreated { key } | Change::KeyDeleted { key } | Change::KeyReopened { key } => {
            key.path.len()
        }
        Change::KeyEnd { end, .. } => end.len(),
    };
    size_of::<Event>() + text + e.person.as_ref().map_or(0, String::len)
}

impl Outbox {
    pub(super) fn send(&self, e: Event) {
        let size = size(&e);
        if self.waiting.bytes.load(Relaxed) + size > ROOM {
            self.waiting.lost.fetch_add(1, Relaxed);
            return;
        }
        self.waiting.bytes.fetch_add(size, Relaxed);
        // Nobody reads any more: then nobody misses it either.
        let _ = self.to.send(e);
    }

    pub(super) fn lost(&self) -> impl Fn() -> u32 + Send + Sync {
        let waiting = self.waiting.clone();
        move || waiting.lost.load(Relaxed)
    }
}

impl Inbox {
    fn out(&self, e: Event) -> Event {
        self.waiting.bytes.fetch_sub(size(&e), Relaxed);
        e
    }

    pub fn recv_timeout(&self, time: Duration) -> Result<Event, RecvTimeoutError> {
        self.from.recv_timeout(time).map(|e| self.out(e))
    }

    /// Everything that waits now.
    pub fn try_iter(&self) -> impl Iterator<Item = Event> + '_ {
        self.from.try_iter().map(|e| self.out(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_doesnt_fit_counts_as_lost() {
        let (out, news) = queue();
        let lost = out.lost();
        let long = || {
            let path = "x".repeat(ROOM / 10);
            Event::new(1, Change::Deleted { path })
        };
        (0..12).for_each(|_| out.send(long()));
        assert_eq!(lost(), 3);
        assert_eq!(news.try_iter().count(), 9);
        // There is room again.
        out.send(long());
        assert!(news.recv_timeout(Duration::ZERO).is_ok());
        assert_eq!((lost(), news.waiting.bytes.load(Relaxed)), (3, 0));
    }
}
