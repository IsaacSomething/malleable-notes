//! `malleable-notes-mcp`: stdio MCP entry point for Claude Code, Claude
//! Desktop, Cursor, Gemini CLI and the built-in command bar.
//!
//! The MCP server lives inside the running app (it needs the live WebView to
//! reload and to capture errors), so this tiny process only copies bytes
//! between stdio and the app's local socket. If the app isn't running, it is
//! started first.

use std::process::{ExitCode, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use interprocess::local_socket::tokio::{prelude::*, Stream};

use malleable_notes_lib::mcp::socket;
use malleable_notes_lib::paths::Paths;
use tokio::io::AsyncWriteExt;

async fn connect(paths: &Paths) -> std::io::Result<Stream> {
    Stream::connect(socket::name(paths)?).await
}

fn launch_app() -> Result<()> {
    let name = if cfg!(windows) { "malleable-notes.exe" } else { "malleable-notes" };
    let exe = std::env::current_exe()?.with_file_name(name);
    if !exe.exists() {
        bail!("the app is not running and {} was not found", exe.display());
    }
    let mut cmd = std::process::Command::new(&exe);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn()
        .with_context(|| format!("starting {}", exe.display()))?;
    Ok(())
}

async fn connect_or_launch(paths: &Paths) -> Result<Stream> {
    if let Ok(conn) = connect(paths).await {
        return Ok(conn);
    }
    eprintln!("malleable-notes-mcp: app not running, starting it…");
    launch_app()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match connect(paths).await {
            Ok(conn) => return Ok(conn),
            Err(e) if Instant::now() > deadline => {
                return Err(e).context("timed out waiting for Malleable Notes to start")
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

async fn run() -> Result<()> {
    let paths = Paths::resolve()?;
    let conn = connect_or_launch(&paths).await?;
    let (mut from_app, mut to_app) = tokio::io::split(conn);
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let upstream = async {
        let r = tokio::io::copy(&mut stdin, &mut to_app).await;
        let _ = to_app.shutdown().await;
        r
    };
    let downstream = async {
        let r = tokio::io::copy(&mut from_app, &mut stdout).await;
        let _ = stdout.flush().await;
        r
    };
    // Either side closing ends the session.
    tokio::select! {
        r = upstream => { r.context("client → app")?; }
        r = downstream => { r.context("app → client")?; }
    }
    Ok(())
}

fn main() -> ExitCode {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let code = match rt.block_on(run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("malleable-notes-mcp: {e:#}");
            ExitCode::FAILURE
        }
    };
    // Don't wait for tokio's blocking stdin reader thread.
    std::process::exit(if code == ExitCode::SUCCESS { 0 } else { 1 });
}
