//! Read-only inventory snapshots from the selected local Rocket League save.
use crossbeam_channel::{Receiver, unbounded};
use eframe::egui;
use hebnix_sdk::save_file::{self, SaveAccount, SaveData};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

pub type OwnedPaints = HashMap<i64, BTreeSet<i64>>;

#[derive(Clone, Default)]
struct OwnedProducts {
    ids: HashSet<i64>,
    paints: OwnedPaints,
}

#[derive(Clone, Default)]
struct AccountInventory {
    products: OwnedProducts,
    titles: HashSet<String>,
}
struct InventoryBatch {
    accounts: Vec<SaveAccount>,
    default_path: PathBuf,
    snapshots: HashMap<PathBuf, Result<AccountInventory, String>>,
}
fn load_account_inventory(path: &Path) -> Result<AccountInventory, String> {
    let save = save_file::load(path, true).map_err(|e| format!("Could not read inventory: {e}"))?;
    Ok(AccountInventory {
        products: owned_products(&save)?,
        titles: save.owned_title_ids()?.into_iter().map(|id| id.to_ascii_lowercase()).collect(),
    })
}

fn owned_products(save: &SaveData) -> Result<OwnedProducts, String> {
    if !save
        .raw_properties
        .get("OnlineProducts")
        .is_some_and(serde_json::Value::is_array)
    {
        return Err("This save does not contain a supported inventory.".into());
    }
    for reference in save.raw_properties["OnlineProducts"].as_array().unwrap() {
        let object = reference
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| save.objects.get(index))
            .ok_or("This save contains an invalid inventory reference.")?;
        if object["__type"] != "TAGame.OnlineProduct_TA" {
            return Err("This save contains an unsupported inventory entry.".into());
        }
    }
    let mut products = OwnedProducts::default();
    for product in save
        .inventory()
        .into_iter()
        .filter(|product| product.product_id > 0)
    {
        let blueprint=product.attributes.as_array().into_iter().flatten().any(|attribute| {
            let attribute=attribute.as_u64().and_then(|index|save.objects.get(index as usize)).unwrap_or(attribute);
            attribute["__type"]=="TAGame.ProductAttribute_Blueprint_TA"
        });
        if blueprint { continue; }
        products.ids.insert(product.product_id);
        for attribute in product.attributes.as_array().into_iter().flatten() {
            let attribute = if attribute.is_object() {
                attribute
            } else {
                attribute
                    .as_u64()
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| save.objects.get(index))
                    .ok_or("Invalid saved product attribute reference.")?
            };
            if attribute["__type"] == "TAGame.ProductAttribute_Painted_TA"
                && let Some(paint) = attribute["PaintID"].as_i64().filter(|&id| id > 0)
            {
                products
                    .paints
                    .entry(product.product_id)
                    .or_default()
                    .insert(paint);
            }
        }
    }
    Ok(products)
}

fn selected_account_path(accounts: &[SaveAccount], selected: Option<&Path>) -> Option<PathBuf> {
    let selected_id = selected
        .and_then(Path::file_stem)
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.split('_').next());
    accounts
        .iter()
        .find(|account| selected_id.is_some_and(|id| account.account_id.eq_ignore_ascii_case(id)))
        // SDK discovery orders accounts by their newest save, including rotations.
        .or_else(|| accounts.first())
        .map(|account| account.path.clone())
}

fn primary_account_from_log_line(line:&str)->Option<String> {
    if !line.contains("SaveGame: Load Player.ControllerId=(0)") {return None}
    let path=line.split_once("SaveFileName=(")?.1.split(')').next()?;
    let file=path.rsplit(['\\','/']).next()?;
    let stem=file.strip_suffix(".save")?.split('_').next()?;
    (!stem.is_empty()).then(||stem.to_owned())
}
fn last_launched_account()->Option<String> {
    use std::io::{BufRead,BufReader,Read};
    let log=hebnix_sdk::utils::paths::documents_dir()?.join("My Games/Rocket League/TAGame/Logs/Launch.log");
    let file=std::fs::File::open(log).ok()?;
    BufReader::new(file.take(4*1024*1024)).lines().map_while(Result::ok)
        .filter_map(|line|primary_account_from_log_line(&line)).last()
}

#[derive(Default)]
pub struct OwnedInventory {
    pub ids: HashSet<i64>,
    pub paints: OwnedPaints,
    pub title_ids: HashSet<String>,
    spawned: Vec<serde_json::Value>,
    spawned_result: Option<Receiver<Result<Vec<serde_json::Value>, String>>>,
    next_spawned_refresh: Option<std::time::Instant>,
    accounts: Vec<SaveAccount>,
    selected: Option<PathBuf>,
    result: Option<Receiver<Result<InventoryBatch, String>>>,
    snapshots: HashMap<PathBuf, Result<AccountInventory, String>>,
    error: Option<String>,
    initial_refresh_attempted: bool,
    game_was_running: bool,
    launch_watch_until: Option<std::time::Instant>,
    next_account_probe: Option<std::time::Instant>,
    account_probe: Option<Receiver<Option<String>>>,
    /// The modern header's quick settings hold the account picker, so pages leave it out.
    pub(crate) in_header: bool,
}

