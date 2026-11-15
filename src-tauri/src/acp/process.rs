//! Spawning the agent subprocess.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::config::AgentPreset;

const STDERR_LINES: usize = 40;

pub struct AgentProcess {
    pub child: Child,
    stderr: Arc<Mutex<VecDeque<String>>>,
}

impl AgentProcess {
    /// The last lines the agent wrote to stderr (for error messages).
    pub fn stderr_tail(&self) -> String {
        self.stderr
            .lock()
            .unwrap()
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Find `cmd` on PATH, honoring PATHEXT on Windows so `npx` resolves to
/// `npx.cmd`. Paths and names with an extension are returned unchanged.
pub fn resolve_command(cmd: &str) -> PathBuf {
    let p = Path::new(cmd);
    if p.components().count() > 1 || p.is_absolute() {
        return p.to_path_buf();
    }
    let exts: Vec<String> = if cfg!(windows) {
        if p.extension().is_some() {
            vec![String::new()]
        } else {
            std::env::var("PATHEXT")
                .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
                .split(';')
                .filter(|e| !e.is_empty())
                .map(|e| e.to_ascii_lowercase())
                .collect()
        }
    } else {
        vec![String::new()]
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for ext in &exts {
                let candidate = dir.join(format!("{cmd}{ext}"));
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    p.to_path_buf()
}

pub fn spawn(preset: &AgentPreset, cwd: &Path) -> Result<AgentProcess> {
    let program = resolve_command(&preset.command);
    let mut cmd = Command::new(&program);
    cmd.args(&preset.args)
        .envs(&preset.env)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        // Don't flash a console window for node/npx agents.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().with_context(|| {
        format!(
            "could not start the agent `{} {}`. Is it installed and on PATH? (Edit [agent] in config.toml.)",
            preset.command,
            preset.args.join(" ")
        )
    })?;
    let stderr = Arc::new(Mutex::new(VecDeque::new()));
    if let Some(err) = child.stderr.take() {
        let buf = stderr.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::debug!(target: "acp_agent_stderr", "{line}");
                let mut b = buf.lock().unwrap();
                if b.len() == STDERR_LINES {
                    b.pop_front();
                }
                b.push_back(line);
            }
        });
    }
    Ok(AgentProcess { child, stderr })
}

#[cfg(test)]
mod tests {
    use super::resolve_command;

    #[test]
    fn keeps_paths_and_unknown_names() {
        assert_eq!(resolve_command("C:/x/agent.exe").to_string_lossy(), "C:/x/agent.exe");
        assert_eq!(
            resolve_command("definitely-not-a-real-command-xyz").to_string_lossy(),
            "definitely-not-a-real-command-xyz"
        );
    }

    #[cfg(windows)]
    #[test]
    fn finds_cmd_shims() {
        // cmd.exe always exists on Windows.
        let p = resolve_command("cmd");
        assert!(p.to_string_lossy().to_lowercase().ends_with("cmd.exe"), "{p:?}");
    }
}
