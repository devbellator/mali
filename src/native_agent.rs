use crate::providers::Backend;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

const MAX_OUTPUT: usize = 32 * 1024 * 1024;
const MAX_LINE: usize = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(600);

fn cli_name(backend: Backend) -> Result<&'static str, String> {
    match backend {
        Backend::Claude => Ok("claude"),
        Backend::Grok => Ok("grok"),
        Backend::Google => Ok("agy"),
        _ => Err("Choose a provider that supports its native agent.".into()),
    }
}

fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
}

pub fn program(backend: Backend) -> Result<PathBuf, String> {
    let name = cli_name(backend)?;
    let mut directories = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        directories.extend([
            home.join(".local/bin"),
            home.join(".npm-global/bin"),
            home.join(".bun/bin"),
            home.join(".antigravity/antigravity/bin"),
        ]);
    }
    directories.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    if let Some(paths) = std::env::var_os("PATH") {
        directories.extend(std::env::split_paths(&paths).filter(|p| p.is_absolute()));
    }
    directories
        .into_iter()
        .map(|directory| directory.join(name))
        .find(|p| executable(p))
        .ok_or_else(|| {
            format!("Install the official {name} CLI, then sign in from Mali’s Settings.")
        })
}

fn clean_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.env_clear();
    for key in [
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "LANG",
        "LC_ALL",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    // Preserve executable discovery for the CLI and the task-scoped MCP subprocess, never provider credentials.
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut directories = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        directories.push(PathBuf::from(home).join(".local/bin"));
    }
    directories.extend(std::env::split_paths(&path).filter(|p| p.is_absolute()));
    if let Ok(path) = std::env::join_paths(directories) {
        command.env("PATH", path);
    }
    command.env("TERM", "dumb");
    command
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn sign_in(backend: Backend) -> Result<(), String> {
    let path = program(backend)?;
    let args: &[&str] = match backend {
        Backend::Claude => &["auth", "login"],
        Backend::Grok => &["login"],
        Backend::Google => &["acp", "--login"],
        _ => return Err("This connection has no native sign-in flow.".into()),
    };
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut file = tempfile::Builder::new()
            .prefix("mali-sign-in-")
            .suffix(".command")
            .tempfile()
            .map_err(|_| "Cannot create a private provider sign-in launcher.")?;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .map_err(|_| "Cannot protect the provider sign-in launcher.")?;
        let clean = clean_command(&path);
        let mut env = Vec::new();
        for (key, value) in clean.get_envs() {
            if let Some(value) = value {
                env.push(quote(&format!(
                    "{}={}",
                    key.to_string_lossy(),
                    value.to_string_lossy()
                )));
            }
        }
        writeln!(
            file,
            "#!/bin/sh\n/bin/rm -- \"$0\"\nexec /usr/bin/env -i {} {} {}",
            env.join(" "),
            quote(&path.to_string_lossy()),
            args.iter().map(|s| quote(s)).collect::<Vec<_>>().join(" ")
        )
        .map_err(|_| "Cannot write the provider sign-in launcher.")?;
        let (_, script) = file
            .keep()
            .map_err(|_| "Cannot keep the sign-in launcher open.")?;
        let status = Command::new("/usr/bin/open")
            .args(["-a", "Terminal"])
            .arg(&script)
            .status()
            .map_err(|_| "Cannot open Terminal for provider sign-in.")?;
        if !status.success() {
            let _ = std::fs::remove_file(script);
            return Err("Open Terminal and sign in with the provider’s official CLI.".into());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, args);
        Err("Native provider sign-in currently requires macOS Terminal.".into())
    }
}

struct Process {
    child: Child,
    input: Option<SyncSender<Vec<u8>>>,
    output: Receiver<Result<Vec<u8>, String>>,
    deadline: Instant,
    total: usize,
}