impl OwnedInventory {


    fn refresh(&mut self, ctx: &egui::Context) {
        // Consume the one automatic load even if it fails or returns no items.
        self.initial_refresh_attempted = true;
        if self.result.is_some() {
            return;
        }
        let selected = self.selected.clone();
        let (tx, rx) = unbounded();
        self.result = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let accounts = save_file::find_save_accounts(None);
                let logged=selected.is_none().then(last_launched_account).flatten();
                let preferred=logged.as_ref().and_then(|id|accounts.iter().find(|account|account.account_id.eq_ignore_ascii_case(id))).map(|account|account.path.as_path());
                let path = selected_account_path(&accounts, selected.as_deref().or(preferred))
                    .ok_or("No Rocket League account save was found in the detected save folder.")?;
                // Decode every discovered account once in the background. Switching
                // accounts then only copies a cached inventory, never reads a save.
                let snapshots = accounts.iter().map(|account| {
                    (account.path.clone(), load_account_inventory(&account.path))
                }).collect();
                Ok(InventoryBatch { accounts, default_path: path, snapshots })
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.in_header {
            self.poll(ui.ctx());
            return;
        }
        self.show_with_actions(ui, |_| {});
    }

    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.spawned_result.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.spawned_result = None;
            self.next_spawned_refresh = Some(std::time::Instant::now() + std::time::Duration::from_secs(1));
            if let Ok(items) = result {
                self.spawned = items;
                self.apply_cached_selection();
            }
        }
        if self.spawned_result.is_none() && self.next_spawned_refresh.is_none_or(|next| std::time::Instant::now() >= next) {
            let (tx, rx) = unbounded();
            self.spawned_result = Some(rx);
            let base = crate::config::base_dir();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::item_cleanup::Cleaner::new(&base).spawned_items());
                ctx.request_repaint();
            });
        }
        if !self.initial_refresh_attempted {
            self.refresh(ctx);
        }
        if let Some(result) = self.result.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.result = None;
            match result {
                Ok(batch) => {
                    // A manual selection made during refresh takes priority over
                    // the account that was selected when the worker began.
                    let path = if self.selected.is_none() { batch.default_path } else {
                        selected_account_path(&batch.accounts, self.selected.as_deref()).unwrap_or(batch.default_path)
                    };
                    self.accounts = batch.accounts;
                    self.snapshots = batch.snapshots;
                    self.selected = Some(path);
                    self.apply_cached_selection();
                }
                Err(error) => self.error = Some(error),
            }
        }
    }

    pub(crate) fn web_snapshot(&self) -> serde_json::Value {
        let accounts: Vec<_> = self.accounts.iter().map(|account| {
            serde_json::json!({
                "id": account.account_id,
                "label": account.display_name,
                "selected": self.selected.as_ref() == Some(&account.path),
            })
        }).collect();
        serde_json::json!({
            "accounts": accounts,
            "loading": self.result.is_some(),
            "error": self.error,
        })
    }

    pub(crate) fn show_account_picker(&mut self, ui: &mut egui::Ui) -> Option<String> {
        self.poll(ui.ctx());
        let selected = self.accounts.iter().find(|account| Some(&account.path) == self.selected.as_ref())
            .map(|account| account.display_name.clone()).unwrap_or_else(|| "Latest local save".to_owned());
        let mut next = None;
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.label("Account:");
            if ui.add_enabled(self.result.is_none(), egui::Button::new("↻")).on_hover_text("Refresh save").clicked() {
                refresh = true;
            }
            if self.result.is_some() {
                ui.spinner();
            }
        });
        // an inline list: a ComboBox popup inside the Settings menu counts as an outside click and closes it
        if self.accounts.is_empty() { ui.weak(&selected); }
        for account in &self.accounts {
            if ui.selectable_label(Some(&account.path) == self.selected.as_ref(), &account.display_name).clicked() {
                next = Some(account.account_id.clone());
            }
        }
        if let Some(error) = &self.error {
            ui.weak(error);
        }
        if refresh { self.refresh(ui.ctx()); }
        #[cfg(windows)]
        if let Some(id) = next.as_ref() {
            self.refresh_web(ui.ctx(), Some(id));
        }
        next
    }

    pub(crate) fn follow_game_account(&mut self,ctx:&egui::Context,running:bool) {
        use std::time::{Instant,Duration};
        let now=Instant::now();
        if running && !self.game_was_running {self.launch_watch_until=Some(now+Duration::from_secs(45));self.next_account_probe=Some(now);}
        self.game_was_running=running;
        if !running {self.launch_watch_until=None;}
        if let Some(result)=self.account_probe.as_ref().and_then(|rx|rx.try_recv().ok()) {
            self.account_probe=None;
            if let Some(id)=result && self.result.is_none() && self.launch_watch_until.is_some() {
                if let Some(path)=self.accounts.iter().find(|account|account.account_id.eq_ignore_ascii_case(&id)).map(|account|account.path.clone()) {
                    if self.selected.as_ref()!=Some(&path) {self.selected=Some(path);self.apply_cached_selection();self.refresh(ctx);}
                }
            }
        }
        if self.launch_watch_until.is_some_and(|until|now<until) && self.account_probe.is_none() && self.next_account_probe.is_none_or(|next|now>=next) {
            self.next_account_probe=Some(now+Duration::from_secs(2));
            let(tx,rx)=unbounded();self.account_probe=Some(rx);let ctx=ctx.clone();
            std::thread::spawn(move||{let _=tx.send(last_launched_account());ctx.request_repaint();});
        }
    }

    pub(crate) fn selected_save(&self) -> Option<&std::path::Path> { self.selected.as_deref() }

    pub(crate) fn selected_account_id(&self) -> Option<&str> {
        self.accounts.iter().find(|account| Some(&account.path) == self.selected.as_ref()).map(|account| account.account_id.as_str())
    }

    fn account_scope(id: &str) -> Option<String> {
        if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            Some(format!("Epic|{}|0", id.to_ascii_lowercase()))
        } else if (10..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) {
            Some(format!("Steam|{id}|0"))
        } else { None }
    }

    pub(crate) fn selected_account_scope(&self) -> Option<String> {
        Self::account_scope(self.selected_account_id()?)
    }

    /// Select the account the running game reports, so Spawn works without picking it by hand.
    pub(crate) fn select_scope(&mut self, scope: &str) -> bool {
        let Some(path) = self.accounts.iter().find(|a| Self::account_scope(&a.account_id).as_deref() == Some(scope)).map(|a| a.path.clone()) else { return false; };
        self.launch_watch_until = None;
        self.selected = Some(path);
        self.apply_cached_selection();
        true
    }

    fn apply_cached_selection(&mut self) {
        match self.selected.as_ref().and_then(|path| self.snapshots.get(path)) {
            Some(Ok(snapshot)) => {
                self.ids.clone_from(&snapshot.products.ids);
                self.paints.clone_from(&snapshot.products.paints);
                self.title_ids.clone_from(&snapshot.titles);
                self.error = None;
            }
            snapshot => {
                self.ids.clear();
                self.paints.clear();
                self.title_ids.clear();
                self.error = snapshot.and_then(|result| result.as_ref().err()).cloned();
            }
        }
        let scope = self.selected.as_ref().and_then(|path| path.file_stem()).and_then(|s| s.to_str())
            .and_then(|s| s.split('_').next()).and_then(Self::account_scope);
        if let Some(scope) = scope {
            for item in &self.spawned {
                if item["account"].as_str() != Some(scope.as_str()) || item["pending"] == true
                    || item["delivery_error"].as_str().is_some_and(|error| !error.is_empty()) { continue; }
                let Some(product) = item["product"].as_i64().filter(|id| *id > 0) else { continue; };
                self.ids.insert(product);
                if let Some(paint) = item["paint"].as_i64().filter(|id| *id > 0) {
                    self.paints.entry(product).or_default().insert(paint);
                }
                if let Some(title) = item["title_id"].as_str() { self.title_ids.insert(title.to_ascii_lowercase()); }
            }
        }
    }

    pub(crate) fn refresh_web(&mut self, ctx: &egui::Context, account: Option<&str>) {
        if let Some(id) = account {
            let Some(account) = self.accounts.iter().find(|account| account.account_id.eq_ignore_ascii_case(id)) else { return; };
            self.launch_watch_until = None;
            self.selected = Some(account.path.clone());
            self.apply_cached_selection();
            ctx.request_repaint();
        } else {
            self.refresh(ctx);
        }
    }

    pub fn show_with_actions(&mut self, ui: &mut egui::Ui, actions: impl FnOnce(&mut egui::Ui)) {
        self.poll(ui.ctx());
        if self.in_header {
            ui.horizontal_wrapped(actions);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Owned items from the active account");
            let name = self
                .accounts
                .iter()
                .find(|account| Some(&account.path) == self.selected.as_ref())
                .map(|account| account.display_name.as_str())
                .unwrap_or("Latest local account");
            ui.weak(name);
            let refresh = ui
                .add_enabled(
                    self.result.is_none(),
                    egui::Button::new("Refresh owned items"),
                )
                .clicked();
            if refresh {
                self.refresh(ui.ctx());
            }
            if self.result.is_some() {
                ui.spinner();
            }
            actions(ui);
        });
        if let Some(error) = &self.error {
            ui.weak(error);
        }
    }
}
