mod ollama;

use ollama::Message;
use std::env;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::process::ExitCode;

const DEFAULT_MODEL: &str = "qwen2.5:1.5b";
const MAX_TURNS: usize = 12;
const SYSTEM: &str = "You are Mali, a curious, direct assistant. Answer the question first. \
    Use dry humor when it fits. Distinguish facts from guesses. You have no live web or X feed.";
const HELP: &str = "\
mali-chat [--] [PROMPT...]

Run without arguments for interactive chat. Pipe text for a single multiline prompt.
Use /clear to forget the conversation and /exit to quit.

MALI_MODEL   Ollama model tag (default qwen2.5:1.5b)
MALI_PORT    Local Ollama HTTP port (default 11434)";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mali-chat: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1).peekable();
    match args.peek().map(String::as_str) {
        Some("-h" | "--help") => {
            println!("{HELP}");
            return Ok(());
        }
        Some("--") => {
            args.next();
        }
        Some(arg) if arg.starts_with('-') => {
            return Err(format!("unknown option {arg}. Use --help for usage."));
        }
        _ => {}
    }
    let model = env::var("MALI_MODEL")
        .or_else(|_| env::var("QUIPSHELL_MODEL"))
        .unwrap_or_else(|_| DEFAULT_MODEL.into());
    if model.trim().is_empty() {
        return Err("MALI_MODEL must name an installed Ollama model".into());
    }
    let port = env::var("MALI_PORT")
        .or_else(|_| env::var("QUIPSHELL_PORT"))
        .unwrap_or_else(|_| "11434".into());
    let port: std::num::NonZeroU16 = port
        .parse()
        .map_err(|_| "MALI_PORT must be a port number from 1 to 65535")?;
    let endpoint = format!("http://127.0.0.1:{port}");
    let mut history = vec![Message {
        role: "system",
        content: SYSTEM.into(),
    }];
    let stdin = io::stdin();
    let mut output = io::stdout().lock();
    if args.peek().is_some() || !stdin.is_terminal() {
        let mut prompt = args.collect::<Vec<_>>().join(" ");
        if prompt.is_empty() && !stdin.is_terminal() {
            stdin
                .lock()
                .read_to_string(&mut prompt)
                .map_err(|e| e.to_string())?;
        }
        if prompt.trim().is_empty() {
            return Err("enter a prompt or pipe text on stdin".into());
        }
        return turn(&endpoint, &model, &mut history, prompt, &mut output);
    }

    eprintln!("Mali · {model}   /help for commands");
    let mut input = stdin.lock();
    loop {
        eprint!("you> ");
        let mut line = String::new();
        if input.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            eprintln!();
            break;
        }
        match line.trim() {
            "" => continue,
            "/exit" | "/quit" => break,
            "/help" => eprintln!("/clear  forget this chat\n/exit   quit"),
            "/clear" => {
                history.truncate(1);
                eprintln!("Conversation cleared.");
            }
            prompt => {
                eprint!("bot> ");
                if let Err(error) =
                    turn(&endpoint, &model, &mut history, prompt.into(), &mut output)
                {
                    eprintln!("\n{error}");
                }
            }
        }
    }
    Ok(())
}

fn turn(
    endpoint: &str,
    model: &str,
    history: &mut Vec<Message>,
    prompt: String,
    output: &mut impl Write,
) -> Result<(), String> {
    history.push(Message {
        role: "user",
        content: prompt,
    });
    match ollama::chat(endpoint, model, history, output) {
        Ok(reply) => {
            history.push(Message {
                role: "assistant",
                content: reply,
            });
            if history.len() > 1 + 2 * MAX_TURNS {
                history.drain(1..3);
            }
            writeln!(output).map_err(|e| e.to_string())
        }
        Err(error) => {
            history.pop();
            Err(error)
        }
    }
}
