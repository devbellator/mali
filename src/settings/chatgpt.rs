use crate::chatgpt::{self, Account, Model, SignIn};
use crate::providers::Connection;
use eframe::egui;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

enum Update {
    Accounts(Vec<Account>),
    Recovered(chatgpt::RecoveredAccounts),
    SignIn(SignIn),
    Models(Vec<Model>),
    SavedSignIn(Account),
}

#[derive(Default)]
pub(super) struct ChatSettings {
    accounts: Vec<Account>,
    models: Vec<Model>,
    loaded: bool,
    waiting: Option<Receiver<Result<Update, String>>>,
    sign_in: Option<SignIn>,
    pending_save: Option<chatgpt::PendingSignIn>,
    message: String,
}

impl Drop for ChatSettings {
    fn drop(&mut self) {
        if let Some(pending) = &self.pending_save {
            pending.cancel();
        }
    }
}

impl ChatSettings {
    fn start(&mut self, work: impl FnOnce() -> Result<Update, String> + Send + 'static) {
        self.message.clear();
        let (tx, rx) = mpsc::channel();
        self.waiting = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
    }

    fn catalog(&mut self, id: String) {
        self.models.clear();
        self.start(move || chatgpt::models(&id).map(Update::Models));
    }

    fn reload(&mut self) {
        self.loaded = true;
        self.models.clear();
        self.start(|| chatgpt::accounts().map(Update::Accounts));
    }

    fn chosen(&self, draft: &Connection) -> Option<&Account> {
        self.accounts.iter().find(|a| a.client_id == draft.account)
    }

    pub(super) fn account_name(&self, draft: &Connection) -> Option<String> {
        self.chosen(draft)
            .filter(|account| !account.email.is_empty())
            .map(|account| account.email.clone())
    }

    pub(super) fn ready(&self, draft: &Connection) -> bool {
        self.waiting.is_none()
            && self.sign_in.is_none()
            && self.pending_save.is_none()
            && self
                .chosen(draft)
                .is_some_and(|a| a.signed_in && a.plan_enabled)
            && self.models.iter().any(|m| m.slug == draft.model)
    }

    pub(super) fn error(&self) -> Option<&str> {
        (!self.message.is_empty()).then_some(self.message.as_str())
    }

