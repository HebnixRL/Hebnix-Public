//! One progress card for patching, without each patch reporting by hand.
//! Packing and writing a game package are the slow steps every patch shares,
//! so they report here. The bar creeps forward with each step and the card
//! closes once nothing more happens. The fraction is not a time estimate.
use std::cell::Cell;
use std::sync::Mutex;
use std::time::Duration;

const KEY: &str = "patching";

struct Job {
    label: String,
    fraction: f32,
    generation: u64,
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);

thread_local! {
    static MUTED: Cell<bool> = const { Cell::new(false) };
}

/// The running patch for the dashboard: how far along, and the step.
pub fn current() -> Option<(f32, String)> {
    JOB.lock().ok().and_then(|s| s.as_ref().map(|j| (j.fraction, j.label.clone())))
}

/// Keep this thread off the shared card. Live cosmetics has its own.
pub fn mute_this_thread() {
    MUTED.with(|m| m.set(true));
}

/// A step that has no more steps after it, like the write at the end.
pub fn finishing(label: &str) {
    step(label, Duration::from_secs(3));
}

/// A step more work follows; the card stays up while it runs.
pub fn working(label: &str) {
    step(label, Duration::from_secs(25));
}

fn step(label: &str, quiet: Duration) {
    if MUTED.with(Cell::get) {
        return;
    }
    let (fraction, generation) = {
        let Ok(mut slot) = JOB.lock() else { return };
        let job = slot.get_or_insert(Job { label: String::new(), fraction: 0.05, generation: 0 });
        job.fraction += (0.92 - job.fraction) * 0.4;
        job.generation += 1;
        job.label = format!("Patching: {label}");
        (job.fraction, job.generation)
    };
    crate::toast::report(KEY, &format!("Patching: {label}"), Some(fraction), false);
    let label = label.to_string();
    std::thread::spawn(move || {
        // repeat the card while a long step runs, or it expires for lack of news
        let mut waited = Duration::ZERO;
        while waited < quiet {
            let tick = Duration::from_secs(5).min(quiet - waited);
            std::thread::sleep(tick);
            waited += tick;
            let current = JOB.lock().ok().and_then(|s| s.as_ref().map(|j| (j.generation, j.fraction)));
            match current {
                Some((g, f)) if g == generation => {
                    if waited < quiet {
                        crate::toast::report(KEY, &format!("Patching: {label}"), Some(f), false);
                    }
                }
                _ => return, // a newer step took over, or the job is over
            }
        }
        if let Ok(mut slot) = JOB.lock() {
            if slot.as_ref().is_some_and(|j| j.generation == generation) {
                *slot = None;
                crate::toast::report(KEY, "", None, true);
            }
        }
    });
}
