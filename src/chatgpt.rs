use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const RESOURCE: &str = "https://api.openai.com/v1";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const STORE: &str = "MALI_CHATGPT_ACCOUNTS";
static CREDENTIALS: Mutex<()> = Mutex::new(());
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static REFRESH_REQUIRED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

struct Session {
    revision: Vec<u8>,
    accounts: Vec<Account>,
    host_id: String,
    identity_hints: HashMap<String, String>,
    access: HashMap<String, AccessToken>,
}

struct AccessToken {
    value: String,
    expires_at: u64,
}

impl Session {
    fn access_token(&self, client_id: &str, deadline: u64) -> Option<String> {
        self.access
            .get(client_id)
            .filter(|access| access.expires_at > deadline)
            .map(|access| access.value.clone())
    }
}

fn forget_access(client_id: &str, rejected: &str) -> Result<(), String> {
    let mut refresh = REFRESH_REQUIRED
        .lock()
        .map_err(|_| "ChatGPT session storage stopped. Restart Mali.")?;
    if let Some(session) = SESSION
        .lock()
        .map_err(|_| "ChatGPT session storage stopped. Restart Mali.")?
        .as_mut()
    {
        if session
            .access
            .get(client_id)
            .is_some_and(|access| access.value != rejected)
        {
            return Ok(());
        }
        session.access.remove(client_id);
    }
    refresh.insert(client_id.into());
    Ok(())
}

fn clear_refresh_required(client_id: &str) -> Result<(), String> {
    REFRESH_REQUIRED
        .lock()
        .map_err(|_| "ChatGPT session storage stopped. Restart Mali.")?
        .remove(client_id);
    Ok(())
}

struct CredentialGuard<'a> {
    #[cfg(target_os = "macos")]
    _file: CredentialFileLock,
    _local: std::sync::MutexGuard<'a, ()>,
}

impl CredentialGuard<'_> {
    fn revision(&self) -> Result<Vec<u8>, String> {
        #[cfg(target_os = "macos")]
        {
            use std::io::{Seek, SeekFrom};
            let mut file = &self._file.0;
            file.seek(SeekFrom::Start(0))
                .map_err(|_| "Cannot inspect the ChatGPT session revision.")?;
            let mut revision = Vec::new();
            file.take(64)
                .read_to_end(&mut revision)
                .map_err(|_| "Cannot inspect the ChatGPT session revision.")?;
            Ok(revision)
        }
        #[cfg(not(target_os = "macos"))]
        Ok(Vec::new())
    }

    fn invalidate_sessions(&self) -> Result<(), String> {
        clear_session()?;
        #[cfg(target_os = "macos")]
        {
            use std::io::{Seek, SeekFrom};
            let mut revision = [0u8; 32];
            getrandom::fill(&mut revision)
                .map_err(|_| "Cannot create a ChatGPT session revision.")?;
            let mut file = &self._file.0;
            file.seek(SeekFrom::Start(0))
                .and_then(|_| file.write_all(&revision))
                .and_then(|_| file.set_len(revision.len() as u64))
                .and_then(|_| file.sync_all())
                .map_err(|_| "Cannot update the ChatGPT session revision.")?;
        }
        Ok(())
    }

    fn remember(&self, vault: &Vault) -> Result<(), String> {
        let revision = self.revision()?;
        let rejected = REFRESH_REQUIRED
            .lock()
            .map_err(|_| "ChatGPT session storage stopped. Restart Mali.")?;
        let access = vault
            .registrations
            .iter()
            .filter(|record| !rejected.contains(&record.account.client_id))
            .filter_map(|record| {
                let tokens = record.tokens.as_ref().filter(|tokens| has_plan(tokens))?;
                Some((
                    record.account.client_id.clone(),
                    AccessToken {
                        value: tokens.access_token.clone(),
                        expires_at: tokens.expires_at,
                    },
                ))
            })
            .collect();
        *SESSION
            .lock()
            .map_err(|_| "ChatGPT session storage stopped. Restart Mali.")? = Some(Session {
            revision,
            host_id: vault.host_id.clone(),
            identity_hints: vault
                .registrations
                .iter()
                .filter_map(|record| {
                    record
                        .tokens
                        .as_ref()
                        .map(|tokens| (record.account.client_id.clone(), tokens.id_token.clone()))
                })
                .collect(),
            accounts: vault
                .registrations
                .iter()
                .map(|record| record.account.clone())
                .collect(),
            access,
        });
        Ok(())
    }
}

fn clear_session() -> Result<(), String> {
    *SESSION
        .lock()
        .map_err(|_| "ChatGPT session storage stopped. Restart Mali.")? = None;
    Ok(())
}

fn session_value<T>(
    guard: &CredentialGuard<'_>,
    read: impl FnOnce(&Session) -> Option<T>,
) -> Result<Option<T>, String> {
    let revision = guard.revision()?;
    let mut session = SESSION
        .lock()
        .map_err(|_| "ChatGPT session storage stopped. Restart Mali.")?;
    if session
        .as_ref()
        .is_some_and(|session| session.revision != revision)
    {
        *session = None;
    }
    Ok(session.as_ref().and_then(read))
}

#[cfg(target_os = "macos")]
struct CredentialFileLock(std::fs::File);

#[cfg(target_os = "macos")]
impl Drop for CredentialFileLock {
    fn drop(&mut self) {
        // A provider process can briefly inherit a duplicate descriptor between fork and exec.
        let _ = self.0.unlock();
    }
}

fn credentials_lock() -> Result<CredentialGuard<'static>, String> {
    let local = CREDENTIALS
        .lock()
        .map_err(|_| "ChatGPT account storage is busy.")?;
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::DirBuilderExt;
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("Cannot locate the ChatGPT account lock.")?;
        // Every Mali workspace shares this lock because the credential vault is also shared in Keychain.
        let directory = home.join("Library/Application Support/Mali OAuth");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&directory)
            .map_err(|_| "Cannot create the ChatGPT account lock directory.")?;
        if directory
            .symlink_metadata()
            .map_err(|_| "Cannot inspect the account lock directory.")?
            .file_type()
            .is_symlink()
        {
            return Err("The ChatGPT account lock directory must not be a symbolic link.".into());
        }
        let file = credential_file_lock(&directory, Duration::from_secs(35))?;
        Ok(CredentialGuard {
            _file: file,
            _local: local,
        })
    }
    #[cfg(not(target_os = "macos"))]
    Ok(CredentialGuard { _local: local })
}

