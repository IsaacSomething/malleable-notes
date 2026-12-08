//! Spawning the agent subprocess.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::config::AgentPreset;

const STDERR_LINES: usize = 40;

pub struct AgentProcess {
    pub child: Child,
    stderr: Arc<Mutex<VecDeque<String>>>,
    /// The task reading stderr. It ends when the agent, and whatever it started, have closed it.
    stderr_reader: Option<tokio::task::JoinHandle<()>>,
    /// Windows: the job that holds the agent and everything it starts. Dropping it, or the
    /// app ending for any reason, ends them all. See [`job`].
    #[cfg(windows)]
    _job: Option<job::Job>,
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

    /// Wait up to `limit` for the rest of the agent's stderr. An agent that quits usually says why
    /// just before, and the closed connection can be noticed before that line has been read.
    pub async fn settle_stderr(&mut self, limit: Duration) {
        if let Some(reader) = self.stderr_reader.take() {
            let _ = tokio::time::timeout(limit, reader).await;
        }
    }
}

/// Ending a program on Windows ends only that program, not what it started. An agent started
/// the way `npx` does (`cmd.exe`, then node, then more node) would be left running, with the
/// app gone, for as long as it likes: it does not quit when its input closes. So each agent
/// gets a job object set to end everything in it when its last handle closes. The app holds
/// the handle, and Windows closes it when the app ends, whatever way it ends.
///
/// The agent is put in the job just after it starts, so a program it started within that
/// first moment (microseconds; a `.cmd` shim takes milliseconds to start its node) would be
/// outside it. In practice that does not happen.
#[cfg(windows)]
mod job {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::io::RawHandle;
    use std::ptr::null;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    pub struct Job(HANDLE);

    // A job handle is just a number the system keeps; any thread may use or close it.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        /// A new job that holds `process`. `None` (the agent then runs as before, only its
        /// own process is ended with it) when Windows refuses.
        pub fn holding(process: RawHandle) -> Option<Job> {
            // SAFETY: plain calls into the Windows API with a handle that lives as long as the
            // call and a correctly sized, initialised struct.
            unsafe {
                let handle = CreateJobObjectW(null(), null());
                if handle.is_null() {
                    tracing::warn!("could not create a job object for the agent: {}", std::io::Error::last_os_error());
                    return None;
                }
                let job = Job(handle); // closes the handle again if one of the steps below fails
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set = SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if set == 0 {
                    tracing::warn!("could not set up the agent's job object: {}", std::io::Error::last_os_error());
                    return None;
                }
                if AssignProcessToJobObject(handle, process as HANDLE) == 0 {
                    tracing::warn!("could not put the agent in its job object: {}", std::io::Error::last_os_error());
                    return None;
                }
                Some(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle was made in `holding` and is closed only here. Closing the
            // last handle is what ends the processes in the job.
            unsafe {
                CloseHandle(self.0);
            }
        }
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

/// Start the agent. `on_line` is handed every line it writes to its error output (the AI panel
/// shows them while the agent starts, see `startup.rs`); they are also kept for error messages.
pub fn spawn(
    preset: &AgentPreset,
    cwd: &Path,
    on_line: impl Fn(&str) + Send + 'static,
) -> Result<AgentProcess> {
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
        // The agent starts in the interface folder, which AIs write to, and Windows looks for a
        // program there before PATH: a `node.cmd` in it would run in place of Node. This turns that
        // off, for the agent and everything it starts. Set after the preset's own variables, so it
        // always holds.
        cmd.env("NoDefaultCurrentDirectoryInExePath", "1");
    }
    let mut child = cmd.spawn().with_context(|| {
        format!(
            "could not start the agent `{} {}`. Is it installed and on PATH? (Edit [agent] in config.toml.)",
            preset.command,
            preset.args.join(" ")
        )
    })?;
    #[cfg(windows)]
    let job = child.raw_handle().and_then(job::Job::holding);
    let stderr = Arc::new(Mutex::new(VecDeque::new()));
    let stderr_reader = child.stderr.take().map(|err| {
        let buf = stderr.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::debug!(target: "acp_agent_stderr", "{line}");
                on_line(&line);
                let mut b = buf.lock().unwrap();
                if b.len() == STDERR_LINES {
                    b.pop_front();
                }
                b.push_back(line);
            }
        })
    });
    Ok(AgentProcess {
        child,
        stderr,
        stderr_reader,
        #[cfg(windows)]
        _job: job,
    })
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
