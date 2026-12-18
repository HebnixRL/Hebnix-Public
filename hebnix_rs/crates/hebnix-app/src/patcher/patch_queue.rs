//! The one queue every patch write waits in. Checks and reads run whenever they like; a job
//! that writes game files takes `PATCHES` first, so two never write at once, and they go in
//! the order they asked. The lock is reentrant: a job that already holds it (Live Cosmetics
//! calling the Freeplay patch, say) can take it again without waiting for itself.
//!
//! Every lock that guarded a package write (`PACKAGE_EDIT`, `UI_PATCH_LOCK` and the
//! per-feature ones) is this same queue, so they cannot be taken in opposite orders.
use std::collections::VecDeque;
use std::convert::Infallible;
use std::marker::PhantomData;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread::ThreadId;

pub struct PatchQueue {
    state: Mutex<State>,
    turn: Condvar,
}

struct State {
    owner: Option<ThreadId>,
    depth: usize,
    label: &'static str,
    /// Tickets of the jobs waiting, oldest first.
    waiting: VecDeque<u64>,
    next_ticket: u64,
}

pub static PATCHES: PatchQueue = PatchQueue::new();

const DEFAULT_LABEL: &str = "another patch";

/// Held while a job writes. Dropping it lets the next job in line start.
pub struct Turn<'a> {
    queue: &'a PatchQueue,
    // a turn belongs to the thread that took it
    _thread: PhantomData<*const ()>,
}

impl PatchQueue {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(State { owner: None, depth: 0, label: DEFAULT_LABEL, waiting: VecDeque::new(), next_ticket: 0 }),
            turn: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Wait for a turn. `label` names the job for anyone waiting behind it.
    pub fn lock_as(&self, label: &'static str) -> Turn<'_> {
        let me = std::thread::current().id();
        let mut state = self.state();
        if state.owner == Some(me) {
            state.depth += 1;
            return Turn { queue: self, _thread: PhantomData };
        }
        let ticket = state.next_ticket;
        state.next_ticket += 1;
        state.waiting.push_back(ticket);
        while state.owner.is_some() || state.waiting.front() != Some(&ticket) {
            state = self.turn.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        state.waiting.pop_front();
        state.owner = Some(me);
        state.depth = 1;
        state.label = label;
        Turn { queue: self, _thread: PhantomData }
    }

    /// The same as `lock_as` for code that still takes a lock the way a `Mutex` is taken.
    pub fn lock(&self) -> Result<Turn<'_>, Infallible> {
        Ok(self.lock_as(DEFAULT_LABEL))
    }

    /// The job writing now and how many wait behind it, when one is writing.
    pub fn running(&self) -> Option<(&'static str, usize)> {
        let state = self.state();
        state.owner.map(|_| (state.label, state.waiting.len()))
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut state = self.queue.state();
        state.depth -= 1;
        if state.depth == 0 {
            state.owner = None;
            state.label = DEFAULT_LABEL;
            self.queue.turn.notify_all();
        }
    }
}