#[cfg(target_os = "macos")]
fn credential_file_lock(
    directory: &std::path::Path,
    wait: Duration,
) -> Result<CredentialFileLock, String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(directory.join("credentials.lock"))
        .map_err(|_| "Cannot open the ChatGPT account lock.")?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|_| "Cannot protect the ChatGPT account lock.")?;
    let deadline = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(_)) => {
                return Err("Cannot lock ChatGPT account storage.".into());
            }
        }
        if Instant::now() >= deadline {
            return Err(
                "Another Mali process is updating ChatGPT accounts. Try again shortly.".into(),
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(CredentialFileLock(file))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    pub client_id: String,
    pub subject: String,
    pub email: String,
    pub signed_in: bool,
    pub plan_enabled: bool,
}

#[derive(Clone, Deserialize)]
pub struct Model {
    pub slug: String,
    pub display_name: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Vault {
    host_id: String,
    registrations: Vec<Registration>,
}

impl Vault {
    fn prepare_host_id(&mut self) -> Result<bool, String> {
        if !self.host_id.is_empty() && !self.host_id.starts_with("mali:") {
            return Ok(false);
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|_| "Cannot create a secure ChatGPT host identifier.")?;
        self.host_id = uuid::Builder::from_random_bytes(bytes)
            .into_uuid()
            .urn()
            .to_string();
        Ok(true)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Registration {
    account: Account,
    tokens: Option<Tokens>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    id_token: String,
    scopes: Vec<String>,
    expires_at: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    id_token: Option<String>,
    token_type: String,
    expires_in: u64,
    scope: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Identity {
    sub: String,
    #[serde(default)]
    email: String,
    nonce: Option<String>,
    #[serde(default)]
    azp: Option<String>,
    aud: Value,
}

pub struct SignIn {
    pub authorization_url: String,
    cancel: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<PendingSignIn, String>>,
    finished: bool,
}

impl SignIn {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn poll(&mut self) -> Option<Result<PendingSignIn, String>> {
        if self.finished {
            return None;
        }
        match self.receiver.try_recv() {
            Ok(result) => {
                self.finished = true;
                Some(result)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.finished = true;
                Some(Err("ChatGPT sign-in stopped. Try again.".into()))
            }
        }
    }
}

impl Drop for SignIn {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn now() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| "Check your Mac’s date and time.".into())
}

fn random() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Cannot create secure ChatGPT sign-in values.")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn load() -> Result<Vault, String> {
    #[cfg(target_os = "macos")]
    {
        crate::keys::mac::get(STORE)?
            .map(|s| {
                serde_json::from_str(&s)
                    .map_err(|_| "Cannot read saved ChatGPT accounts from Keychain.".into())
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }
    #[cfg(not(target_os = "macos"))]
    Err("ChatGPT sign-in currently requires macOS Keychain.".into())
}

fn save(vault: &Vault, guard: &CredentialGuard<'_>, authorize: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let value = serde_json::to_string(vault).map_err(|_| "Cannot save ChatGPT accounts.")?;
        guard.invalidate_sessions()?;
        if authorize {
            crate::keys::mac::store_authorized_secret(STORE, &value)?;
        } else {
            crate::keys::mac::store_secret(STORE, &value)?;
        }
        guard.remember(vault)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (vault, guard, authorize);
        Err("ChatGPT sign-in currently requires macOS Keychain.".into())
    }
}

pub fn accounts() -> Result<Vec<Account>, String> {
    let guard = credentials_lock()?;
    if let Some(accounts) = session_value(&guard, |session| Some(session.accounts.clone()))? {
        return Ok(accounts);
    }
    let vault = load()?;
    guard.remember(&vault)?;
    Ok(vault.registrations.into_iter().map(|r| r.account).collect())
}

pub fn reload_accounts() -> Result<Vec<Account>, String> {
    let guard = credentials_lock()?;
    if let Some(accounts) = session_value(&guard, |session| Some(session.accounts.clone()))? {
        return Ok(accounts);
    }
    #[cfg(target_os = "macos")]
    let vault: Vault = crate::keys::mac::retry(STORE)?
        .map(|value| {
            serde_json::from_str(&value)
                .map_err(|_| "Cannot read saved ChatGPT accounts from Keychain.")
        })
        .transpose()?
        .unwrap_or_default();
    #[cfg(not(target_os = "macos"))]
    let vault = load()?;
    guard.remember(&vault)?;
    Ok(vault
        .registrations
        .into_iter()
        .map(|record| record.account)
        .collect())
}

fn load_authorized() -> Result<Vault, String> {
    #[cfg(target_os = "macos")]
    {
        crate::keys::mac::authorize(STORE)?
            .map(|value| {
                serde_json::from_str(&value)
                    .map_err(|_| "Cannot read saved ChatGPT accounts from Keychain.".into())
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }
    #[cfg(not(target_os = "macos"))]
    load()
}

fn selected_registration(vault: &Vault, selected: Option<&str>, deadline: u64) -> Option<usize> {
    selected
        .and_then(|id| {
            vault
                .registrations
                .iter()
                .position(|record| record.account.client_id == id)
        })
        .or_else(|| {
            vault.registrations.iter().position(|record| {
                record
                    .tokens
                    .as_ref()
                    .is_some_and(|tokens| has_plan(tokens) && tokens.expires_at > deadline)
            })
        })
        .or_else(|| {
            vault
                .registrations
                .iter()
                .position(|record| record.account.signed_in && record.account.plan_enabled)
        })
        .or_else(|| (!vault.registrations.is_empty()).then_some(0))
}

pub struct RecoveredAccounts {
    pub selected_client_id: Option<String>,
    pub accounts: Vec<Account>,
    pub warning: Option<String>,
}

pub fn authorize_accounts(selected_client_id: Option<String>) -> Result<RecoveredAccounts, String> {
    let guard = credentials_lock()?;
    clear_session()?;
    let mut vault = load_authorized()?;
    let mut changed = vault.prepare_host_id()?;
    let selected = selected_registration(
        &vault,
        selected_client_id.as_deref(),
        now()?.saturating_add(60),
    );
    let mut warning = None;
    if let Some(index) = selected {
        let record = &mut vault.registrations[index];
        if record.tokens.as_ref().is_some_and(has_plan) {
            match refresh_registration(record) {
                Ok(true) => {
                    changed = true;
                    clear_refresh_required(&vault.registrations[index].account.client_id)?;
                }
                Ok(false) => {}
                Err(error) => warning = Some(error),
            }
        }
    }
    if changed {
        save(&vault, &guard, true)?;
    }
    guard.remember(&vault)?;
    Ok(RecoveredAccounts {
        selected_client_id: selected
            .map(|index| vault.registrations[index].account.client_id.clone()),
        accounts: vault
            .registrations
            .into_iter()
            .map(|record| record.account)
            .collect(),
        warning,
    })
}

fn client(timeout: u64) -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .proxy(None)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(timeout)))
            .build(),
    )
}

struct SignInAccount {
    account: Account,
    identity_hint: Option<String>,
}

struct SignInContext {
    host_id: String,
    existing: Option<SignInAccount>,
}

fn sign_in_context(
    guard: &CredentialGuard<'_>,
    selected: Option<&str>,
    read: impl FnOnce() -> Result<Vault, String>,
) -> Result<SignInContext, String> {
    if let Some(context) = session_value(guard, |session| {
        if session.host_id.is_empty() || session.host_id.starts_with("mali:") {
            return None;
        }
        let existing = selected.map(|id| {
            session
                .accounts
                .iter()
                .find(|a| a.client_id == id)
                .cloned()
                .map(|account| SignInAccount {
                    identity_hint: session.identity_hints.get(id).cloned(),
                    account,
                })
        });
        Some((session.host_id.clone(), existing))
    })? {
        let existing = context
            .1
            .map(|account| account.ok_or("Choose a saved ChatGPT account or add a new account."))
            .transpose()?;
        return Ok(SignInContext {
            host_id: context.0,
            existing,
        });
    }
    let mut vault = read()?;
    if vault.prepare_host_id()? {
        save(&vault, guard, false)?;
    }
    guard.remember(&vault)?;
    let existing = selected
        .map(|id| {
            vault
                .registrations
                .iter()
                .find(|r| r.account.client_id == id)
                .map(|record| SignInAccount {
                    account: record.account.clone(),
                    identity_hint: record.tokens.as_ref().map(|tokens| tokens.id_token.clone()),
                })
                .ok_or("Choose a saved ChatGPT account or add a new account.")
        })
        .transpose()?;
    Ok(SignInContext {
        host_id: vault.host_id,
        existing,
    })
}

#[derive(Clone)]
pub struct PendingSignIn {
    cancel: Arc<AtomicBool>,
    host_id: String,
    registration: Registration,
}

impl PendingSignIn {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    fn merge(&self, vault: &mut Vault) -> Result<(), String> {
        if vault.host_id != self.host_id {
            return Err("The saved ChatGPT host changed. Cancel and sign in again.".into());
        }
        if let Some(record) = vault
            .registrations
            .iter_mut()
            .find(|r| r.account.client_id == self.registration.account.client_id)
        {
            if record.account.subject != self.registration.account.subject {
                return Err("Saved ChatGPT identity did not match.".into());
            }
            *record = self.registration.clone();
        } else {
            vault.registrations.push(self.registration.clone());
        }
        Ok(())
    }

    pub fn save(&self, authorize: bool) -> Result<Account, String> {
        let guard = credentials_lock()?;
        self.save_with(
            &guard,
            || if authorize { load_authorized() } else { load() },
            |vault| save(vault, &guard, authorize),
        )
    }

    fn save_with(
        &self,
        guard: &CredentialGuard<'_>,
        read: impl FnOnce() -> Result<Vault, String>,
        write: impl FnOnce(&Vault) -> Result<(), String>,
    ) -> Result<Account, String> {
        cancelled(&self.cancel)?;
        let mut vault = read()?;
        self.merge(&mut vault)?;
        cancelled(&self.cancel)?;
        write(&vault)?;
        clear_refresh_required(&self.registration.account.client_id)?;
        guard.remember(&vault)?;
        Ok(self.registration.account.clone())
    }
}

pub fn begin_sign_in(selected_client_id: Option<String>) -> Result<SignIn, String> {
    let context = {
        let guard = credentials_lock()?;
        sign_in_context(&guard, selected_client_id.as_deref(), load)?
    };
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|_| "Cannot start ChatGPT’s local sign-in callback.")?;
    listener
        .set_nonblocking(true)
        .map_err(|_| "Cannot prepare ChatGPT’s local sign-in callback.")?;
    let port = listener
        .local_addr()
        .map_err(|_| "Cannot read ChatGPT callback port.")?
        .port();
    let redirect = format!("http://127.0.0.1:{port}/auth/callback");
    let state = random()?;
    let nonce = random()?;
    let verifier = random()?;
    let mut authorize =
        Url::parse(AUTHORIZE).map_err(|_| "Invalid ChatGPT authorization endpoint.")?;
    {
        let mut query = authorize.query_pairs_mut();
        query.extend_pairs([
            (
                "client_id",
                context
                    .existing
                    .as_ref()
                    .map(|r| r.account.client_id.as_str())
                    .unwrap_or("dynamic_agent_client"),
            ),
            ("ext_agent_host_id", &context.host_id),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("scope", SCOPES),
            ("resource", RESOURCE),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            (
                "code_challenge",
                &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
            ),
        ]);
        if let Some(registration) = &context.existing {
            if let Some(hint) = &registration.identity_hint {
                query.append_pair("id_token_hint", hint);
            }
            if !registration.account.email.is_empty() {
                query.append_pair("login_hint", &registration.account.email);
            }
            if !registration.account.plan_enabled {
                query.append_pair("prompt", "consent");
            }
        } else {
            query.append_pair("agent_name_hint", "Mali");
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("mali-chatgpt-sign-in".into())
        .spawn(move || {
            let result = finish_sign_in(
                listener,
                &redirect,
                &state,
                &nonce,
                &verifier,
                context,
                &worker_cancel,
            );
            let _ = sender.send(result);
        })
        .map_err(|_| "Cannot start ChatGPT sign-in.")?;
    Ok(SignIn {
        authorization_url: authorize.into(),
        cancel,
        receiver,
        finished: false,
    })
}

fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("ChatGPT sign-in cancelled.".into())
    } else {
        Ok(())
    }
}

fn equal(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0, |diff, (a, b)| diff | (a ^ b))
        == 0
}

