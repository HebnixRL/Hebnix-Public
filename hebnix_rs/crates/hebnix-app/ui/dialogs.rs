use super::{HebnixApp, PluginsSubTab, StatsApiNotice, Tab, WebPortNotice, t, t_args};
use eframe::egui;
use serde_json::{Value, json};

fn prompt(id: &str, title: String, lines: Vec<String>, buttons: &[(&str, String, bool)]) -> Value {
    let buttons = buttons
        .iter()
        .map(|(key, label, close)| {
            json!({
                "key": key, "label": label, "close": close,
            })
        })
        .collect::<Vec<_>>();
    json!({"id": id, "title": title, "lines": lines, "buttons": buttons})
}

impl HebnixApp {
    pub(super) fn show_global_dialog(&mut self, ctx: &egui::Context) {
        if self.hidden || self.modern_navigation.is_none() {
            return;
        }
        let dialog = self.global_dialog();
        if self.egui_shell() {
            if let Some(dialog) = &dialog {
                self.show_egui_dialog(ctx, dialog);
            }
            return;
        }
        // a plugin zip picked from the web dialog arrives on a later frame
        if dialog.as_ref().is_some_and(|dialog| dialog["id"] == "install-plugin") && crate::file_pick::ready("ui/dialogs:531") {
            self.handle_global_dialog("install-plugin", "zip", ctx);
            ctx.request_repaint();
            return;
        }
        if let Some(navigation) = &mut self.modern_navigation
            && let Err(error) = navigation.show_dialog(ctx, dialog.as_ref())
        {
            tracing::warn!(%error, "could not display Wry dialog");
        }
    }

