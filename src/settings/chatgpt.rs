use crate::chatgpt::{self, Account, Model, SignIn};
use crate::providers::Connection;
use eframe::egui;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

enum Update {
    Accounts(Vec<Account>),
    SignIn(SignIn),
    Models(Vec<Model>),
}

#[derive(Default)]
pub(super) struct ChatSettings {
    accounts: Vec<Account>,
    models: Vec<Model>,
    loaded: bool,
    waiting: Option<Receiver<Result<Update, String>>>,
    sign_in: Option<SignIn>,
    message: String,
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
                Ok(account) => {
                    draft.account = account.client_id;
                    draft.model.clear();
                    self.reload();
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
                if self
                    .chosen(draft)
                    .is_some_and(|a| a.signed_in && a.plan_enabled)
                {
                    self.catalog(draft.account.clone());
                }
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
                        ui.button("Cancel").clicked()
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
        ui.label("Use an eligible ChatGPT plan. Your browser will ask what Mali can access.");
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
        if let Some(account) = self.chosen(draft) {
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
        if ui.button(button).clicked() {
            self.start(|| chatgpt::begin_sign_in(None).map(Update::SignIn));
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
            #[cfg(target_os = "macos")]
            if crate::keys::mac::needs_authorization(&self.message) {
                ui.weak("In the macOS prompt, Always Allow trusts this copy of Mali. Allow grants one read.");
                if ui.button("Authorize saved credential").clicked() {
                    self.start(|| chatgpt::authorize_accounts().map(Update::Accounts));
                }
            }
            if ui.small_button("Reload accounts").clicked() {
                self.reload();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{providers::Backend, settings::Settings, team::Hub};

    #[test]
    fn closing_during_catalog_load_saves_when_background_result_arrives() {
        let directory = tempfile::tempdir().unwrap();
        let hub = Hub::open(directory.path().into(), String::new(), 11434).unwrap();
        let mut settings = Settings::new(hub.connection());
        settings.draft.backend = Backend::ChatGpt;
        settings.draft.account = "test-account".into();
        settings.chat.accounts = vec![Account {
            client_id: "test-account".into(),
            subject: "test-user".into(),
            email: String::new(),
            signed_in: true,
            plan_enabled: true,
        }];
        settings.chat.loaded = true;
        let (tx, rx) = mpsc::channel();
        settings.chat.waiting = Some(rx);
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
        settings.draft.backend = Backend::ChatGpt;
        let (tx, rx) = mpsc::channel();
        settings.chat.waiting = Some(rx);
        settings.chat.loaded = true;
        settings.close(&hub);
        tx.send(Err("Account unavailable".into())).unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            settings.show(ctx, &hub, false)
        });
        assert!(!settings.open);
        assert!(settings.message.contains("not saved"));
        assert_eq!(settings.chat.message, "Account unavailable");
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
        settings.chat.waiting = Some(rx);
        settings.chat.loaded = true;
        settings.close(&hub);
        assert!(!settings.open);
        tx.send(Err("Additional sign-in expired".into())).unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            settings.show(ctx, &hub, false)
        });
        assert!(!settings.open);
        assert!(settings.message.contains("Additional sign-in expired"));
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