    pub(super) fn pending(&self) -> bool {
        self.waiting.is_some() || self.sign_in.is_some()
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context, draft: &mut Connection) {
        if self.pending() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        if let Some(result) = self.sign_in.as_mut().and_then(SignIn::poll) {
            self.sign_in = None;
            match result {
                Ok(pending) => {
                    self.pending_save = Some(pending.clone());
                    self.start(move || pending.save(false).map(Update::SavedSignIn));
                }
                Err(error) => self.message = error,
            }
        }
        let Some(rx) = &self.waiting else { return };
        let update = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The connection stopped. Try again.".into()),
        };
        self.waiting = None;
        let mut recovery_warning = None;
        let update = match update {
            Ok(Update::Recovered(recovered)) => {
                recovery_warning = recovered.warning;
                if let Some(selected) = recovered.selected_client_id
                    && draft.account != selected
                {
                    draft.account = selected;
                    draft.model.clear();
                }
                Ok(Update::Accounts(recovered.accounts))
            }
            update => update,
        };
        match update {
            Ok(Update::Accounts(accounts)) => {
                self.accounts = accounts;
                if draft.account.is_empty() {
                    draft.account = self
                        .accounts
                        .iter()
                        .find(|a| a.signed_in && a.plan_enabled)
                        .or(self.accounts.first())
                        .map(|a| a.client_id.clone())
                        .unwrap_or_default();
                    draft.model.clear();
                }
                if let Some(warning) = recovery_warning {
                    self.message = warning;
                } else if self
                    .chosen(draft)
                    .is_some_and(|a| a.signed_in && a.plan_enabled)
                {
                    self.catalog(draft.account.clone());
                }
            }
            Ok(Update::Recovered(_)) => unreachable!("recovery is normalized above"),
            Ok(Update::SavedSignIn(account)) => {
                self.pending_save = None;
                draft.account = account.client_id;
                draft.model.clear();
                self.reload();
            }
            Ok(Update::SignIn(sign_in)) => {
                ctx.open_url(egui::OpenUrl::new_tab(&sign_in.authorization_url));
                self.sign_in = Some(sign_in);
            }
            Ok(Update::Models(models)) => {
                if draft.model.is_empty() {
                    draft.model = models.first().map(|m| m.slug.clone()).unwrap_or_default();
                }
                self.models = models;
                if self.models.is_empty() {
                    self.message = "This account returned no available models.".into();
                }
            }
            Err(error) => self.message = error,
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, draft: &mut Connection) {
        if !self.loaded {
            self.reload();
        }
        self.poll(ui.ctx(), draft);
        if self.waiting.is_some() || self.sign_in.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
            if let Some(flow) = &self.sign_in {
                ui.label("Finish signing in in your browser.");
                let cancel = ui
                    .horizontal(|ui| {
                        ui.hyperlink_to("Open sign-in page", &flow.authorization_url);
                        ui.button("Cancel sign-in").clicked()
                    })
                    .inner;
                if cancel {
                    self.sign_in.take();
                }
            } else {
                ui.label("Connecting…");
            }
            return;
        }
        if let Some(pending) = self.pending_save.as_ref() {
            ui.label("Your browser sign-in succeeded. Unlock Keychain to save it in Mali.");
            if !self.message.is_empty() {
                #[cfg(target_os = "macos")]
                let blocked = crate::keys::mac::needs_authorization(&self.message);
                #[cfg(not(target_os = "macos"))]
                let blocked = false;
                if !blocked {
                    ui.label(&self.message);
                }
            }
            if ui.button("Unlock to save ChatGPT sign-in").clicked() {
                let pending = pending.clone();
                self.start(move || pending.save(true).map(Update::SavedSignIn));
            }
            if ui.button("Cancel sign-in").clicked() {
                if let Some(pending) = self.pending_save.take() {
                    pending.cancel();
                }
                self.message.clear();
            }
            return;
        }
        #[cfg(target_os = "macos")]
        let recovery = crate::keys::mac::needs_authorization(&self.message);
        #[cfg(not(target_os = "macos"))]
        let recovery = false;
        if !recovery {
            ui.label("Use an eligible ChatGPT plan. Your browser will ask what Mali can access.");
        }
        if !self.accounts.is_empty() {
            let previous = draft.account.clone();
            let label = |account: &Account| {
                if account.email.is_empty() {
                    account.subject.clone()
                } else {
                    account.email.clone()
                }
            };
            let account_label = ui.label("Account");
            egui::ComboBox::from_id_salt("chatgpt_account")
                .selected_text(self.chosen(draft).map(label).unwrap_or_default())
                .show_ui(ui, |ui| {
                    for account in &self.accounts {
                        ui.selectable_value(
                            &mut draft.account,
                            account.client_id.clone(),
                            label(account),
                        );
                    }
                })
                .response
                .labelled_by(account_label.id);
            if draft.account != previous {
                self.models.clear();
                draft.model.clear();
                if self
                    .chosen(draft)
                    .is_some_and(|a| a.plan_enabled && a.signed_in)
                {
                    self.catalog(draft.account.clone());
                }
                return;
            }
        }
        if !recovery && let Some(account) = self.chosen(draft) {
            let id = account.client_id.clone();
            let connected = account.signed_in;
            if connected && account.plan_enabled {
                if !self.models.is_empty() {
                    let display = self
                        .models
                        .iter()
                        .find(|m| m.slug == draft.model)
                        .map(|m| m.display_name.as_str())
                        .unwrap_or("Choose a model");
                    let model_label = ui.label("Default model");
                    egui::ComboBox::from_id_salt("chatgpt_model")
                        .selected_text(display)
                        .show_ui(ui, |ui| {
                            for m in &self.models {
                                ui.selectable_value(
                                    &mut draft.model,
                                    m.slug.clone(),
                                    &m.display_name,
                                );
                            }
                        })
                        .response
                        .labelled_by(model_label.id);
                }
                if ui.small_button("Refresh available models").clicked() {
                    self.catalog(id.clone());
                }
            } else {
                ui.label("Sign in and allow plan usage to run tasks with this account.");
                if ui.button("Continue with this account").clicked() {
                    let existing = id.clone();
                    self.start(move || chatgpt::begin_sign_in(Some(existing)).map(Update::SignIn));
                }
            }
            if connected && ui.small_button("Disconnect account").clicked() {
                self.models.clear();
                draft.model.clear();
                self.start(move || {
                    chatgpt::unlink(&id)?;
                    chatgpt::accounts().map(Update::Accounts)
                });
            }
        }