fn callback(
    target: &str,
    redirect: &str,
    state: &str,
    existing: Option<&str>,
) -> Result<(String, String), String> {
    let base = Url::parse(redirect).map_err(|_| "Invalid callback URI.")?;
    if !target.starts_with("/auth/callback?") {
        return Err("Unexpected sign-in callback path.".into());
    }
    let url = base.join(target).map_err(|_| "Invalid sign-in callback.")?;
    let mut params = std::collections::HashMap::new();
    for (key, value) in url.query_pairs() {
        if params
            .insert(key.into_owned(), value.into_owned())
            .is_some()
        {
            return Err("Duplicate ChatGPT callback parameter.".into());
        }
    }
    if !equal(params.get("state").map(String::as_str).unwrap_or(""), state) {
        return Err("ChatGPT callback state did not match. Try again.".into());
    }
    if params.contains_key("error") {
        return Err("ChatGPT sign-in was declined or interrupted. Try again when ready.".into());
    }
    let client_id = match (existing, params.get("client_id")) {
        (Some(expected), Some(actual)) if expected != actual => {
            return Err("ChatGPT returned a different account registration.".into());
        }
        (Some(expected), _) => expected.to_string(),
        (None, Some(actual)) if actual.starts_with("oaiapp_") && actual.len() <= 256 => {
            actual.clone()
        }
        _ => return Err("ChatGPT registration did not return an issued client ID.".into()),
    };
    let code = params
        .get("code")
        .filter(|s| !s.is_empty())
        .ok_or("ChatGPT returned no authorization code.")?
        .clone();
    Ok((code, client_id))
}

fn read_callback(stream: &mut TcpStream, port: u16) -> Result<String, String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|_| "Callback read failed.")?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|_| "Callback write failed.")?;
    let mut reader = BufReader::new((&mut *stream).take(16 * 1024));
    let mut first = String::new();
    reader
        .read_line(&mut first)
        .map_err(|_| "Cannot read ChatGPT callback.")?;
    let parts: Vec<_> = first.split_whitespace().collect();
    if parts.len() != 3 || parts[0] != "GET" || parts[2] != "HTTP/1.1" {
        return Err("Invalid callback request.".into());
    }
    let target = parts[1].to_owned();
    let mut host = None;
    loop {
        let mut line = String::new();
        if reader
            .read_line(&mut line)
            .map_err(|_| "Cannot read callback headers.")?
            == 0
        {
            return Err("Incomplete callback.".into());
        }
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("host")
        {
            if host.is_some() {
                return Err("Duplicate callback host.".into());
            }
            host = Some(value.trim().to_owned());
        }
    }
    if host.as_deref() != Some(format!("127.0.0.1:{port}").as_str()) {
        return Err("Invalid callback host.".into());
    }
    Ok(target)
}

