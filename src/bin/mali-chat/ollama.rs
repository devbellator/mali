use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::time::Duration;

#[derive(Debug, Serialize)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
}

#[derive(Deserialize)]
struct Frame {
    error: Option<String>,
    done: Option<bool>,
    message: Option<Reply>,
}

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    content: String,
}

pub fn chat(
    base_url: &str,
    model: &str,
    messages: &[Message],
    output: &mut impl Write,
) -> Result<String, String> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(600)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let endpoint = format!("{}/api/chat", base_url.trim_end_matches('/'));
    let mut response = agent
        .post(&endpoint)
        .send_json(serde_json::json!({
            "model": model,
            "messages": messages,
            "stream": true,
        }))
        .map_err(|error| format!("Could not reach Ollama at {base_url}: {error}"))?;

    let status = response.status();
    if !status.is_success() {
        let mut body = String::new();
        response
            .body_mut()
            .as_reader()
            .take(65_536)
            .read_to_string(&mut body)
            .map_err(|error| {
                format!(
                    "Ollama returned HTTP {status}, and its error body could not be read: {error}"
                )
            })?;
        let detail = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| value.get("error")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| body.trim().to_owned());
        return Err(format!("Ollama returned HTTP {status}: {detail}"));
    }

    read_reply(BufReader::new(response.body_mut().as_reader()), output)
}

fn read_reply(mut reader: impl BufRead, output: &mut impl Write) -> Result<String, String> {
    let mut reply = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        let count = reader
            .read_line(&mut line)
            .map_err(|error| format!("Could not read the Ollama reply: {error}"))?;
        if count == 0 {
            return Err("Ollama closed the stream before completing its reply".to_owned());
        }
        if line.trim().is_empty() {
            continue;
        }
        let frame: Frame = serde_json::from_str(&line)
            .map_err(|error| format!("Ollama returned an invalid response: {error}"))?;
        if let Some(error) = frame.error {
            return Err(format!("Ollama failed: {error}"));
        }
        let done = frame
            .done
            .ok_or_else(|| "Ollama returned a response without a completion flag".to_owned())?;
        if let Some(message) = frame.message {
            output
                .write_all(message.content.as_bytes())
                .and_then(|()| output.flush())
                .map_err(|error| format!("Could not write the reply: {error}"))?;
            reply.push_str(&message.content);
        }
        if done {
            if reply.trim().is_empty() {
                return Err("Ollama completed without a text reply".to_owned());
            }
            return Ok(reply);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::read_reply;
    use std::io::Cursor;

    #[test]
    fn streams_unicode_and_includes_final_content() {
        let stream = concat!(
            "\n",
            "{\"message\":{\"content\":\"Olá \"},\"done\":false}\n",
            "{\"message\":{\"content\":\"世界\"},\"done\":true}"
        );
        let mut output = Vec::new();
        assert_eq!(
            read_reply(Cursor::new(stream), &mut output).unwrap(),
            "Olá 世界"
        );
        assert_eq!(String::from_utf8(output).unwrap(), "Olá 世界");
    }

    #[test]
    fn rejects_midstream_errors_and_truncation() {
        let partial = "{\"message\":{\"content\":\"partial\"},\"done\":false}\n";
        let mut output = Vec::new();
        assert!(
            read_reply(Cursor::new(partial), &mut output)
                .unwrap_err()
                .contains("before completing")
        );
        let stream = format!("{partial}{{\"error\":\"model unloaded\"}}\n");
        assert!(
            read_reply(Cursor::new(stream), &mut Vec::new())
                .unwrap_err()
                .contains("model unloaded")
        );
    }

    #[test]
    fn rejects_empty_or_malformed_replies() {
        for stream in [
            "{\"done\":true,\"message\":{\"content\":\" \"}}\n",
            "{\"message\":{\"content\":\"hello\"}}\n",
            "invalid json\n",
        ] {
            assert!(read_reply(Cursor::new(stream), &mut Vec::new()).is_err());
        }
    }
}
