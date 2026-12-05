use super::{abc, movie, run};
use crossbeam_channel::{Receiver, TryRecvError, unbounded};
use eframe::egui;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct RankPick {
    pub playlist: u8,
    pub tier: u8,
    pub division: u8,
    pub mmr: usize,
    pub players: u8,
}

fn apply(base: &Path, cooked: &Path, picks: &[RankPick]) -> Result<String, String> {
    if picks.is_empty() {
        return run(base, cooked, true, None, None, None);
    }
    if picks
        .iter()
        .any(|pick| pick.tier > 22 || pick.division > 3 || !(100..=9999).contains(&pick.mmr))
    {
        return Err("Choose a valid rank, division and MMR between 100 and 9999.".into());
    }
    run(
        base,
        cooked,
        true,
        Some(&|raw| movie::rewrite(raw, &|data| abc::patch_ranks(data, picks))),
        None,
        Some(picks),
    )
}

#[derive(Default)]
pub struct RankPatchState {
    result: Option<Receiver<Result<String, String>>>,
    pub status: String,
}

impl RankPatchState {
    pub fn busy(&self) -> bool {
        self.result.is_some()
    }

    pub fn poll(&mut self) -> bool {
        let Some(receiver) = &self.result else {
            return false;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("Rank patch worker stopped.".into()),
        };
        self.result = None;
        let applied = result.is_ok();
        self.status = result.unwrap_or_else(|error| format!("Rank patch failed: {error}"));
        applied
    }

    pub fn start(
        &mut self,
        base: PathBuf,
        cooked: PathBuf,
        picks: Vec<RankPick>,
        ctx: egui::Context,
    ) {
        if self.busy() {
            return;
        }
        let (tx, rx) = unbounded();
        self.result = Some(rx);
        self.status = "Preparing rank UI packages…".into();
        std::thread::spawn(move || {
            let _ = tx.send(apply(&base, &cooked, &picks));
            ctx.request_repaint();
        });
    }
}