    /// The web dialog drawn as an egui modal: title, lines, error, progress, toggle, buttons.
    pub(super) fn show_egui_dialog(&mut self, ctx: &egui::Context, data: &Value) {
        let id = data["id"].as_str().unwrap_or_default().to_owned();
        let buttons: Vec<(String, String)> = data["buttons"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|button| {
                (
                    button["key"].as_str().unwrap_or_default().to_owned(),
                    button["label"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        let mut pressed = None;
        let screen = ctx.viewport_rect();
        // an egui Modal, so anything that pops up inside the card opens above it
        egui::Modal::new(egui::Id::new("global_dialog"))
            .backdrop_color(egui::Color32::from_black_alpha(150))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                {
                    ui.set_width(420.0f32.min(screen.width() - 40.0));
                    ui.label(egui::RichText::new(data["title"].as_str().unwrap_or_default()).size(18.0).strong());
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical().max_height(screen.height() * 0.5).auto_shrink([true, true]).show(ui, |ui| {
                        for line in data["lines"].as_array().into_iter().flatten() {
                            let text = line.as_str().or_else(|| line["text"].as_str()).unwrap_or_default();
                            match line["author"].as_str() {
                                Some(login) => {
                                    ui.horizontal_wrapped(|ui| {
                                        crate::update::avatar(ui, login);
                                        ui.add(egui::Label::new(text).wrap());
                                    });
                                }
                                None => {
                                    ui.add(egui::Label::new(text).wrap());
                                }
                            }
                            ui.add_space(4.0);
                        }
                    });
                    if let Some(error) = data["error"].as_str() {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    if let Some(progress) = data.get("progress").filter(|progress| progress.is_object()) {
                        let total = progress["total"].as_f64().unwrap_or(0.0);
                        let bar = if total > 0.0 {
                            egui::ProgressBar::new((progress["value"].as_f64().unwrap_or(0.0) / total) as f32)
                        } else {
                            egui::ProgressBar::new(0.0).animate(true)
                        };
                        ui.add(bar);
                        ctx.request_repaint();
                    }
                    if let Some(toggle) = data.get("toggle").filter(|toggle| toggle.is_object()) {
                        let mut checked = toggle["checked"].as_bool().unwrap_or(false);
                        if ui.checkbox(&mut checked, toggle["label"].as_str().unwrap_or_default()).changed() {
                            pressed = Some(if checked { "on" } else { "off" }.to_owned());
                        }
                    }
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        for (key, label) in buttons.iter().rev() {
                            let button = if key == "primary" {
                                egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
                                    .fill(ui.visuals().hyperlink_color.gamma_multiply(0.85))
                            } else {
                                egui::Button::new(label)
                            };
                            if ui.add(button).clicked() {
                                pressed = Some(key.clone());
                            }
                        }
                    });
                }
            });
        if pressed.is_none() && ctx.input(|input| input.key_pressed(egui::Key::Escape))
            && buttons.iter().any(|(key, _)| key == "dismiss")
        {
            pressed = Some("dismiss".to_owned());
        }
        // a plugin zip picked from this dialog arrives on a later frame
        if pressed.is_none() && id == "install-plugin" && crate::file_pick::ready("ui/dialogs:531") {
            pressed = Some("zip".to_owned());
        }
        if let Some(key) = pressed {
            self.handle_global_dialog(&id, &key, ctx);
        }
    }

    fn global_dialog(&self) -> Option<Value> {
        let close = || ("dismiss", t("tray-close"), true);
        let ok = || ("dismiss", t("btn-ok"), true);
        let cancel = || ("dismiss", t("spawner-enable-prompt-cancel"), true);
        if let Some(info) = &self.update_info {
            let buttons = [("primary", t("update-button"), false)];
            let mut model = prompt(
                "update",
                t("update-required-title"),
                vec![
                    t_args(
                        "update-required-heading",
                        &[("version", info.version.as_str().into())],
                    ),
                    t("update-locked-note"),
                ],
                if self.update_downloading {
                    &[]
                } else {
                    &buttons
                },
            );
            model["error"] = json!(self.update_error);
            if self.update_downloading {
                let progress = self
                    .update_progress
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                model["progress"] = json!({"label": t("update-downloading"), "value": progress.downloaded, "total": progress.total});
                model["lines"]
                    .as_array_mut()?
                    .push(json!(if progress.ready {
                        t("update-restarting")
                    } else {
                        format!(
                            "{} · {:.1} MB",
                            t("update-downloading"),
                            progress.downloaded as f64 / 1048576.0
                        )
                    }));
            }
            return Some(model);
        }
        if let Some(dialog) = self.edition_dialog() {
            return Some(dialog);
        }
        if self.maintenance_running {
            return Some(prompt(
                "maintenance",
                t("maintenance-tab"),
                vec![t("maintenance-working")],
                &[],
            ));
        }
        if self.recovery_running() {
            return Some(prompt(
                "game-recovery",
                t("game-update-title"),
                self.web_recovery_status(),
                &[],
            ));
        }
        if let Some(notice) = self.statsapi_notice {
            let message = match notice {
                StatsApiNotice::NotConfigured => "Rocket League’s StatsAPI is missing. Set PacketSendRate to 20 to receive match data.".to_owned(),
                StatsApiNotice::TooLow(rate) => format!("PacketSendRate is {rate}. Hebnix requires a higher rate. Set it to 20."),
                StatsApiNotice::BelowTarget(rate) => format!("PacketSendRate is {rate}. Set it to 20 for more frequent plugin updates."),
                StatsApiNotice::AboveTarget(rate) => format!("PacketSendRate is {rate}. The recommended value is 20."),
            };
            let dismiss = if notice.blocking() {
                t("statsapi-notice-quit-hebnix")
            } else {
                t("statsapi-notice-proceed")
            };
            let mut model = prompt(
                "statsapi",
                t("statsapi-notice-statsapi-configuration"),
                vec![message],
                &[
                    ("primary", t("statsapi-notice-set-20"), false),
                    ("dismiss", dismiss, true),
                ],
            );
            model["error"] = json!(self.statsapi_apply_error);
            return Some(model);
        }
        if let Some(notice) = self.web_port_notice {
            let message = match notice {
                WebPortNotice::NotConfigured => {
                    "WebPort is missing from DefaultStatsAPI.ini. The standard port is 49124."
                        .to_owned()
                }
                WebPortNotice::InvalidPort(port) => {
                    format!("WebPort is set to {port}. The standard port is 49124.")
                }
            };
            return Some(prompt(
                "web-port",
                t("web-port-notice-webport-configuration"),
                vec![message],
                &[
                    ("primary", t("web-port-notice-set-49124"), true),
                    ("dismiss", t("web-port-notice-dismiss"), true),
                ],
            ));
        }
        if self.admin_prompt_open || self.colour_admin_prompt_open {
            let (id, body) = if self.admin_prompt_open {
                ("admin", t("admin-prompt-this-action-requires-hebnix-to-be"))
            } else {
                (
                    "colour-admin",
                    t("colour-admin-prompt-windows-denied-write-access-to-tagame"),
                )
            };
            return Some(prompt(
                id,
                t("admin-prompt-administrator-required"),
                vec![body],
                &[
                    (
                        "primary",
                        t("colour-admin-prompt-restart-as-administrator"),
                        true,
                    ),
                    cancel(),
                ],
            ));
        }
        if self.item_action_prompt_open {
            return Some(prompt(
                "close-game",
                t("item-action-prompt-rocket-league-is-open"),
                vec![t("item-action-prompt-rocket-league-must-be-closed-to")],
                &[
                    ("primary", t("item-action-prompt-quit-rocket-league"), true),
                    ("dismiss", t("item-action-prompt-close-prompt"), true),
                ],
            ));
        }
        if let Some(error) = &self.console.patch_error {
            let mut buttons = Vec::new();
            if error.fixable {
                buttons.push(("primary", "How to fix / Troubleshooting guide".to_string(), true));
            }
            buttons.push(ok());
            return Some(prompt("patch-error", "Hebnix".into(), vec![error.text.clone()], &buttons));
        }
        // asked every frame, and each answer reads the item files again
        static ITEMS: std::sync::Mutex<Option<(std::time::Instant, crate::item_cleanup::ItemStatus)>> = std::sync::Mutex::new(None);
        let mut known = ITEMS.lock().unwrap_or_else(|error| error.into_inner());
        if known.as_ref().is_none_or(|(at, _)| at.elapsed() >= std::time::Duration::from_millis(250)) {
            *known = Some((std::time::Instant::now(), self.spoofer_mgr.item_status()));
        }
        let items = known.as_ref().map(|(_, items)| items.clone())?;
        drop(known);
        if items.clearing && !self.item_clear_prompt_dismissed {
            let mut model = prompt("clear-items", "Clear Items".into(), vec![
                "Removes tracked instances from the most recently saved Rocket League account’s inventory, equipped loadouts and rotating save copies. Hebnix backs up the original saves first.".into(),
                "Close Rocket League and Item Spawner before removing tracked items.".into(), items.text.to_string(),
            ], &[("primary", "Check Again".into(), false), ("dismiss", if items.can_cancel { "Cancel" } else { "Dismiss" }.into(), !items.can_cancel)]);
            model["error"] = json!(self.item_clear_error);
            return Some(model);
        }
        if self.spoofer_certificate_prompt_open {
            return Some(prompt(
                "certificate",
                t("spoofer-certificate-required-title"),
                vec!["Reinstall the HTTP proxy certificate to use Player Name and Friends.".into()],
                &[
                    ("primary", t("spoofer-install-certificate"), false),
                    close(),
                ],
            ));
        }
        if self.restart_notice {
            return Some(prompt(
                "restart-game",
                t("about-hebnix"),
                vec![t("app-hebnix-has-initialised-statsapi-please-r")],
                &[("primary", t("action-restart-rocket-league"), true), ok()],
            ));
        }
        if self.launch_path_notice {
            return Some(prompt(
                "launch-path",
                t("launch-path-notice-rocket-league"),
                vec![t("launch-notice-body")],
                &[ok()],
            ));
        }
        if self.epic_repair.confirm {
            return Some(prompt(
                "epic-repair",
                t("action-fix-epic-connection"),
                vec![t("epic-connection-rocket-league-must-close-to-repair")],
                &[
                    ("primary", t("plugin-delete-prompt-yes"), true),
                    ("dismiss", t("plugin-delete-prompt-no"), true),
                ],
            ));
        }
        if self.epic_repair.running {
            return Some(prompt(
                "epic-repair-working",
                t("action-fix-epic-connection"),
                vec!["Repairing Epic connection…".into()],
                &[],
            ));
        }
        if let Some(result) = &self.epic_repair.result {
            let message = match result {
                Ok(()) => t("epic-connection-epic-connection-repaired"),
                Err(error) => t_args(
                    "epic-connection-could-not-repair-the-epic-connection",
                    &[("error", error.as_str().into())],
                ),
            };
            return Some(prompt(
                "epic-repair-result",
                t("action-fix-epic-connection"),
                vec![message],
                &[ok()],
            ));
        }
        // the theme store is its own window, not this plugin prompt
        if self.install_modal.open && !self.install_modal.themes {
            return Some(prompt(
                "install-plugin",
                t("plugins-install-plugin"),
                Vec::new(),
                &[
                    // the label is laid out for a tall tile, so a button gets it on one line
                    ("primary", t("install-modal-install-from-hebnix").split_whitespace().collect::<Vec<_>>().join(" "), true),
                    ("zip", t("install-modal-install-from-zip"), false),
                    close(),
                ],
            ));
        }
        if let Some(entry) = &self.changelog_popup {
            // a line is text, or {text, author} when an entry names its author; the web dialog draws the avatar
            let mut lines = vec![json!(t_args(
                "changelog-heading",
                &[("version", entry.version.as_str().into())],
            ))];
            if !entry.release_date.is_empty() {
                lines.push(json!(entry.release_date));
            }
            lines.extend(entry.changelog.lines().filter_map(|line| {
                let line = line.trim();
                (!line.is_empty()).then(|| {
                    for (tag, label) in [
                        ("[Added]", "changelog-added"),
                        ("[Changed]", "changelog-changed"),
                        ("[Fixed]", "changelog-fixed"),
                        ("[Removed]", "changelog-removed"),
                    ] {
                        if let Some(body) = line.strip_prefix(tag) {
                            let (author, body) = crate::update::split_author(body.trim().trim_start_matches(':').trim());
                            return json!({ "text": format!("{} {}", t(label), body), "author": author });
                        }
                    }
                    let (author, body) = crate::update::split_author(line);
                    json!({ "text": body, "author": author })
                })
            }));
            let mut dialog = prompt("changelog", t("changelog-title"), Vec::new(), &[close()]);
            dialog["lines"] = json!(lines);
            return Some(dialog);
        }
        if self.req_clock_warning_open {
            return Some(prompt(
                "clock",
                t("req-clock-warning-title"),
                vec![t("req-clock-warning-body")],
                &[ok()],
            ));
        }
        if let Some((peer, map, busy)) = self.workshop.web_join_offer(&self.config.settings.rl_path)
        {
            let mut buttons = vec![("dismiss", t("join-mismatch-dismiss"), true)];
            if !busy {
                buttons.push(("primary", t("player-maps-download-to-workshop"), true));
            }
            return Some(prompt(
                "lan-join",
                t("join-mismatch-title"),
                vec![t_args("join-mismatch", &[("name", peer.into())]), map],
                &buttons,
            ));
        }
        if !(self.tab == Tab::Workshop
            && self.workshop.view == crate::ui::workshop::WorkshopView::Multiplayer)
            && let Some(name) = self.workshop.web_pending_peer()
        {
            return Some(prompt(
                "lan-install",
                t("peer-install-warning-install-from-another-player"),
                vec![
                    t_args(
                        "peer-install-warning-name-will-be-downloaded-straight-from",
                        &[("name", name.into())],
                    ),
                    t("peer-install-warning-hebnix-only-checks-that-the-file"),
                ],
                &[("primary", t("hebnix-install-install"), true), cancel()],
            ));
        }
        if let Some(notification) = &self.notification_popup {
            let mut buttons = Vec::new();
            if notification.link_url().is_some() {
                let label = notification
                    .link_text
                    .as_deref()
                    .filter(|label| !label.trim().is_empty())
                    .unwrap_or("Open link");
                buttons.push(("primary", label.into(), false));
            }
            buttons.push(("dismiss", "Dismiss".into(), true));
            return Some(prompt(
                "notification",
                "Notification".into(),
                vec![notification.message.clone()],
                &buttons,
            ));
        }
        // last, so it never covers a prompt that needs an answer; the egui shell has its own window
        if !self.egui_shell() {
            return self.dev_patches.web_dialog();
        }
        None
    }

    pub(super) fn handle_global_dialog(&mut self, id: &str, key: &str, ctx: &egui::Context) {
        if !self
            .global_dialog()
            .is_some_and(|dialog| dialog["id"].as_str() == Some(id))
        {
            return;
        }
        if id.starts_with("edition") {
            self.handle_edition_dialog(id, key, ctx);
            return;
        }
        match (id, key) {
            ("dev-patches", key) => {
                let cooked = self.swapper_cooked_path();
                self.dev_patches.web_action(key, &cooked);
            }
            ("update", "primary") if !self.update_downloading => {
                if let Some(info) = self.update_info.clone() {
                    self.start_app_update(info, ctx);
                }
            }
            ("statsapi", "primary") => self.apply_statsapi_rate(),
            ("statsapi", "dismiss") => {
                if self.statsapi_notice.is_some_and(StatsApiNotice::blocking) {
                    self.force_quit(ctx);
                } else {
                    self.statsapi_notice = None;
                }
            }
            ("web-port", "primary") => self.apply_web_port_setting(),
            ("web-port", "dismiss") => self.web_port_notice = None,
            ("admin", "primary") => self.resolve_admin_prompt(true, false),
            ("admin", "dismiss") => self.resolve_admin_prompt(false, true),
            ("colour-admin", "primary") => {
                self.colour_admin_prompt_open = false;
                if crate::spoofer::spawn_elevated_relaunch() {
                    self.spoofer_mgr.shutdown();
                    self.workshop.suspend_multiplayer();
                    std::process::exit(0);
                }
                self.console
                    .write("[Colours] Hebnix could not relaunch as Administrator.");
            }
            ("colour-admin", "dismiss") => self.colour_admin_prompt_open = false,
            ("close-game", "primary") => {
                self.item_action_prompt_open = false;
                if let Err(error) = crate::winutil::kill_rocket_league() {
                    self.console
                        .write(format!("[Patcher] Could not close Rocket League: {error}"));
                }
            }
            ("close-game", "dismiss") => self.item_action_prompt_open = false,
            ("patch-error", "primary") => {
                self.console.patch_error = None;
                super::home::open_troubleshooting();
            }
            ("patch-error", "dismiss") => self.console.patch_error = None,
            ("clear-items", "primary") => self.check_item_clear(),
            ("clear-items", "dismiss") => {
                if self.spoofer_mgr.item_status().can_cancel {
                    self.item_clear_error =
                        self.spoofer_mgr.cancel_item_clear().err().map(|error| {
                            format!("Could not cancel durably: {error}. Retry Cancel.")
                        });
                } else {
                    self.item_clear_prompt_dismissed = true;
                }
            }
            ("certificate", "primary") => self.install_spoofer_certificate(),
            ("certificate", "dismiss") => self.spoofer_certificate_prompt_open = false,
            ("restart-game", "primary") => {
                let path = std::path::Path::new(&self.config.settings.rl_path);
                let _ = crate::winutil::restart_rocket_league(&self.config.rl_launch, path);
                self.restart_notice = false;
            }
            ("restart-game", "dismiss") => self.restart_notice = false,
            ("launch-path", "dismiss") => self.launch_path_notice = false,
            ("epic-repair", "primary") => {
                self.epic_repair.run(ctx);
                self.spoofer_mgr.shutdown();
            }
            ("epic-repair", "dismiss") => self.epic_repair.confirm = false,
            ("epic-repair-result", "dismiss") => self.epic_repair.result = None,
            ("install-plugin", "primary") => {
                self.install_modal.open = false;
                self.tab = Tab::Plugins;
                self.plugins_subtab = PluginsSubTab::Browse;
                self.fetch_hebnix_plugin();
            }
            ("install-plugin", "zip") => {
                let picker =
                    rfd::FileDialog::new().add_filter(t("install-modal-plugin-archives"), &["zip"]);
                if let Some(file) = crate::file_pick::file("ui/dialogs:531", picker) {
                    match super::install_zip(&file, &self.plugin_dir) {
                        Ok(()) => {
                            self.plugin_mgr.refresh(&mut self.config, true);
                            self.save_config();
                            self.install_modal.open = false;
                        }
                        Err(error) => self.console.write(format!("[Plugins] {error}")),
                    };
                }
            }
            ("install-plugin", "dismiss") => self.install_modal.open = false,
            ("clock", "dismiss") => self.req_clock_warning_open = false,
            ("lan-join", "primary" | "dismiss") => self.workshop.web_resolve_join_offer(
                key == "primary",
                &self.config.settings.rl_path,
                ctx,
            ),
            ("lan-install", "primary" | "dismiss") => {
                self.workshop
                    .web_resolve_peer(key == "primary", &self.config.settings.rl_path, ctx)
            }
            ("changelog", key) if key.starts_with("profile:") => {
                if let Some(url) = crate::update::profile_url(&key["profile:".len()..]) {
                    let _ = open::that(url);
                }
            }
            ("changelog", "dismiss") => {
                self.changelog_popup = None;
                let _ = std::fs::remove_file(self.base_dir.join(".first"));
            }
            ("notification", "primary") => {
                if let Some(url) = self
                    .notification_popup
                    .as_ref()
                    .and_then(|notification| notification.link_url())
                {
                    let _ = open::that(url.as_str());
                }
            }
            ("notification", "dismiss") => {
                if let Some(notification) = self.notification_popup.take() {
                    self.config.notification_id = self.config.notification_id.max(notification.id);
                    self.save_config();
                }
            }
            _ => {}
        }
    }
}
