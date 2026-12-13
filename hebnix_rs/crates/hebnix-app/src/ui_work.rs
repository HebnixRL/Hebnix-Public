//! Limit background event handling so bursts leave time for input and painting.
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use std::time::{Duration, Instant};

/// Publish the command before waking its UI-thread consumer. A native wake is
/// needed even if an earlier egui repaint is still pending/coalesced.
pub fn send_control<T>(tx: &Sender<T>, ctx: &egui::Context, message: T) -> bool {
    if tx.send(message).is_err() {
        return false;
    }
    crate::window_state::wake_ui(ctx);
    true
}

/// Deliver toggles directly, as in the original hotkey path.
pub fn send_toggle_control<T>(tx: &Sender<T>, ctx: &egui::Context, message: T) -> bool {
    if tx.send(message).is_err() {
        return false;
    }
    crate::window_state::wake_for_visibility(ctx);
    true
}

pub fn priority_messages<T>(
    priority: &Receiver<T>,
    rx: &Receiver<T>,
    ctx: &egui::Context,
) -> impl Iterator<Item = T> + use<T> {
    message_batch(rx, Some(priority), ctx)
}

fn message_batch<T>(
    rx: &Receiver<T>,
    priority: Option<&Receiver<T>>,
    ctx: &egui::Context,
) -> impl Iterator<Item = T> + use<T> {
    let rx = rx.clone();
    let priority = priority.cloned();
    let ctx = ctx.clone();
    let start = Instant::now();
    let mut remaining = 128;
    std::iter::from_fn(move || {
        // Visibility and tray commands have their own bounded producer. They
        // must not be deferred by the background queue's two-millisecond budget.
        if let Some(message) = priority.as_ref().and_then(|rx| rx.try_recv().ok()) {
            return Some(message);
        }
        // Check before receiving: stopping a frame must not discard the next event.
        if remaining == 0 || start.elapsed() >= Duration::from_millis(2) {
            if !rx.is_empty() || priority.as_ref().is_some_and(|rx| !rx.is_empty()) {
                ctx.request_repaint();
            }
            return None;
        }
        remaining -= 1;
        rx.try_recv().ok()
    })
}