fn browser_reply(stream: &mut TcpStream, success: bool) {
    let (status, body) = if success {
        ("200 OK", "Continue in Mali. You can close this tab.")
    } else {
        (
            "400 Bad Request",
            "This sign-in callback was rejected. Return to Mali.",
        )
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn finish_sign_in(
    listener: TcpListener,
    redirect: &str,
    state: &str,
    nonce: &str,
    verifier: &str,
    context: SignInContext,
    cancel: &AtomicBool,
) -> Result<PendingSignIn, String> {
    let SignInContext { host_id, existing } = context;
    let deadline = Instant::now() + Duration::from_secs(300);
    let port = listener
        .local_addr()
        .map_err(|_| "Cannot read callback address.")?
        .port();
    let (code, client_id) = loop {
        cancelled(cancel)?;
        if Instant::now() >= deadline {
            return Err("ChatGPT sign-in timed out. Try again.".into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let target = read_callback(&mut stream, port);
                let expected_attempt = target.as_ref().ok().is_some_and(|target| {
                    Url::parse(redirect)
                        .ok()
                        .and_then(|base| base.join(target).ok())
                        .is_some_and(|url| {
                            let states: Vec<_> = url
                                .query_pairs()
                                .filter(|(k, _)| k == "state")
                                .map(|(_, v)| v.into_owned())
                                .collect();
                            states.len() == 1 && equal(&states[0], state)
                        })
                });
                let result = target.and_then(|target| {
                    callback(
                        &target,
                        redirect,
                        state,
                        existing.as_ref().map(|r| r.account.client_id.as_str()),
                    )
                });
                browser_reply(&mut stream, result.is_ok());
                // Unrelated local requests must not terminate the active OAuth attempt.
                match result {
                    Ok(result) => break result,
                    Err(error) if expected_attempt => return Err(error),
                    Err(_) => continue,
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50))
            }
            Err(_) => return Err("ChatGPT callback listener stopped.".into()),
        }
    };
    cancelled(cancel)?;
    let http = client(30);
    let response = http
        .post(TOKEN)
        .send_form([
            ("grant_type", "authorization_code"),
            ("client_id", &client_id),
            ("code", &code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect),
            ("resource", RESOURCE),
        ])
        .map_err(|_| "Cannot exchange ChatGPT sign-in. Check your connection and try again.")?;
    let token: TokenResponse = token_response(response)?;
    let id_token = token
        .id_token
        .as_deref()
        .ok_or("ChatGPT returned no ID token.")?;
    let identity = verify_identity(&http, id_token, &client_id, Some(nonce))?;
    if let Some(previous) = &existing
        && identity.sub != previous.account.subject
    {
        return Err(
            "ChatGPT returned a different account. Add it as a new account instead.".into(),
        );
    }
    let tokens = make_tokens(token, None)?;
    let account = Account {
        client_id,
        subject: identity.sub,
        email: identity.email,
        signed_in: true,
        plan_enabled: has_plan(&tokens),
    };
    cancelled(cancel)?;
    Ok(PendingSignIn {
        cancel: Arc::new(AtomicBool::new(false)),
        host_id,
        registration: Registration {
            account,
            tokens: Some(tokens),
        },
    })
}

fn verify_identity(
    http: &ureq::Agent,
    token: &str,
    client_id: &str,
    nonce: Option<&str>,
) -> Result<Identity, String> {
    let header = decode_header(token).map_err(|_| "ChatGPT returned an invalid identity token.")?;
    if header.alg != Algorithm::RS256 {
        return Err("ChatGPT identity uses an unsupported signature algorithm.".into());
    }
    let kid = header
        .kid
        .ok_or("ChatGPT identity has no signing key ID.")?;
    let mut response = http
        .get("https://auth.openai.com/.well-known/jwks.json")
        .call()
        .map_err(|_| "Cannot verify ChatGPT’s identity signing keys. Try again.")?;
    if !response.status().is_success() {
        return Err("ChatGPT signing keys are unavailable. Try again.".into());
    }
    let jwks: JwkSet = response
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_json()
        .map_err(|_| "ChatGPT returned invalid signing keys.")?;
    verify_identity_with_keys(token, client_id, nonce, &jwks, &kid)
}

fn verify_identity_with_keys(
    token: &str,
    client_id: &str,
    nonce: Option<&str>,
    jwks: &JwkSet,
    kid: &str,
) -> Result<Identity, String> {
    let key = jwks
        .find(kid)
        .ok_or("ChatGPT identity signing key was not found.")?;
    let decoding_key =
        DecodingKey::from_jwk(key).map_err(|_| "Invalid ChatGPT identity signing key.")?;
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_audience(&[client_id]);
    validation.set_issuer(&[ISSUER]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    validation.validate_nbf = true;
    validation.leeway = 30;
    let identity = decode::<Identity>(token, &decoding_key, &validation)
        .map_err(|_| "ChatGPT identity signature, expiry, issuer or audience validation failed.")?
        .claims;
    validate_identity(identity, client_id, nonce)
}

fn validate_identity(
    identity: Identity,
    client_id: &str,
    nonce: Option<&str>,
) -> Result<Identity, String> {
    if identity.sub.is_empty()
        || nonce.is_some_and(|n| !equal(identity.nonce.as_deref().unwrap_or(""), n))
    {
        return Err("ChatGPT identity or nonce did not match this sign-in.".into());
    }
    if identity.azp.as_deref().is_some_and(|azp| azp != client_id)
        || (identity.aud.as_array().is_some_and(|aud| aud.len() > 1)
            && identity.azp.as_deref() != Some(client_id))
    {
        return Err("ChatGPT identity authorized party did not match.".into());
    }
    Ok(identity)
}

fn token_response(mut response: ureq::http::Response<ureq::Body>) -> Result<TokenResponse, String> {
    if !response.status().is_success() {
        return Err(api_error(response, "ChatGPT authentication"));
    }
    response
        .body_mut()
        .with_config()
        .limit(128 * 1024)
        .read_json()
        .map_err(|_| "ChatGPT returned an invalid token response.".into())
}

fn make_tokens(response: TokenResponse, previous: Option<&Tokens>) -> Result<Tokens, String> {
    if !response.token_type.eq_ignore_ascii_case("Bearer")
        || response.access_token.is_empty()
        || response.refresh_token.is_empty()
        || response.expires_in == 0
    {
        return Err("ChatGPT returned incomplete credentials.".into());
    }
    let scopes = match response.scope {
        Some(scope) => scope.split_whitespace().map(str::to_owned).collect(),
        None => previous
            .map(|p| p.scopes.clone())
            .ok_or("ChatGPT did not return the granted permissions.")?,
    };
    Ok(Tokens {
        access_token: response.access_token,
        refresh_token: response.refresh_token,
        id_token: response
            .id_token
            .or_else(|| previous.map(|p| p.id_token.clone()))
            .ok_or("ChatGPT returned no ID token.")?,
        scopes,
        expires_at: now()?.saturating_add(response.expires_in),
    })
}

fn has_plan(tokens: &Tokens) -> bool {
    ["resource.invoke", "chatgpt.tokens.use.direct"]
        .iter()
        .all(|scope| tokens.scopes.iter().any(|s| s == scope))
}

fn access_token(client_id: &str) -> Result<String, String> {
    let guard = credentials_lock()?;
    resolve_access_token(&guard, client_id, load)
}

fn resolve_access_token(
    guard: &CredentialGuard<'_>,
    client_id: &str,
    read_vault: impl FnOnce() -> Result<Vault, String>,
) -> Result<String, String> {
    let now = now()?.saturating_add(60);
    if let Some(access) = session_value(guard, |session| session.access_token(client_id, now))? {
        return Ok(access);
    }
    let mut vault = read_vault()?;
    let registration = vault
        .registrations
        .iter_mut()
        .find(|record| record.account.client_id == client_id)
        .ok_or("Choose a ChatGPT account in Settings.")?;
    let updated = refresh_registration(registration)?;
    if updated {
        save_refreshed(guard, &vault, client_id, || save(&vault, guard, false))?;
    } else {
        guard.remember(&vault)?;
    }
    let registration = vault
        .registrations
        .iter()
        .find(|record| record.account.client_id == client_id)
        .ok_or("Choose a ChatGPT account in Settings.")?;
    let tokens = registration
        .tokens
        .as_ref()
        .ok_or("This ChatGPT session ended. Continue with the saved account in Settings.")?;
    if !has_plan(tokens) {
        return Err("ChatGPT plan usage permission is no longer enabled. Continue with this account in Settings.".into());
    }
    Ok(tokens.access_token.clone())
}

fn save_refreshed(
    guard: &CredentialGuard<'_>,
    vault: &Vault,
    client_id: &str,
    write: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if let Err(error) = write() {
        guard.remember(vault)?;
        return Err(error);
    }
    clear_refresh_required(client_id)?;
    guard.remember(vault)
}

fn refresh_registration(registration: &mut Registration) -> Result<bool, String> {
    let client_id = registration.account.client_id.clone();
    let previous = registration
        .tokens
        .as_ref()
        .ok_or("Sign in to this ChatGPT account again.")?;
    if !has_plan(previous) {
        return Err(
            "Enable ChatGPT plan usage by continuing with this account again in Settings.".into(),
        );
    }
    let refresh_required = REFRESH_REQUIRED
        .lock()
        .map_err(|_| "ChatGPT session storage stopped. Restart Mali.")?
        .contains(&client_id);
    if !refresh_required && previous.expires_at > now()?.saturating_add(60) {
        return Ok(false);
    }
    let http = client(30);
    let response = http
        .post(TOKEN)
        .send_form([
            ("grant_type", "refresh_token"),
            ("client_id", client_id.as_str()),
            ("refresh_token", &previous.refresh_token),
            ("resource", RESOURCE),
        ])
        .map_err(|_| "Cannot refresh ChatGPT right now. Check your connection and try again.")?;
    if !response.status().is_success() {
        let (error, code) = error_details(response, "ChatGPT authentication");
        if matches!(
            code.as_str(),
            "invalid_grant"
                | "invalid_refresh_token"
                | "token_expired"
                | "refresh_token_expired"
                | "refresh_token_invalidated"
                | "refresh_token_reused"
        ) {
            registration.tokens = None;
            registration.account.signed_in = false;
            registration.account.plan_enabled = false;
            return Ok(true);
        }
        return Err(error);
    }
    let response = token_response(response)?;
    if let Some(id_token) = &response.id_token {
        let identity = verify_identity(&http, id_token, &client_id, None)?;
        if identity.sub != registration.account.subject {
            return Err("Refreshed ChatGPT identity did not match. Sign in again.".into());
        }
    }
    let tokens = make_tokens(response, Some(previous))?;
    registration.account.plan_enabled = has_plan(&tokens);
    registration.tokens = Some(tokens);
    Ok(true)
}

pub fn models(client_id: &str) -> Result<Vec<Model>, String> {
    let access = access_token(client_id)?;
    let mut response = client(30)
        .get("https://api.openai.com/v1/models")
        .header("Authorization", format!("Bearer {access}"))
        .call()
        .map_err(|_| "Cannot load ChatGPT models right now.")?;
    if !response.status().is_success() {
        if response.status().as_u16() == 401 {
            forget_access(client_id, &access)?;
        }
        return Err(api_error(response, "ChatGPT model list"));
    }
    let body: Value = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_json()
        .map_err(|_| "ChatGPT returned an invalid model list.")?;
    parse_models(body)
}

fn parse_models(body: Value) -> Result<Vec<Model>, String> {
    body["models"]
        .as_array()
        .ok_or("ChatGPT returned no model catalog.")?
        .iter()
        .filter(|model| model["visibility"] == "list")
        .map(|model| {
            serde_json::from_value(model.clone())
                .map_err(|_| "ChatGPT returned an invalid model entry.".into())
        })
        .collect()
}

pub fn unlink(client_id: &str) -> Result<(), String> {
    let guard = credentials_lock()?;
    let mut vault = load()?;
    let registration = vault
        .registrations
        .iter_mut()
        .find(|r| r.account.client_id == client_id)
        .ok_or("ChatGPT account was not found.")?;
    let result = if let Some(tokens) = &registration.tokens {
        revoke(client_id, &tokens.refresh_token)
    } else {
        Ok(())
    };
    registration.tokens = None;
    registration.account.signed_in = false;
    registration.account.plan_enabled = false;
    save(&vault, &guard, false)?;
    result.map_err(|_| "Signed out locally. Remote revocation was not confirmed; disconnect Mali in ChatGPT Settings → Usage.".into())
}

fn revoke(client_id: &str, refresh_token: &str) -> Result<(), String> {
    let http = client(30);
    let mut discovery = http
        .get("https://auth.openai.com/.well-known/openid-configuration")
        .call()
        .map_err(|_| "Cannot load ChatGPT session configuration.")?;
    if !discovery.status().is_success() {
        return Err("ChatGPT session configuration is unavailable.".into());
    }
    let config: Value = discovery
        .body_mut()
        .with_config()
        .limit(128 * 1024)
        .read_json()
        .map_err(|_| "Invalid ChatGPT session configuration.")?;
    let endpoint = config["revocation_endpoint"]
        .as_str()
        .ok_or("ChatGPT revocation endpoint is unavailable.")?;
    let url = Url::parse(endpoint).map_err(|_| "Invalid ChatGPT revocation endpoint.")?;
    if config["issuer"] != ISSUER
        || url.scheme() != "https"
        || url.host_str() != Some("auth.openai.com")
        || url.port_or_known_default() != Some(443)
    {
        return Err("Invalid ChatGPT revocation origin.".into());
    }
    let response = http
        .post(endpoint)
        .send_form([
            ("token", refresh_token),
            ("token_type_hint", "refresh_token"),
            ("client_id", client_id),
        ])
        .map_err(|_| "Cannot revoke the ChatGPT session.")?;
    if response.status().as_u16() != 200 {
        return Err("ChatGPT did not confirm session revocation.".into());
    }
    Ok(())
}

fn error_details(
    mut response: ureq::http::Response<ureq::Body>,
    operation: &str,
) -> (String, String) {
    let status = response.status().as_u16();
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let body: Value = response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_json()
        .unwrap_or(Value::Null);
    let code = body["error"]["code"]
        .as_str()
        .or_else(|| body["error"].as_str())
        .unwrap_or("")
        .to_owned();
    let param = body["error"]["param"].as_str().unwrap_or("");
    let hint = match code.as_str() {
        "subscription_sharing_usage_limit_exceeded" => {
            "Review your app limit at https://chatgpt.com/settings/usage."
        }
        "subscription_sharing_user_not_eligible" => {
            "ChatGPT plan use is unavailable for this account, workspace or region."
        }
        "subscription_sharing_unsupported_capability" => {
            "This ChatGPT plan does not support a requested capability."
        }
        _ if status == 401 => "Continue with the selected ChatGPT account again in Settings.",
        _ if status == 429 => "Check your ChatGPT usage limits and try later.",
        _ if status >= 500 => "ChatGPT is temporarily unavailable; try later.",
        _ => "Check the selected ChatGPT account, permissions and model.",
    };
    (
        format!(
            "{operation} returned HTTP {status} (code: {code}, parameter: {param}, request: {request_id}). {hint}"
        ),
        code,
    )
}

fn api_error(response: ureq::http::Response<ureq::Body>, operation: &str) -> String {
    error_details(response, operation).0
}

pub fn turn(
    client_id: &str,
    model: &str,
    messages: &[Value],
    tools: &[Value],
) -> Result<Value, String> {
    let access = access_token(client_id)?;
    let mut response = client(300)
        .post("https://api.openai.com/v1/responses")
        .header("Authorization", format!("Bearer {access}"))
        .header("Accept", "text/event-stream")
        .send_json(request(model, messages, tools))
        .map_err(|_| "Cannot reach ChatGPT. Check your connection and try again.")?;
    if !response.status().is_success() {
        if response.status().as_u16() == 401 {
            forget_access(client_id, &access)?;
        }
        return Err(api_error(response, "ChatGPT"));
    }
    let reader = BufReader::new(response.body_mut().as_reader().take(32 * 1024 * 1024));
    read_stream(reader)
}

fn request(model: &str, messages: &[Value], tools: &[Value]) -> Value {
    let mut input = Vec::new();
    for message in messages {
        if let Some(output) = message["chatgpt_output"].as_array() {
            input.extend(output.iter().cloned());
        } else if message["role"] == "tool" {
            input.push(json!({"type":"function_call_output", "call_id":message["call_id"], "output":message["content"]}));
        } else if let Some(images) = message["images"].as_array() {
            let mut parts = vec![json!({"type":"input_text", "text":message["content"]})];
            for image in images.iter().filter_map(Value::as_str) {
                parts.push(json!({"type":"input_image", "image_url":format!("data:image/png;base64,{image}")}));
            }
            input.push(json!({"role":"user", "content":parts}));
        } else {
            input.push(json!({"role":message["role"], "content":message["content"]}));
        }
    }
    let functions: Vec<_> = tools
        .iter()
        .map(|tool| {
            let mut spec = tool["function"].clone();
            spec["type"] = json!("function");
            spec["strict"] = json!(false);
            spec
        })
        .collect();
    json!({"model":model, "input":input, "tools":functions, "stream":true, "store":false, "include":["reasoning.encrypted_content"]})
}

fn read_stream(reader: impl BufRead) -> Result<Value, String> {
    let mut data = String::new();
    for line in reader.lines() {
        let line = line.map_err(|_| "ChatGPT stream was interrupted. Try again.")?;
        if line.is_empty() {
            if data.is_empty() {
                continue;
            }
            let event: Value = serde_json::from_str(data.trim_end())
                .map_err(|_| "ChatGPT returned an invalid stream event.")?;
            data.clear();
            match event["type"].as_str() {
                Some("response.completed") => return message(event["response"].clone()),
                Some("response.failed" | "response.incomplete" | "error") => {
                    let code = event["response"]["error"]["code"]
                        .as_str()
                        .or_else(|| event["code"].as_str())
                        .unwrap_or("incomplete_response");
                    return Err(format!(
                        "ChatGPT did not complete the response ({code}). Check ChatGPT Settings → Usage or try again later."
                    ));
                }
                _ => {}
            }
        } else if let Some(part) = line.strip_prefix("data:") {
            data.push_str(part.strip_prefix(' ').unwrap_or(part));
            data.push('\n');
            if data.len() > 16 * 1024 * 1024 {
                return Err("ChatGPT stream event exceeded the supported size.".into());
            }
        }
    }
    Err("ChatGPT stream ended without a completed response. Try again.".into())
}

fn message(response: Value) -> Result<Value, String> {
    if response["status"] != "completed" {
        return Err("ChatGPT returned an incomplete response.".into());
    }
    let output = response["output"]
        .as_array()
        .ok_or("ChatGPT returned no output items.")?;
    let mut text = Vec::new();
    let mut calls = Vec::new();
    for item in output {
        match item["type"].as_str() {
            Some("function_call") => {
                let id = item["call_id"]
                    .as_str()
                    .ok_or("Missing ChatGPT tool call ID.")?;
                let name = item["name"].as_str().ok_or("Missing ChatGPT tool name.")?;
                let arguments: Value = serde_json::from_str(
                    item["arguments"]
                        .as_str()
                        .ok_or("Missing ChatGPT tool arguments.")?,
                )
                .map_err(|_| "ChatGPT returned invalid tool arguments.")?;
                calls.push(json!({"id":id, "function":{"name":name, "arguments":arguments}}));
            }
            Some("message") => {
                for part in item["content"].as_array().into_iter().flatten() {
                    if part["type"] == "output_text"
                        && let Some(s) = part["text"].as_str()
                    {
                        text.push(s);
                    }
                    if part["type"] == "refusal"
                        && let Some(s) = part["refusal"].as_str()
                    {
                        text.push(s);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(
        json!({"role":"assistant", "content":text.join("\n"), "tool_calls":calls, "chatgpt_output":output}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_record(id: &str, expires_at: u64) -> Registration {
        Registration {
            account: Account {
                client_id: id.into(),
                subject: format!("subject-{id}"),
                email: String::new(),
                signed_in: true,
                plan_enabled: true,
            },
            tokens: Some(Tokens {
                access_token: format!("access-{id}"),
                refresh_token: format!("refresh-{id}"),
                id_token: "test-id-token".into(),
                scopes: SCOPES.split_whitespace().map(str::to_owned).collect(),
                expires_at,
            }),
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn rejected_refresh_remains_signed_out_when_persistence_is_blocked() {
        let directory = tempfile::tempdir().unwrap();
        let guard = CredentialGuard {
            _local: CREDENTIALS.lock().unwrap(),
            _file: credential_file_lock(directory.path(), Duration::ZERO).unwrap(),
        };
        let mut record = test_record("revoked", 0);
        record.tokens = None;
        record.account.signed_in = false;
        record.account.plan_enabled = false;
        let vault = Vault {
            host_id: "public-host".into(),
            registrations: vec![record],
        };
        assert_eq!(
            save_refreshed(&guard, &vault, "revoked", || Err(
                "Keychain write blocked".into()
            ))
            .unwrap_err(),
            "Keychain write blocked"
        );
        let accounts = session_value(&guard, |session| Some(session.accounts.clone()))
            .unwrap()
            .unwrap();
        assert!(!accounts[0].signed_in);
        assert!(!accounts[0].plan_enabled);
        assert!(
            session_value(&guard, |session| session.access_token("revoked", 0))
                .unwrap()
                .is_none()
        );
        let context = sign_in_context(&guard, Some("revoked"), || {
            panic!("Continue must not reread Keychain")
        })
        .unwrap();
        assert_eq!(context.existing.unwrap().account.client_id, "revoked");
        clear_session().unwrap();
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn recovery_selects_unexpired_account_and_context_never_rereads_one_time_grant() {
        let directory = tempfile::tempdir().unwrap();
        let guard = CredentialGuard {
            _local: CREDENTIALS.lock().unwrap(),
            _file: credential_file_lock(directory.path(), Duration::ZERO).unwrap(),
        };
        let vault = Vault {
            host_id: "public-host".into(),
            registrations: vec![
                test_record("expired", 0),
                test_record("usable", now().unwrap() + 3600),
            ],
        };
        for selected in [None, Some("missing")] {
            let index = selected_registration(&vault, selected, now().unwrap() + 60).unwrap();
            assert_eq!(vault.registrations[index].account.client_id, "usable");
        }
        guard.remember(&vault).unwrap();
        let context = sign_in_context(&guard, Some("expired"), || {
            panic!("one-time grant must not be reread")
        })
        .unwrap();
        assert_eq!(context.host_id, "public-host");
        let existing = context.existing.unwrap();
        assert_eq!(existing.account.client_id, "expired");
        assert_eq!(existing.identity_hint.as_deref(), Some("test-id-token"));
        assert_eq!(
            resolve_access_token(&guard, "usable", || panic!(
                "must reuse valid account access"
            ))
            .unwrap(),
            "access-usable"
        );
        guard
            .remember(&Vault {
                host_id: "public-host".into(),
                registrations: vec![],
            })
            .unwrap();
        assert!(
            sign_in_context(&guard, None, || panic!(
                "host-only vault must not be reread"
            ))
            .unwrap()
            .existing
            .is_none()
        );
        clear_session().unwrap();
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn verified_grant_survives_silent_denial_and_explicit_retry_merges_current_vault() {
        let directory = tempfile::tempdir().unwrap();
        let guard = CredentialGuard {
            _local: CREDENTIALS.lock().unwrap(),
            _file: credential_file_lock(directory.path(), Duration::ZERO).unwrap(),
        };
        let pending = PendingSignIn {
            cancel: Arc::new(AtomicBool::new(false)),
            host_id: "public-host".into(),
            registration: test_record("new", now().unwrap() + 3600),
        };
        assert!(
            pending
                .save_with(
                    &guard,
                    || Err("Keychain locked".into()),
                    |_| panic!("no read, no write")
                )
                .is_err()
        );
        assert!(
            pending
                .save_with(
                    &guard,
                    || Ok(Vault {
                        host_id: "public-host".into(),
                        registrations: vec![]
                    }),
                    |_| Err("silent write denied".into())
                )
                .is_err()
        );
        let current = Vault {
            host_id: "public-host".into(),
            registrations: vec![test_record("concurrent-account", 0)],
        };
        let saved = pending
            .save_with(
                &guard,
                || Ok(current),
                |vault| {
                    assert_eq!(vault.registrations.len(), 2);
                    assert_eq!(
                        vault.registrations[0]
                            .tokens
                            .as_ref()
                            .unwrap()
                            .refresh_token,
                        "refresh-concurrent-account"
                    );
                    assert_eq!(
                        vault.registrations[1]
                            .tokens
                            .as_ref()
                            .unwrap()
                            .refresh_token,
                        "refresh-new"
                    );
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(saved.client_id, "new");
        let mut changed_host = Vault {
            host_id: "changed-host".into(),
            registrations: vec![],
        };
        assert!(pending.merge(&mut changed_host).is_err());
        let mut wrong_identity = Vault {
            host_id: "public-host".into(),
            registrations: vec![test_record("new", 0)],
        };
        wrong_identity.registrations[0].account.subject = "other-subject".into();
        assert!(pending.merge(&mut wrong_identity).is_err());
        pending.cancel();
        assert!(
            pending
                .save_with(
                    &guard,
                    || panic!("cancelled grant must not read"),
                    |_| panic!("cancelled grant must not save")
                )
                .is_err()
        );
        clear_session().unwrap();
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn authorized_access_is_reusable_without_rereading_the_vault_and_expires() {
        let directory = tempfile::tempdir().unwrap();
        let guard = CredentialGuard {
            _local: CREDENTIALS.lock().unwrap(),
            _file: credential_file_lock(directory.path(), Duration::ZERO).unwrap(),
        };
        let expires_at = now().unwrap() + 3600;
        let vault = Vault {
            host_id: "test-host".into(),
            registrations: vec![Registration {
                account: Account {
                    client_id: "test-client".into(),
                    subject: "test-subject".into(),
                    email: String::new(),
                    signed_in: true,
                    plan_enabled: true,
                },
                tokens: Some(Tokens {
                    access_token: "temporary-access-token".into(),
                    refresh_token: "never-cached-refresh-token".into(),
                    id_token: "never-cached-id-token".into(),
                    scopes: SCOPES.split_whitespace().map(str::to_owned).collect(),
                    expires_at,
                }),
            }],
        };
        guard.invalidate_sessions().unwrap();
        guard.remember(&vault).unwrap();
        drop(vault);
        assert_eq!(
            resolve_access_token(&guard, "test-client", || panic!("must not reread Keychain"))
                .unwrap(),
            "temporary-access-token"
        );
        assert_eq!(
            session_value(&guard, |session| Some(session.accounts.len())).unwrap(),
            Some(1)
        );
        assert_eq!(
            session_value(&guard, |session| session
                .access_token("test-client", expires_at - 61))
            .unwrap()
            .as_deref(),
            Some("temporary-access-token")
        );
        assert!(
            session_value(&guard, |session| session
                .access_token("test-client", expires_at))
            .unwrap()
            .is_none()
        );
        forget_access("test-client", "temporary-access-token").unwrap();
        let rejected_vault = Vault {
            host_id: "test-host".into(),
            registrations: vec![Registration {
                account: Account {
                    client_id: "test-client".into(),
                    subject: "test-subject".into(),
                    email: String::new(),
                    signed_in: true,
                    plan_enabled: true,
                },
                tokens: Some(Tokens {
                    access_token: "temporary-access-token".into(),
                    refresh_token: "never-cached-refresh-token".into(),
                    id_token: "never-cached-id-token".into(),
                    scopes: SCOPES.split_whitespace().map(str::to_owned).collect(),
                    expires_at,
                }),
            }],
        };
        guard.remember(&rejected_vault).unwrap();
        assert_eq!(
            resolve_access_token(&guard, "test-client", || Err(
                "test vault remains protected".into()
            ))
            .unwrap_err(),
            "test vault remains protected"
        );
        REFRESH_REQUIRED.lock().unwrap().remove("test-client");
        clear_session().unwrap();
        assert!(
            session_value(&guard, |session| Some(session.accounts.len()))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn another_process_revision_invalidates_all_cached_account_access() {
        let directory = tempfile::tempdir().unwrap();
        let guard = CredentialGuard {
            _local: CREDENTIALS.lock().unwrap(),
            _file: credential_file_lock(directory.path(), Duration::ZERO).unwrap(),
        };
        guard.invalidate_sessions().unwrap();
        guard.remember(&Vault::default()).unwrap();
        assert!(session_value(&guard, |_| Some(())).unwrap().is_some());
        guard._file.0.set_len(0).unwrap();
        assert!(session_value(&guard, |_| Some(())).unwrap().is_none());
    }

    #[test]
    fn fresh_host_ids_are_unique_uuid_v4_urns() {
        let mut first = Vault::default();
        let mut second = Vault::default();
        assert!(first.prepare_host_id().unwrap());
        assert!(second.prepare_host_id().unwrap());
        assert_ne!(first.host_id, second.host_id);
        for vault in [first, second] {
            let id = uuid::Uuid::parse_str(&vault.host_id).unwrap();
            assert_eq!(id.get_version(), Some(uuid::Version::Random));
            assert_eq!(id.get_variant(), uuid::Variant::RFC4122);
            assert_eq!(vault.host_id, id.urn().to_string());
        }
    }

    #[test]
    fn legacy_host_migration_preserves_registrations_and_persisted_identity() {
        let mut vault: Vault = serde_json::from_value(serde_json::json!({
            "host_id": "mali:test-host",
            "registrations": [{
                "account": {
                    "client_id": "test-client", "subject": "test-subject", "email": "",
                    "signed_in": true, "plan_enabled": true
                },
                "tokens": {
                    "access_token": "test-access", "refresh_token": "test-refresh",
                    "id_token": "test-identity", "scopes": ["openid"], "expires_at": 12345
                }
            }]
        }))
        .unwrap();
        let registrations = serde_json::to_value(&vault.registrations).unwrap();
        assert!(vault.prepare_host_id().unwrap());
        assert_eq!(
            uuid::Uuid::parse_str(&vault.host_id).unwrap().get_version(),
            Some(uuid::Version::Random)
        );
        assert_eq!(
            serde_json::to_value(&vault.registrations).unwrap(),
            registrations
        );
        let saved = serde_json::to_string(&vault).unwrap();
        let mut reloaded: Vault = serde_json::from_str(&saved).unwrap();
        assert!(!reloaded.prepare_host_id().unwrap());
        assert_eq!(serde_json::to_string(&reloaded).unwrap(), saved);
    }

    #[test]
    fn existing_host_ids_are_preserved() {
        for host_id in [
            "urn:uuid:50c7f124-77b7-4e31-b39f-bde235e46bdd",
            "urn:ietf:params:oauth:jwk-thumbprint:sha-256:existing-thumbprint",
            "did:key:existing-key",
        ] {
            let mut vault = Vault {
                host_id: host_id.into(),
                ..Vault::default()
            };
            assert!(!vault.prepare_host_id().unwrap());
            assert_eq!(vault.host_id, host_id);
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn credential_file_lock_serializes_independent_handles_and_releases() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let first = credential_file_lock(directory.path(), Duration::ZERO).unwrap();
        let _inherited_descriptor = first.0.try_clone().unwrap();
        assert_eq!(
            first.0.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(credential_file_lock(directory.path(), Duration::ZERO).is_err());
        drop(first);
        assert!(credential_file_lock(directory.path(), Duration::ZERO).is_ok());
        let symlink_directory = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(
            directory.path().join("credentials.lock"),
            symlink_directory.path().join("credentials.lock"),
        )
        .unwrap();
        assert!(credential_file_lock(symlink_directory.path(), Duration::ZERO).is_err());
    }

    #[test]
    fn signed_identity_rejects_bad_signature_issuer_audience_expiry_and_nonce() {
        use jsonwebtoken::{EncodingKey, Header, encode};
        use rsa::{
            RsaPrivateKey, pkcs1::EncodeRsaPrivateKey, rand_core::OsRng, traits::PublicKeyParts,
        };
        let pair = RsaPrivateKey::new(&mut OsRng, 2048).unwrap();
        let der = pair.to_pkcs1_der().unwrap();
        let signer = EncodingKey::from_rsa_der(der.as_bytes());
        let keys: JwkSet = serde_json::from_value(json!({"keys":[{
            "kty":"RSA", "alg":"RS256", "use":"sig", "kid":"signing-key",
            "n":URL_SAFE_NO_PAD.encode(pair.n().to_bytes_be()),
            "e":URL_SAFE_NO_PAD.encode(pair.e().to_bytes_be())
        }]}))
        .unwrap();
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some("signing-key".into());
        let sign = |claims: &Value| encode(&header, claims, &signer).unwrap();
        let claims = json!({"iss":ISSUER,"aud":"oaiapp_test","sub":"test-user", "exp":now().unwrap()+3600,"nonce":"test-nonce"});
        let check = |token: &str| {
            verify_identity_with_keys(
                token,
                "oaiapp_test",
                Some("test-nonce"),
                &keys,
                "signing-key",
            )
        };
        let valid = sign(&claims);
        assert!(check(&valid).is_ok());
        for (field, bad) in [
            ("iss", json!("https://wrong.example")),
            ("aud", json!("another-client")),
            ("exp", json!(now().unwrap() - 3600)),
            ("nonce", json!("different-nonce")),
        ] {
            let mut altered = claims.clone();
            altered[field] = bad;
            assert!(check(&sign(&altered)).is_err(), "{field}");
        }
        let mut corrupted = valid.into_bytes();
        let offset = corrupted.iter().rposition(|b| *b == b'.').unwrap() + 1;
        corrupted[offset] = if corrupted[offset] == b'A' {
            b'B'
        } else {
            b'A'
        };
        assert!(check(std::str::from_utf8(&corrupted).unwrap()).is_err());
        assert!(
            verify_identity_with_keys(
                &sign(&claims),
                "oaiapp_test",
                Some("test-nonce"),
                &keys,
                "unknown-key"
            )
            .is_err()
        );
    }

    #[test]
    fn callback_requires_state_and_issued_client_and_rejects_rebinding() {
        let uri = "http://127.0.0.1:1234/auth/callback";
        assert_eq!(
            callback(
                "/auth/callback?state=s&code=c&client_id=oaiapp_abc",
                uri,
                "s",
                None
            )
            .unwrap(),
            ("c".into(), "oaiapp_abc".into())
        );
        assert!(
            callback(
                "/auth/callback?state=bad&code=c&client_id=oaiapp_abc",
                uri,
                "s",
                None
            )
            .is_err()
        );
        assert!(callback("/auth/callback?state=s&code=c", uri, "s", None).is_err());
        assert!(
            callback(
                "/auth/callback?state=s&state=s&code=c",
                uri,
                "s",
                Some("oaiapp_abc")
            )
            .is_err()
        );
        assert!(
            callback(
                "/auth/callback?state=s&code=c&client_id=oaiapp_other",
                uri,
                "s",
                Some("oaiapp_abc")
            )
            .is_err()
        );
        assert!(callback("/auth/callback?state=s&error=access_denied", uri, "s", None).is_err());
        assert!(
            callback(
                "/auth/callback?state=s&code=c",
                uri,
                "s",
                Some("oaiapp_abc")
            )
            .is_ok()
        );
    }

    #[test]
    fn identity_requires_nonce_and_authorized_party() {
        let identity = || Identity {
            sub: "subject".into(),
            email: String::new(),
            nonce: Some("nonce".into()),
            azp: None,
            aud: json!("oaiapp_a"),
        };
        assert!(validate_identity(identity(), "oaiapp_a", Some("nonce")).is_ok());
        assert!(validate_identity(identity(), "oaiapp_a", Some("other")).is_err());
        let mut multiple = identity();
        multiple.aud = json!(["oaiapp_a", "another"]);
        assert!(validate_identity(multiple.clone(), "oaiapp_a", Some("nonce")).is_err());
        multiple.azp = Some("oaiapp_a".into());
        assert!(validate_identity(multiple, "oaiapp_a", Some("nonce")).is_ok());
    }

    #[test]
    fn catalog_filters_hidden_models_preserving_account_order() {
        let models = parse_models(json!({"models":[
            {"slug":"b","display_name":"B","visibility":"list"},
            {"slug":"hidden","visibility":"hide"},
            {"slug":"a","display_name":"A","visibility":"list"}]}))
        .unwrap();
        assert_eq!(
            models.iter().map(|m| m.slug.as_str()).collect::<Vec<_>>(),
            vec!["b", "a"]
        );
        assert!(parse_models(json!({"data":[]})).is_err());
    }

    #[test]
    fn stream_requires_terminal_success_even_after_text() {
        let incomplete = b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n";
        assert!(read_stream(&incomplete[..]).is_err());
        let failed = b"data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"subscription_sharing_usage_limit_exceeded\"}}}\n\n";
        assert!(
            read_stream(&failed[..])
                .unwrap_err()
                .contains("subscription_sharing_usage_limit_exceeded")
        );
        let done = b"data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[]}}\n\n";
        assert_eq!(read_stream(&done[..]).unwrap()["role"], "assistant");
    }

    #[test]
    fn tool_roundtrip_preserves_reasoning_call_id_and_images() {
        let items = json!([{"type":"reasoning","encrypted_content":"opaque"},{"type":"function_call","call_id":"c1","name":"read_file","arguments":"{\"filename\":\"a.md\"}"}]);
        let assistant = message(json!({"status":"completed","output":items})).unwrap();
        assert_eq!(
            assistant["tool_calls"][0]["function"]["arguments"]["filename"],
            "a.md"
        );
        let body = request(
            "model",
            &[
                json!({"role":"user","content":"Desktop","images":["iVBOR"]}),
                assistant,
                json!({"role":"tool","call_id":"c1","content":"result"}),
            ],
            &[json!({"function":{"name":"read_file"}})],
        );
        assert_eq!(body["input"][0]["content"][1]["type"], "input_image");
        assert_eq!(body["input"][1], items[0]);
        assert_eq!(body["input"][2], items[1]);
        assert_eq!(
            body["input"][3],
            json!({"type":"function_call_output","call_id":"c1","output":"result"})
        );
        assert_eq!(body["store"], false);
        assert_eq!(body["stream"], true);
        assert_eq!(body["tools"][0]["strict"], false);
    }

    #[test]
    fn refresh_retains_scopes_but_requires_rotating_refresh_token() {
        let old = Tokens {
            access_token: "old".into(),
            refresh_token: "refresh".into(),
            id_token: "id".into(),
            scopes: SCOPES.split_whitespace().map(str::to_owned).collect(),
            expires_at: 0,
        };
        let fresh = make_tokens(
            TokenResponse {
                access_token: "new".into(),
                refresh_token: "replacement".into(),
                id_token: None,
                token_type: "Bearer".into(),
                expires_in: 3600,
                scope: None,
            },
            Some(&old),
        )
        .unwrap();
        assert!(has_plan(&fresh));
        assert_eq!(fresh.refresh_token, "replacement");
        assert_eq!(fresh.id_token, "id");
    }
}