        let button = if self.accounts.is_empty() {
            "Sign in with ChatGPT"
        } else {
            "Add another account"
        };
        if !recovery && ui.button(button).clicked() {
            self.start(|| chatgpt::begin_sign_in(None).map(Update::SignIn));
        }
        if !self.message.is_empty() {
            if !recovery {
                ui.label(&self.message);
            }
            #[cfg(target_os = "macos")]
            if crate::keys::mac::needs_authorization(&self.message) {
                ui.label("Unlock your saved ChatGPT account to load its models.");
                if ui.button("Unlock saved ChatGPT account").clicked() {
                    let selected = (!draft.account.is_empty()).then(|| draft.account.clone());
                    self.start(move || {
                        chatgpt::authorize_accounts(selected).map(Update::Recovered)
                    });
                }
            }
            if ui.small_button("Reload accounts").clicked() {
                self.models.clear();
                self.start(|| chatgpt::reload_accounts().map(Update::Accounts));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{providers::Backend, settings::Settings, team::Hub};

    #[test]
    fn recovered_selection_is_the_account_saved_and_connected_to_the_agent() {
        for original in ["", "stale-account"] {
            let directory = tempfile::tempdir().unwrap();
            let hub = Hub::open(directory.path().into(), String::new(), 11434).unwrap();
            let mut settings = Settings::new(hub.connection());
            settings.form.draft.backend = Backend::ChatGpt;
            settings.form.draft.account = original.into();
            settings.form.draft.model = "stale-model".into();
            let (tx, rx) = mpsc::channel();
            settings.form.chat.waiting = Some(rx);
            tx.send(Ok(Update::Recovered(chatgpt::RecoveredAccounts {
                selected_client_id: Some("usable".into()),
                accounts: ["expired", "usable"]
                    .into_iter()
                    .map(|id| Account {
                        client_id: id.into(),
                        subject: format!("subject-{id}"),
                        email: format!("{id}@example.test"),
                        signed_in: true,
                        plan_enabled: true,
                    })
                    .collect(),
                warning: Some("Catalog temporarily unavailable".into()),
            })))
            .unwrap();
            let ctx = egui::Context::default();
            settings.form.chat.poll(&ctx, &mut settings.form.draft);
            assert_eq!(settings.form.draft.account, "usable");
            assert!(settings.form.draft.model.is_empty());
            let (tx, rx) = mpsc::channel();
            settings.form.chat.waiting = Some(rx);
            tx.send(Ok(Update::Models(vec![Model {
                slug: "available-model".into(),
                display_name: "Available".into(),
            }])))
            .unwrap();
            settings.form.chat.poll(&ctx, &mut settings.form.draft);
            let validated = settings.form.validated().unwrap();
            assert_eq!(validated.account, "usable");
            assert_eq!(validated.account_name, "usable@example.test");
            settings.save(&hub).unwrap();
            assert_eq!(hub.connection().account, "usable");
            let agent = hub
                .add("Test agent", "", "available-model", &hub.connection())
                .unwrap();
            hub.connect_subscription(agent, validated).unwrap();
            let agents = hub.snapshot();
            let connected = hub.agent_connection(agents.iter().find(|a| a.id == agent).unwrap());
            assert_eq!(connected.account, "usable");
            assert_eq!(connected.model, "available-model");
        }
    }

    #[test]
    fn closing_during_catalog_load_saves_when_background_result_arrives() {
        let directory = tempfile::tempdir().unwrap();
        let hub = Hub::open(directory.path().into(), String::new(), 11434).unwrap();
        let mut settings = Settings::new(hub.connection());
        settings.form.draft.backend = Backend::ChatGpt;
        settings.form.draft.account = "test-account".into();
        settings.form.chat.accounts = vec![Account {
            client_id: "test-account".into(),
            subject: "test-user".into(),
            email: String::new(),
            signed_in: true,
            plan_enabled: true,
        }];
        settings.form.chat.loaded = true;
        let (tx, rx) = mpsc::channel();
        settings.form.chat.waiting = Some(rx);
        settings.close(&hub);
        assert!(!settings.open);
        assert!(hub.connection().backend == Backend::Local);
        tx.send(Ok(Update::Models(vec![Model {
            slug: "available-model".into(),
            display_name: "Available model".into(),
        }])))
        .unwrap();
        settings.show(&egui::Context::default(), &hub, false);
        assert!(!settings.open);
        assert!(hub.connection().backend == Backend::ChatGpt);
        assert_eq!(hub.connection().model, "available-model");
        assert!(!settings.changed());
    }

    #[test]
    fn failed_background_connection_stays_dismissed_with_previous_connection_intact() {
        let directory = tempfile::tempdir().unwrap();
        let hub = Hub::open(directory.path().into(), String::new(), 11434).unwrap();
        let mut settings = Settings::new(hub.connection());
        settings.form.draft.backend = Backend::ChatGpt;
        let (tx, rx) = mpsc::channel();
        settings.form.chat.waiting = Some(rx);
        settings.form.chat.loaded = true;
        settings.close(&hub);
        tx.send(Err("Account unavailable".into())).unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            settings.show(ctx, &hub, false)
        });
        assert!(!settings.open);
        assert!(settings.form.message.contains("not saved"));
        assert_eq!(settings.form.chat.message, "Account unavailable");
        assert!(hub.connection().backend == Backend::Local);
    }