impl Process {
    fn spawn(mut command: Command) -> Result<Self, String> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command
            .spawn()
            .map_err(|_| "Cannot launch the provider CLI. Check its installation in Settings.")?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Provider CLI has no output pipe.")?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or("Provider CLI has no input pipe.")?;
        let (input, writes) = mpsc::sync_channel::<Vec<u8>>(8);
        std::thread::spawn(move || {
            while let Ok(bytes) = writes.recv() {
                if stdin.write_all(&bytes).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let (sender, output) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                let result = (&mut reader)
                    .take((MAX_LINE + 1) as u64)
                    .read_until(b'\n', &mut line);
                match result {
                    Ok(0) => break,
                    Ok(_) if line.len() > MAX_LINE => {
                        let _ = sender.send(Err(
                            "Provider CLI output line exceeded the supported size.".into(),
                        ));
                        break;
                    }
                    Ok(_) => {
                        if sender.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = sender.send(Err("Cannot read the provider CLI response.".into()));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            input: Some(input),
            output,
            deadline: Instant::now() + TIMEOUT,
            total: 0,
        })
    }

    fn write(&self, bytes: Vec<u8>) -> Result<(), String> {
        if bytes.len() > MAX_LINE {
            return Err("The provider request is too large.".into());
        }
        self.input
            .as_ref()
            .ok_or("Provider input is closed.")?
            .try_send(bytes)
            .map_err(|_| "The provider CLI stopped reading requests.".into())
    }

    fn json(&self, message: Value) -> Result<(), String> {
        let mut bytes =
            serde_json::to_vec(&message).map_err(|_| "Cannot encode the provider request.")?;
        bytes.push(b'\n');
        self.write(bytes)
    }

    fn read(&mut self) -> Result<Option<Vec<u8>>, String> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("The provider agent timed out. Start a smaller task or try again.".into());
        }
        match self.output.recv_timeout(remaining) {
            Ok(result) => {
                let bytes = result?;
                self.total = self.total.saturating_add(bytes.len());
                if self.total > MAX_OUTPUT {
                    return Err("Provider output exceeded the supported size.".into());
                }
                Ok(Some(bytes))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                Err("The provider agent timed out. Try again.".into())
            }
        }
    }

