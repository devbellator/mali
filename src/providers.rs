use crate::keys;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    #[default]
    Local,
    OllamaAccount,
    OllamaKey,
    Xai,
    ChatGpt,
    Claude,
    Grok,
    Google,
}

impl Backend {
    pub const SUBSCRIPTIONS: &'static [Self] = &[
        #[cfg(target_os = "macos")]
        Self::ChatGpt,
        #[cfg(unix)]
        Self::Claude,
        #[cfg(unix)]
        Self::Grok,
        #[cfg(unix)]
        Self::Google,
        Self::OllamaAccount,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "Ollama on this device",
            Self::OllamaAccount => "Ollama account",
            Self::OllamaKey => "Ollama Cloud API",
            Self::Xai => "xAI API key",
            Self::ChatGpt => "ChatGPT",
            Self::Claude => "Claude Code",
            Self::Grok => "Grok",
            Self::Google => "Google Antigravity",
        }
    }

    pub fn is_native(self) -> bool {
        matches!(self, Self::Claude | Self::Grok | Self::Google)
    }

    pub fn key_name(self) -> Option<&'static str> {
        match self {
            Self::OllamaKey => Some("OLLAMA_API_KEY"),
            Self::Xai => Some("XAI_API_KEY"),
            _ => None,
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::Local | Self::ChatGpt | Self::Claude | Self::Grok | Self::Google => "",
            Self::OllamaAccount => "gemma4:cloud",
            Self::OllamaKey => "gemma4:31b",
            Self::Xai => "grok-4.7",
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    pub backend: Backend,
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account_name: String,
}

impl Connection {
    pub fn for_backend(backend: Backend) -> Self {
        Self {
            backend,
            model: backend.default_model().into(),
            ..Self::default()
        }
    }

    pub fn label(&self) -> String {
        if self.backend == Backend::ChatGpt {
            if !self.account_name.is_empty() {
                return format!("ChatGPT · {}", self.account_name);
            }
            if !self.account.is_empty() {
                let start = self
                    .account
                    .char_indices()
                    .nth_back(7)
                    .map_or(0, |(i, _)| i);
                return format!("ChatGPT · …{}", &self.account[start..]);
            }
        }
        self.backend.label().into()
    }

    pub fn same_provider(&self, other: &Self) -> bool {
        self.backend == other.backend
            && (self.backend != Backend::ChatGpt || self.account == other.account)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.backend == Backend::ChatGpt
            && (self.account.is_empty()
                || self.account.len() > 512
                || self.account.contains(char::is_whitespace))
        {
            return Err("Choose a ChatGPT account in Settings.".into());
        }
        if !self.backend.is_native() && self.backend != Backend::Local {
            validate_model(&self.model)?;
        }
        Ok(())
    }
}

pub fn validate_model(model: &str) -> Result<(), String> {
    if model.is_empty()
        || model.len() > 200
        || model.contains(|c: char| c.is_whitespace() || c.is_control())
    {
        return Err("Enter a model identifier of up to 200 bytes without spaces.".into());
    }
    Ok(())
}

pub struct Session {
    client: ureq::Agent,
    backend: Backend,
    key: Option<String>,
    account: String,
    endpoint: String,
    model: String,
}

impl Session {
    pub fn new(connection: Connection, port: u16) -> Result<Self, String> {
        let backend = connection.backend;
        let key = backend.key_name().map(|_| keys::get(backend)).transpose()?;
        let endpoint = match backend {
            Backend::Local | Backend::OllamaAccount => format!("http://127.0.0.1:{port}/api/chat"),
            Backend::OllamaKey => "https://ollama.com/api/chat".into(),
            Backend::Xai => "https://api.x.ai/v1/responses".into(),
            Backend::ChatGpt => String::new(),
            Backend::Claude | Backend::Grok | Backend::Google => {
                return Err("This connection requires its provider’s agent client.".into());
            }
        };
        let client = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .proxy(None)
                .max_redirects(0)
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_global(Some(Duration::from_secs(300)))
                .build(),
        );
        Ok(Self {
            client,
            backend,
            key,
            account: connection.account,
            endpoint,
            model: connection.model,
        })
    }

    pub fn turn(&self, messages: &[Value], tools: &[Value]) -> Result<Value, String> {
        if self.backend == Backend::ChatGpt {
            return crate::chatgpt::turn(&self.account, &self.model, messages, tools);
        }
        let payload = if self.backend == Backend::Xai {
            xai_request(&self.model, messages, tools)
        } else {
            json!({"model":self.model, "messages":messages, "tools":tools, "stream":false})
        };
        let mut req = self.client.post(&self.endpoint);
        if let Some(key) = &self.key {
            req = req.header("Authorization", format!("Bearer {key}"));
        }
        let name = self.backend.label();
        let mut response = req.send_json(payload).map_err(|e| {
            format!(
                "Cannot reach {name} at {}. Check the connection in Settings. {e}",
                self.endpoint
            )
        })?;
        let status = response.status();
        if !status.is_success() {
            let hint = match status.as_u16() {
                401 | 403 => "Check your key or sign in to Ollama, then check model access.",
                402 | 429 => "Check your provider’s billing, usage limit, and available balance.",
                404 => "Choose an available model below the message box.",
                _ => "Check that the model is available and supports tools.",
            };
            return Err(format!(
                "{name} returned {status} for {}. {hint}",
                self.model
            ));
        }
        let body: Value = response
            .body_mut()
            .read_json()
            .map_err(|e| format!("Invalid response from {name}: {e}"))?;
        if self.backend == Backend::Xai {
            return xai_message(body);
        }
        if body["done"] != true || body["message"]["role"] != "assistant" {
            return Err(format!("{name} returned an incomplete turn."));
        }
        Ok(body["message"].clone())
    }
}