    #[test]
    fn failed_additional_sign_in_is_visible_even_without_a_draft_change() {
        let directory = tempfile::tempdir().unwrap();
        let hub = Hub::open(directory.path().into(), String::new(), 11434).unwrap();
        let connection = Connection {
            backend: Backend::ChatGpt,
            account: "existing-account".into(),
            model: "existing-model".into(),
            ..Connection::default()
        };
        hub.save_connection(connection.clone(), || Ok(())).unwrap();
        let mut settings = Settings::new(connection.clone());
        let (tx, rx) = mpsc::channel();
        settings.form.chat.waiting = Some(rx);
        settings.form.chat.loaded = true;
        settings.close(&hub);
        assert!(!settings.open);
        tx.send(Err("Additional sign-in expired".into())).unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            settings.show(ctx, &hub, false)
        });
        assert!(!settings.open);
        assert!(settings.form.message.contains("Additional sign-in expired"));
        assert!(hub.connection() == connection);
    }

    #[test]
    fn refreshing_catalog_does_not_replace_an_existing_model_without_user_choice() {
        let mut chat = ChatSettings::default();
        let mut draft = Connection {
            backend: Backend::ChatGpt,
            account: "existing-account".into(),
            model: "existing-model".into(),
            ..Connection::default()
        };
        let (tx, rx) = mpsc::channel();
        chat.waiting = Some(rx);
        tx.send(Ok(Update::Models(vec![Model {
            slug: "different-model".into(),
            display_name: "Different model".into(),
        }])))
        .unwrap();
        chat.poll(&egui::Context::default(), &mut draft);
        assert_eq!(draft.model, "existing-model");
    }

    #[test]
    fn recovery_keeps_other_accounts_available_when_selected_refresh_is_unavailable() {
        let mut chat = ChatSettings::default();
        let mut draft = Connection {
            backend: Backend::ChatGpt,
            account: "selected-account".into(),
            ..Connection::default()
        };
        let accounts = ["selected-account", "other-account"]
            .into_iter()
            .map(|id| Account {
                client_id: id.into(),
                subject: "test-user".into(),
                email: String::new(),
                signed_in: true,
                plan_enabled: true,
            })
            .collect();
        let (tx, rx) = mpsc::channel();
        chat.waiting = Some(rx);
        tx.send(Ok(Update::Recovered(chatgpt::RecoveredAccounts {
            accounts,
            selected_client_id: Some("selected-account".into()),
            warning: Some("Cannot refresh ChatGPT right now.".into()),
        })))
        .unwrap();
        chat.poll(&egui::Context::default(), &mut draft);
        assert_eq!(chat.accounts.len(), 2);
        assert_eq!(draft.account, "selected-account");
        assert_eq!(chat.message, "Cannot refresh ChatGPT right now.");
        assert!(chat.waiting.is_none());
    }

    #[test]
    fn refreshing_accounts_preserves_an_existing_account_without_user_choice() {
        let mut chat = ChatSettings::default();
        let mut draft = Connection {
            backend: Backend::ChatGpt,
            account: "existing-account".into(),
            model: "existing-model".into(),
            ..Connection::default()
        };
        let (tx, rx) = mpsc::channel();
        chat.waiting = Some(rx);
        tx.send(Ok(Update::Accounts(Vec::new()))).unwrap();
        chat.poll(&egui::Context::default(), &mut draft);
        assert_eq!(draft.account, "existing-account");
        assert_eq!(draft.model, "existing-model");
    }
}