    fn exit(&mut self) -> Result<(), String> {
        loop {
            if let Some(status) = self
                .child
                .try_wait()
                .map_err(|_| "Cannot check provider process status.")?
            {
                return if status.success() {
                    Ok(())
                } else {
                    Err("The provider CLI stopped with an error. Check its sign-in and subscription in Settings.".into())
                };
            }
            if Instant::now() >= self.deadline {
                return Err("The provider CLI did not finish in time.".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.input.take();
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            // The dedicated process group contains the provider and its MCP children.
            unsafe {
                kill(-(self.child.id() as i32), 9);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn run(
    backend: Backend,
    cwd: &Path,
    prompt: &str,
    mcp: &Value,
    permission: impl Fn(&str) -> bool,
) -> Result<String, String> {
    if prompt.len() > 1024 * 1024 {
        return Err("This task is too large for the native provider agent.".into());
    }
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err("Choose an existing teammate workspace.".into());
    }
    if mcp["name"] != "mali"
        || !mcp["command"]
            .as_str()
            .is_some_and(|s| Path::new(s).is_absolute())
    {
        return Err("The native agent requires Mali’s task-scoped MCP server.".into());
    }
    let path = program(backend)?;
    match backend {
        Backend::Claude => claude(path, cwd, prompt, mcp),
        Backend::Grok | Backend::Google => acp(path, backend, cwd, prompt, mcp, permission),
        _ => Err("This provider does not use a native subscription agent.".into()),
    }
}

fn require_claude_subscription(status: &Value) -> Result<(), String> {
    if status["loggedIn"] == true && status["authMethod"] == "claude.ai" {
        Ok(())
    } else {
        Err("Claude requires a Claude subscription account. Choose Sign in with Claude in Mali’s Settings; API-key billing is disabled on this connection.".into())
    }
}

fn claude(path: PathBuf, cwd: &Path, prompt: &str, mcp: &Value) -> Result<String, String> {
    let mut status_command = clean_command(&path);
    status_command.current_dir(cwd).args(["auth", "status"]);
    let mut status_process = Process::spawn(status_command)?;
    status_process.input.take();
    let mut status_output = Vec::new();
    while let Some(bytes) = status_process.read()? {
        status_output.extend(bytes);
    }
    status_process.exit()?;
    let account: Value = serde_json::from_slice(&status_output).map_err(
        |_| "Cannot check Claude’s subscription sign-in. Update Claude Code and sign in again.",
    )?;
    require_claude_subscription(&account)?;
    let env = mcp["env"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            Ok((
                entry["name"]
                    .as_str()
                    .ok_or("Invalid MCP environment name.")?
                    .to_owned(),
                entry["value"]
                    .as_str()
                    .ok_or("Invalid MCP environment value.")?
                    .to_owned(),
            ))
        })
        .collect::<Result<std::collections::BTreeMap<_, _>, String>>()?;
    let config =
        json!({"mcpServers":{"mali":{"command":mcp["command"], "args":mcp["args"], "env":env}}});
    let mut command = clean_command(&path);
    command
        .current_dir(cwd)
        .args([
            "-p",
            "--restricted",
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
        ])
        .arg(
            serde_json::to_string(&config)
                .map_err(|_| "Cannot encode Mali’s provider tool configuration.")?,
        )
        .args([
            "--allowedTools",
            "mcp__mali__*",
            "--no-session-persistence",
            "--output-format",
            "json",
        ]);
    let mut process = Process::spawn(command)?;
    process.write(prompt.as_bytes().to_vec())?;
    process.input.take();
    let mut output = Vec::new();
    while let Some(bytes) = process.read()? {
        output.extend(bytes);
    }
    process.exit()?;
    let value: Value = serde_json::from_slice(&output)
        .map_err(|_| "Claude returned an invalid response. Update the official Claude Code CLI.")?;
    if value["is_error"] == true {
        return Err(
            "Claude could not complete this task. Check Claude Code’s account and usage limits."
                .into(),
        );
    }
    value["result"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or("Claude returned no final answer.".into())
}

struct Acp {
    process: Process,
    next_id: u64,
    session: Option<String>,
    text: String,
}

impl Acp {
    fn request(
        &mut self,
        method: &str,
        params: Value,
        permission: &impl Fn(&str) -> bool,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.process
            .json(json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}))?;
        while let Some(bytes) = self.process.read()? {
            let message: Value = serde_json::from_slice(&bytes)
                .map_err(|_| "The provider returned invalid ACP JSON. Update its official CLI.")?;
            if message["jsonrpc"] != "2.0" {
                return Err("The provider returned an unsupported protocol response.".into());
            }
            if let Some(method) = message["method"].as_str() {
                if let Some(response) = self.handle(method, &message, permission)? {
                    self.process.json(response)?;
                }
            } else if message["id"] == id {
                if message.get("error").is_some() {
                    let code = message["error"]["code"].as_i64().unwrap_or(0);
                    return Err(format!(
                        "The provider rejected {method} (ACP {code}). Check its sign-in, subscription and CLI version."
                    ));
                }
                return message
                    .get("result")
                    .cloned()
                    .ok_or("Provider ACP response has no result.".into());
            }
        }
        Err(
            "The provider agent exited before completing the task. Check its sign-in in Settings."
                .into(),
        )
    }

    fn handle(
        &mut self,
        method: &str,
        message: &Value,
        permission: &impl Fn(&str) -> bool,
    ) -> Result<Option<Value>, String> {
        let id = message.get("id");
        let params = &message["params"];
        if self
            .session
            .as_deref()
            .is_some_and(|expected| params["sessionId"].as_str() != Some(expected))
        {
            return Err("Provider ACP session identity did not match.".into());
        }
        if method == "session/update" && id.is_none() {
            let update = &params["update"];
            if update["sessionUpdate"] == "agent_message_chunk"
                && update["content"]["type"] == "text"
                && let Some(text) = update["content"]["text"].as_str()
            {
                if self.text.len().saturating_add(text.len()) > MAX_OUTPUT {
                    return Err("Provider reply exceeded the supported size.".into());
                }
                self.text.push_str(text);
            }
            return Ok(None);
        }
        if let Some(id) = id {
            if method == "session/request_permission" {
                let outcome = permission_outcome(params, permission);
                return Ok(Some(
                    json!({"jsonrpc":"2.0", "id":id, "result":{"outcome":outcome}}),
                ));
            }
            // File and terminal capabilities were not advertised; no fallback execution is permitted.
            return Ok(Some(
                json!({"jsonrpc":"2.0", "id":id, "error":{"code":-32601,"message":"Mali does not provide this client capability."}}),
            ));
        }
        Ok(None)
    }
}

fn permission_outcome(params: &Value, permission: &impl Fn(&str) -> bool) -> Value {
    let option = params["options"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["kind"] == "allow_once")
        .and_then(|o| o["optionId"].as_str());
    if let Some(option) = option {
        let title = params["toolCall"]["title"]
            .as_str()
            .unwrap_or("Provider agent requests permission for a tool action.");
        let details = serde_json::to_string(&params["toolCall"]["rawInput"]).unwrap_or_default();
        let display = format!("{title}\n{details}");
        if permission(&display) {
            return json!({"outcome":"selected", "optionId":option});
        }
    }
    json!({"outcome":"cancelled"})
}

fn require_google_account_settings(settings: &Value) -> Result<(), String> {
    let method = settings["auth"]["type"]
        .as_str()
        .unwrap_or("oauth-personal");
    if settings["modelProvider"] == "gemini"
        || !settings["gcp"].is_null()
        || !matches!(method, "oauth-personal" | "oauth-business")
    {
        return Err("Google’s CLI is configured for API or Cloud billing. Sign in with a Google account in Antigravity CLI and remove the API/Cloud routing settings before using this connection.".into());
    }
    Ok(())
}

fn check_google_settings() -> Result<(), String> {
    let home = std::env::var_os("HOME").ok_or("Cannot locate Google’s account settings.")?;
    let path = PathBuf::from(home).join(".gemini/antigravity-cli/settings.json");
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("Cannot check Google’s account billing settings.".into()),
    };
    let settings: Value = serde_json::from_reader(file.take(2 * 1024 * 1024)).map_err(
        |_| "Cannot validate Google’s account settings. Check Antigravity CLI settings.json.",
    )?;
    require_google_account_settings(&settings)
}

fn acp(
    path: PathBuf,
    backend: Backend,
    cwd: &Path,
    prompt: &str,
    mcp: &Value,
    permission: impl Fn(&str) -> bool,
) -> Result<String, String> {
    let mut command = clean_command(&path);
    command.current_dir(cwd);
    if backend == Backend::Grok {
        command.args([
            "--no-auto-update",
            "--sandbox",
            "workspace",
            "agent",
            "stdio",
        ]);
    } else {
        check_google_settings()?;
        command.args(["acp", "--sandbox", "--disable-telemetry"]);
    }
    let mut acp = Acp {
        process: Process::spawn(command)?,
        next_id: 0,
        session: None,
        text: String::new(),
    };
    let initialized = acp.request("initialize", json!({"protocolVersion":1, "clientCapabilities":{}, "clientInfo":{"name":"mali", "version":env!("CARGO_PKG_VERSION")}}), &permission)?;
    if initialized["protocolVersion"] != 1 {
        return Err(
            "The provider CLI does not support Mali’s ACP protocol version. Update its CLI.".into(),
        );
    }
    if backend == Backend::Grok {
        if !initialized["authMethods"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|m| m["id"] == "cached_token")
        {
            return Err(
                "Grok requires a saved account login. Continue with Grok in Mali’s Settings."
                    .into(),
            );
        }
        acp.request(
            "authenticate",
            json!({"methodId":"cached_token", "_meta":{"headless":true}}),
            &permission,
        )?;
    }
    let session = acp.request(
        "session/new",
        json!({"cwd":cwd, "mcpServers":[mcp]}),
        &permission,
    )?;
    let session_id = session["sessionId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("The provider returned no ACP session ID.")?
        .to_owned();
    acp.session = Some(session_id.clone());
    let completed = acp.request(
        "session/prompt",
        json!({"sessionId":session_id, "prompt":[{"type":"text", "text":prompt}]}),
        &permission,
    )?;
    if completed["stopReason"] != "end_turn" {
        return Err("The provider stopped before completing the turn. Review permissions or usage limits and try again.".into());
    }
    if acp.text.trim().is_empty() {
        return Err("The provider completed the turn without a text reply.".into());
    }
    Ok(acp.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_account_route_rejects_explicit_api_and_cloud_settings() {
        assert!(require_google_account_settings(&json!({})).is_ok());
        assert!(
            require_google_account_settings(&json!({"auth":{"type":"oauth-personal"}})).is_ok()
        );
        for bad in [
            json!({"modelProvider":"gemini"}),
            json!({"gcp":{"project":"project"}}),
            json!({"auth":{"type":"agent-platform"}}),
            json!({"auth":{"type":"gemini-api-key"}}),
        ] {
            assert!(require_google_account_settings(&bad).is_err());
        }
    }

    #[test]
    fn subscription_route_rejects_api_billing_and_unknown_auth() {
        assert!(
            require_claude_subscription(&json!({"loggedIn":true,"authMethod":"claude.ai"})).is_ok()
        );
        for method in [
            "api_key",
            "api_key_helper",
            "third_party",
            "oauth_token",
            "none",
        ] {
            assert!(
                require_claude_subscription(&json!({"loggedIn":true,"authMethod":method})).is_err()
            );
        }
        assert!(
            require_claude_subscription(&json!({"loggedIn":false,"authMethod":"claude.ai"}))
                .is_err()
        );
    }

    #[test]
    fn permission_only_approves_allow_once_and_respects_denial() {
        let params = json!({"toolCall":{"title":"Read document"},"options":[
            {"optionId":"forever","kind":"allow_always"}, {"optionId":"once","kind":"allow_once"}]});
        assert_eq!(
            permission_outcome(&params, &|_| true),
            json!({"outcome":"selected","optionId":"once"})
        );
        assert_eq!(
            permission_outcome(&params, &|_| false),
            json!({"outcome":"cancelled"})
        );
        assert_eq!(
            permission_outcome(
                &json!({"options":[{"optionId":"forever","kind":"allow_always"}]}),
                &|_| panic!("must not ask for always permission")
            ),
            json!({"outcome":"cancelled"})
        );
    }

    #[test]
    fn shell_quote_preserves_spaces_quotes_and_substitutions() {
        assert_eq!(quote("a'b $(cmd)"), "'a'\\''b $(cmd)'");
    }

    #[test]
    fn provider_environment_has_no_inherited_credentials_or_endpoint_overrides() {
        let command = clean_command(Path::new("/bin/echo"));
        let env: Vec<_> = command
            .get_envs()
            .filter_map(|(k, v)| v.map(|_| k.to_string_lossy().to_string()))
            .collect();
        for secret in [
            "ANTHROPIC_API_KEY",
            "XAI_API_KEY",
            "GOOGLE_API_KEY",
            "GEMINI_API_KEY",
            "OPENAI_API_KEY",
            "ANTHROPIC_BASE_URL",
            "GOOGLE_CLOUD_PROJECT",
            "CLAUDE_CODE_USE_BEDROCK",
        ] {
            assert!(!env.iter().any(|k| k == secret));
        }
    }

    #[cfg(unix)]
    fn fake(script: &str) -> (tempfile::NamedTempFile, Command) {
        use std::os::unix::fs::PermissionsExt;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(file, "#!/bin/sh\n{script}").unwrap();
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let command = Command::new(file.path());
        (file, command)
    }

    #[test]
    #[cfg(unix)]
    fn subprocess_stdin_output_and_exit_are_bounded_and_reaped() {
        let (_file, command) = fake("IFS= read -r line\nprintf '%s\\n' \"$line\"");
        let mut process = Process::spawn(command).unwrap();
        process.write(b"hello\n".to_vec()).unwrap();
        process.input.take();
        assert_eq!(process.read().unwrap().unwrap(), b"hello\n");
        assert!(process.read().unwrap().is_none());
        process.exit().unwrap();
        assert!(process.child.try_wait().unwrap().is_some());
    }

    #[test]
    #[cfg(unix)]
    fn timeout_kills_and_reaps_process() {
        let (_file, command) = fake("exec /bin/sleep 60");
        let mut process = Process::spawn(command).unwrap();
        process.deadline = Instant::now() + Duration::from_millis(20);
        assert!(process.read().unwrap_err().contains("timed out"));
        let start = Instant::now();
        drop(process);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    #[cfg(unix)]
    fn grok_fixture_initializes_authenticates_and_starts_mali_session() {
        let script = r#"
case "$*" in '--no-auto-update --sandbox workspace agent stdio') ;; *) exit 10 ;; esac
IFS= read -r request
case "$request" in *initialize*clientCapabilities*) ;; *) exit 11 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"cached_token"}]}}'
IFS= read -r request
case "$request" in *authenticate*headless*true*cached_token*) ;; *) exit 12 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{}}'
IFS= read -r request
case "$request" in *session/new*mcpServers*|*mcpServers*session/new*) ;; *) exit 13 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"sessionId":"fixture-session"}}'
IFS= read -r request
case "$request" in *session/prompt*hello*|*hello*session/prompt*) ;; *) exit 14 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"fixture-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Fixture reply"}}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}'
"#;
        let (file, _) = fake(script);
        let workspace = tempfile::tempdir().unwrap();
        let mcp = json!({"name":"mali","command":"/bin/echo","args":[],"env":[]});
        assert_eq!(
            acp(
                file.path().to_owned(),
                Backend::Grok,
                workspace.path(),
                "hello",
                &mcp,
                |_| false
            )
            .unwrap(),
            "Fixture reply"
        );
    }

    #[test]
    #[cfg(unix)]
    fn claude_fixture_checks_account_then_uses_restricted_mali_only_tools() {
        let script = r#"
if [ "$1" = auth ]; then
  printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai"}'
  exit 0
fi
case "$*" in *--restricted*--tools*--strict-mcp-config*--mcp-config*mali*--allowedTools*mcp__mali__*) ;; *) exit 20 ;; esac
prompt=$(/bin/cat)
[ "$prompt" = hello ] || exit 21
printf '%s\n' '{"is_error":false,"result":"Fixture reply"}'
"#;
        let (file, _) = fake(script);
        let workspace = tempfile::tempdir().unwrap();
        let mcp = json!({"name":"mali","command":"/bin/echo","args":[],"env":[]});
        assert_eq!(
            claude(file.path().to_owned(), workspace.path(), "hello", &mcp).unwrap(),
            "Fixture reply"
        );
    }

    #[test]
    #[cfg(unix)]
    fn acp_roundtrip_consumes_chunks_permissions_and_rejects_filesystem() {
        let script = r#"
IFS= read -r request
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello"}}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":"file","method":"fs/read_text_file","params":{"sessionId":"s","path":"/secret"}}'
IFS= read -r reply
case "$reply" in *-32601*) ;; *) exit 2 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":"allow","method":"session/request_permission","params":{"sessionId":"s","toolCall":{"title":"Read"},"options":[{"kind":"allow_once","optionId":"once"}]}}'
IFS= read -r reply
case "$reply" in *once*) ;; *) exit 3 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}'
"#;
        let (_file, command) = fake(script);
        let mut acp = Acp {
            process: Process::spawn(command).unwrap(),
            next_id: 0,
            session: Some("s".into()),
            text: String::new(),
        };
        let result = acp.request("session/prompt", json!({}), &|_| true).unwrap();
        assert_eq!(result["stopReason"], "end_turn");
        assert_eq!(acp.text, "Hello");
    }
}