fn xai_request(model: &str, messages: &[Value], tools: &[Value]) -> Value {
    let mut input = Vec::new();
    for message in messages {
        if let Some(items) = message["xai_output"].as_array() {
            input.extend(items.iter().cloned());
        } else if message["role"] == "tool" {
            input.push(json!({"type":"function_call_output", "call_id":message["call_id"], "output":message["content"]}));
        } else if let Some(images) = message["images"].as_array() {
            let mut parts = vec![json!({"type":"input_text","text":message["content"]})];
            for encoded in images.iter().filter_map(Value::as_str) {
                parts.push(json!({"type":"input_image","image_url":format!("data:image/png;base64,{encoded}")}));
            }
            input.push(json!({"role":"user","content":parts}));
        } else {
            input.push(message.clone());
        }
    }
    let functions: Vec<_> = tools
        .iter()
        .map(|tool| {
            let mut spec = tool["function"].clone();
            spec["type"] = json!("function");
            spec
        })
        .collect();
    json!({"model":model, "input":input, "tools":functions, "store":false, "include":["reasoning.encrypted_content"]})
}

fn xai_message(response: Value) -> Result<Value, String> {
    if response["status"] != "completed" {
        return Err("Grok returned an incomplete response. Check your model and try again.".into());
    }
    let output = response["output"]
        .as_array()
        .ok_or("Grok returned no output items.")?;
    let mut text = Vec::new();
    let mut calls = Vec::new();
    for item in output {
        match item["type"].as_str() {
            Some("function_call") => {
                let id = item["call_id"]
                    .as_str()
                    .ok_or("Missing Grok tool call ID.")?;
                let name = item["name"].as_str().ok_or("Missing Grok tool name.")?;
                let arguments: Value = serde_json::from_str(
                    item["arguments"]
                        .as_str()
                        .ok_or("Missing Grok tool arguments.")?,
                )
                .map_err(|e| format!("Invalid Grok tool arguments: {e}"))?;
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
        json!({"role":"assistant", "content":text.join("\n"), "tool_calls":calls, "xai_output":output}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grok_sends_desktop_images_as_input_image_parts() {
        let request = xai_request(
            "grok",
            &[json!({"role":"user","content":"Desktop","images":["iVBOR"]})],
            &[],
        );
        assert_eq!(
            request["input"][0],
            json!({"role":"user","content":[
            {"type":"input_text","text":"Desktop"},
            {"type":"input_image","image_url":"data:image/png;base64,iVBOR"}]})
        );
    }

    #[test]
    fn grok_returns_tool_results_with_matching_call_ids_and_reasoning() {
        let items = json!([{"type":"reasoning","encrypted_content":"opaque"}, {"type":"function_call","call_id":"c1","name":"read_file","arguments":"{\"filename\":\"a.md\"}"}]);
        let assistant = xai_message(json!({"status":"completed","output":items})).unwrap();
        assert_eq!(
            assistant["tool_calls"][0]["function"]["arguments"]["filename"],
            "a.md"
        );
        let body = xai_request(
            "grok",
            &[
                json!({"role":"user","content":"read a.md"}),
                assistant,
                json!({"role":"tool","call_id":"c1","content":"hello"}),
            ],
            &[json!({"type":"function","function":{"name":"read_file"}})],
        );
        assert_eq!(body["input"][1], items[0]);
        assert_eq!(body["input"][2], items[1]);
        assert_eq!(
            body["input"][3],
            json!({"type":"function_call_output","call_id":"c1","output":"hello"})
        );
        assert_eq!(body["tools"][0]["name"], "read_file");
        assert_eq!(body["store"], false);
        assert!(xai_message(json!({"status":"incomplete","output":items})).is_err());
    }
}
