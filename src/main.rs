mod chatgpt;
mod computer;
mod computer_view;
mod desktop;
mod keys;
#[cfg(target_os = "macos")]
mod mac;
mod native_agent;
mod providers;
mod runtime;
mod settings;
mod task_mcp;
mod team;

use std::io;
use std::path::PathBuf;

fn workspace_directory() -> io::Result<PathBuf> {
    let override_path = std::env::var_os("MALI_DATA")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("QUIPSHELL_DATA").filter(|value| !value.is_empty()));
    if let Some(path) = override_path {
        return Ok(path.into());
    }
    let project_directory = |name| {
        directories::ProjectDirs::from("org", name, name)
            .map(|dirs| dirs.data_local_dir().to_owned())
            .ok_or_else(|| io::Error::other("Set MALI_DATA to a writable workspace folder."))
    };
    existing_workspace(project_directory("Mali")?, project_directory("Quipshell")?)
}

fn existing_workspace(current: PathBuf, legacy: PathBuf) -> io::Result<PathBuf> {
    if !current.join("team.json").try_exists()? && legacy.join("team.json").try_exists()? {
        Ok(legacy)
    } else {
        Ok(current)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(std::ffi::OsStr::new("--mali-mcp")) {
        let socket = args.next().ok_or("Missing task socket.")?;
        task_mcp::stdio(std::path::Path::new(&socket))?;
        return Ok(());
    }
    let root = workspace_directory()?;
    let model = std::env::var("MALI_MODEL")
        .or_else(|_| std::env::var("QUIPSHELL_MODEL"))
        .ok()
        .filter(|model| providers::validate_model(model).is_ok())
        .unwrap_or_else(|| "qwen3:4b".into());
    let port = std::env::var("MALI_PORT")
        .or_else(|_| std::env::var("QUIPSHELL_PORT"))
        .unwrap_or_else(|_| "11434".into())
        .parse::<std::num::NonZeroU16>()?;
    let hub = team::Hub::open(root, model, port.get()).map_err(io::Error::other)?;
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Mali")
            .with_inner_size([1100.0, 740.0])
            .with_min_inner_size([720.0, 490.0]),
        ..Default::default()
    };
    let app_hub = hub.clone();
    let window = eframe::run_native(
        "Mali",
        options,
        Box::new(move |_| Ok(Box::new(desktop::Desktop::new(app_hub)))),
    );
    hub.wait_for_tasks();
    window?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_installs_use_mali_and_upgrades_reopen_the_existing_team() {
        let current = tempfile::tempdir().unwrap();
        let legacy = tempfile::tempdir().unwrap();
        let choose = || existing_workspace(current.path().into(), legacy.path().into()).unwrap();
        assert_eq!(choose(), current.path());
        std::fs::write(legacy.path().join("team.json"), "[]").unwrap();
        assert_eq!(choose(), legacy.path());
        std::fs::write(current.path().join("team.json"), "[]").unwrap();
        assert_eq!(choose(), current.path());
    }
}
