//! Starting a command-line agent that is run with `npx` without paying for `npx` on every start.
//!
//! The built-in Claude Code and Codex agents start as `npx -y <package>`. Measured on this
//! machine, that takes about 1.5 s to the agent's first answer (npx loads npm, asks the registry
//! for the newest version, and starts the program through two more shells), against 0.35 s for
//! running the same program with `node`. It needs the network on every start, and the first start
//! after a new release downloads and installs it (8 to 18 s) with nothing to say why.
//!
//! So for the simple shape `npx -y <package> [arguments]` the app keeps a copy of the package of
//! its own in `<home>/agents/<package>/` and runs that with `node`. A newer version is looked for
//! at most once a day (about a second when there is none), and a version asked for exactly
//! (`npx -y <package>@1.2.3`) is installed once and kept. If anything about this fails the agent is
//! started with `npx`, as configured, so the worst case is the old behaviour. Any other command is
//! left alone.
//!
//! The install runs on a thread of its own: a start that is replaced (New session, another AI)
//! must not kill npm halfway and leave a half-written `node_modules`. The next start waits for it.

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::process::resolve_command;
use crate::config::AgentPreset;

/// How often the newest version is looked for.
pub const REFRESH_EVERY_SECS: u64 = 24 * 3600;
/// After a check that failed (no network, say) the next one waits this long instead.
pub const RETRY_AFTER_FAILURE_SECS: u64 = 3600;
/// What was installed and when it was last checked; in the package's folder.
const MARKER: &str = "managed.json";
/// What `package.json` of that folder says, so npm treats it as a project of its own.
const MANIFEST: &str = r#"{ "name": "managed-agent", "private": true }"#;

/// One install at a time, whatever session asked for it.
static INSTALLING: Mutex<()> = Mutex::new(());

/// What `npx -y <package>[@version] [arguments]` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// For example `@agentclientprotocol/claude-agent-acp`.
    pub package: String,
    /// The package as the command wrote it, with its version if it had one.
    pub spec: String,
    /// The part after the package's name, if the command had one (`1.2.3`, `latest`, `^1`).
    pub version: Option<String>,
    /// The arguments for the agent itself.
    pub rest: Vec<String>,
}

/// The command's plan, when it is the one shape handled: `npx`, then `-y` or `--yes`, then a
/// package from the registry, then the agent's own arguments.
pub fn plan(preset: &AgentPreset) -> Option<Plan> {
    let stem = Path::new(&preset.command).file_stem()?.to_str()?.to_ascii_lowercase();
    if stem != "npx" {
        return None;
    }
    let mut args = preset.args.iter();
    let flag = args.next()?;
    if flag != "-y" && flag != "--yes" {
        return None;
    }
    let spec = args.next()?;
    let (package, version) = split_spec(spec)?;
    Some(Plan { package, spec: spec.clone(), version, rest: args.cloned().collect() })
}

/// `name`, `name@1.2.3`, `@scope/name`, `@scope/name@latest`. Anything else (a path, a URL, a
/// flag) is not a package from the registry and is left to npx.
fn split_spec(spec: &str) -> Option<(String, Option<String>)> {
    let at = spec.char_indices().skip(1).find(|(_, c)| *c == '@').map(|(i, _)| i);
    let (name, version) = match at {
        Some(i) => (&spec[..i], Some(&spec[i + 1..])),
        None => (spec, None),
    };
    let part_ok = |p: &str| {
        !p.is_empty()
            && !p.starts_with(['.', '_', '-']) // a leading dash is a flag, not a package
            && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_' | '~'))
    };
    let valid = match name.strip_prefix('@') {
        Some(scoped) => scoped.split_once('/').is_some_and(|(scope, pkg)| part_ok(scope) && part_ok(pkg)),
        None => part_ok(name),
    };
    valid.then(|| (name.to_string(), version.filter(|v| !v.is_empty()).map(String::from)))
}

impl Plan {
    /// Asked for one exact version: installed once and kept, never refreshed.
    pub fn pinned(&self) -> bool {
        let Some(v) = self.version.as_deref() else { return false };
        let core = v.split(['-', '+']).next().unwrap_or("");
        let parts: Vec<&str> = core.split('.').collect();
        parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    }

    /// The folder of the package's copy, inside `agents`.
    pub fn dir(&self, agents: &Path) -> PathBuf {
        agents.join(self.package.trim_start_matches('@').replace('/', "-"))
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Marker {
    spec: String,
    /// Unix seconds of the last time the newest version was looked for.
    checked: u64,
}

fn read_marker(dir: &Path) -> Option<Marker> {
    serde_json::from_slice(&std::fs::read(dir.join(MARKER)).ok()?).ok()
}

fn write_marker(dir: &Path, marker: &Marker) {
    let written = serde_json::to_vec(marker).map(|json| std::fs::write(dir.join(MARKER), json));
    if !matches!(written, Ok(Ok(()))) {
        tracing::warn!("could not write {MARKER} in {}", dir.display());
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Action {
    /// What is installed will do.
    Use,
    /// Something usable is installed; look for a newer version, and if that fails use what is there.
    Refresh,
    /// Nothing usable for this command is installed; it has to be, or the command runs with npx.
    Install,
}

pub fn decide(installed: bool, marker: Option<&Marker>, plan: &Plan, now: u64) -> Action {
    if !installed {
        return Action::Install;
    }
    // A copy nobody recorded (or recorded for another version): the exact version asked for must be
    // installed; otherwise the newest is checked for, once.
    let Some(marker) = marker else {
        return if plan.pinned() { Action::Install } else { Action::Refresh };
    };
    if marker.spec != plan.spec {
        return Action::Install;
    }
    if plan.pinned() || now.saturating_sub(marker.checked) < REFRESH_EVERY_SECS {
        Action::Use
    } else {
        Action::Refresh
    }
}

fn package_root(dir: &Path, package: &str) -> PathBuf {
    let mut root = dir.join("node_modules");
    root.extend(package.split('/'));
    root
}

/// The installed package's `package.json`, if it is installed.
fn read_package(dir: &Path, package: &str) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(package_root(dir, package).join("package.json")).ok()?).ok()
}

fn version_of(json: &Value) -> String {
    json["version"].as_str().unwrap_or("unknown").to_string()
}

/// The script that starts the installed package: its `bin`, when it is a JavaScript file inside
/// the package. (npm's own shims are what npx would run; node can run the script itself.)
fn script_of(root: &Path, package: &str, json: &Value) -> Result<PathBuf> {
    let short = package.rsplit('/').next().unwrap_or(package);
    let relative = match &json["bin"] {
        Value::String(s) => s.as_str(),
        Value::Object(map) => map
            .get(short)
            .or_else(|| if map.len() == 1 { map.values().next() } else { None })
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("{package} has several programs and none is named {short}"))?,
        _ => bail!("{package} has no program to run"),
    };
    let relative = Path::new(relative);
    if relative.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        bail!("{package} names a program outside itself");
    }
    if !matches!(relative.extension().and_then(|e| e.to_str()), Some("js" | "mjs" | "cjs")) {
        bail!("{package}'s program is not a JavaScript file");
    }
    let script = root.join(relative);
    if !script.is_file() {
        bail!("{} is missing", script.display());
    }
    Ok(script)
}

/// What the start report says, and what to start.
#[derive(Debug)]
pub struct Prepared {
    /// `node <script> <arguments>`, with the preset's own environment.
    pub preset: AgentPreset,
    /// What was done, in a few words ("already installed (0.113.0)").
    pub summary: String,
    /// The package's folder.
    pub dir: PathBuf,
}

/// How the package gets installed or updated: the folder, the plan, and whether this is only a
/// look for a newer version (so a failure is not fatal).
type Installer<'a> = &'a dyn Fn(&Path, &Plan, bool) -> Result<()>;

fn prepare_with(
    agents: &Path,
    plan: &Plan,
    preset: &AgentPreset,
    node: &Path,
    now: u64,
    install: Installer<'_>,
) -> Result<Prepared> {
    let _one_at_a_time = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    let dir = plan.dir(agents);
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let manifest = dir.join("package.json");
    if !manifest.exists() {
        std::fs::write(&manifest, MANIFEST).with_context(|| format!("could not write {}", manifest.display()))?;
    }

    let before = read_package(&dir, &plan.package);
    let action = decide(before.is_some(), read_marker(&dir).as_ref(), plan, now);
    let summary = match action {
        Action::Use => format!("already installed ({})", before.as_ref().map_or_else(String::new, version_of)),
        Action::Install | Action::Refresh => {
            let refresh = action == Action::Refresh;
            match install(&dir, plan, refresh) {
                Ok(()) => {
                    write_marker(&dir, &Marker { spec: plan.spec.clone(), checked: now });
                    let after = read_package(&dir, &plan.package).as_ref().map(version_of).unwrap_or_default();
                    match before.as_ref().map(version_of) {
                        None => format!("installed {after} (needed only the first time)"),
                        Some(old) if old != after => format!("updated {old} to {after}"),
                        Some(_) => format!("up to date ({after})"),
                    }
                }
                // Only a look for something newer failed, and what is installed works: use it, and
                // look again in an hour rather than on every start.
                Err(e) if refresh => {
                    let later = (now + RETRY_AFTER_FAILURE_SECS).saturating_sub(REFRESH_EVERY_SECS);
                    write_marker(&dir, &Marker { spec: plan.spec.clone(), checked: later });
                    let old = before.as_ref().map_or_else(String::new, version_of);
                    format!("couldn’t check for a newer version ({e:#}); using {old}")
                }
                Err(e) => {
                    // Nothing was installed before: don't leave an empty folder (or half an install) behind.
                    if before.is_none() {
                        let _ = std::fs::remove_dir_all(&dir);
                    }
                    return Err(e);
                }
            }
        }
    };

    let json = read_package(&dir, &plan.package).context("the install has no package.json")?;
    let script = script_of(&package_root(&dir, &plan.package), &plan.package, &json)?;
    let mut args = vec![script.to_string_lossy().into_owned()];
    args.extend(plan.rest.iter().cloned());
    Ok(Prepared {
        preset: AgentPreset { command: node.to_string_lossy().into_owned(), args, env: preset.env.clone() },
        summary,
        dir,
    })
}

/// `npm install` of the plan's package into its folder. The lines npm prints go to `on_line`.
fn npm_install(dir: &Path, plan: &Plan, on_line: &dyn Fn(&str)) -> Result<()> {
    let npm = resolve_command("npm");
    let mut cmd = std::process::Command::new(&npm);
    cmd.arg("install")
        .arg("--prefix")
        .arg(dir)
        .args([
            "--no-audit",
            "--no-fund",
            "--no-progress",
            "--update-notifier=false",
            // Offline should fail in seconds, not in the minute npm's defaults take.
            "--fetch-retries=1",
            "--fetch-retry-mintimeout=2000",
            "--fetch-retry-maxtimeout=8000",
        ])
        .arg(&plan.spec)
        .current_dir(dir.parent().unwrap_or(dir))
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        // No console window flashing up.
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd
        .output()
        .with_context(|| format!("could not run npm ({}). Is Node.js installed?", npm.display()))?;
    let text = format!("{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    lines.iter().for_each(|l| on_line(l));
    if output.status.success() {
        return Ok(());
    }
    bail!("npm could not install {}: {}", plan.spec, why_npm_failed(&lines))
}

/// What npm says went wrong, in a line: its error code and the first line that says more
/// ("E404: 404 Not Found - GET https://registry.npmjs.org/…"). Its other lines are mostly
/// boilerplate ("A complete log of this run…"); they are all in the start report's output.
fn why_npm_failed(lines: &[&str]) -> String {
    let messages = lines.iter().filter_map(|l| l.strip_prefix("npm error ")).map(str::trim);
    let code = messages.clone().find_map(|m| m.strip_prefix("code ")).map(str::trim);
    // A line that is only a number (npm repeats the HTTP status on its own) says nothing.
    let first = messages.clone().find(|m| !m.starts_with("code ") && m.chars().any(|c| c.is_alphabetic()));
    match (code, first) {
        (Some(code), Some(first)) => format!("{code}: {first}"),
        (None, Some(only)) | (Some(only), None) => only.to_string(),
        (None, None) => lines.last().map_or_else(|| "no reason given".to_string(), |l| l.trim().to_string()),
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Get the package ready and say how to start it. Runs on a thread of its own, which carries on
/// (and then lets go of the install) even if the start that asked is replaced meanwhile.
pub async fn prepare(
    agents: PathBuf,
    plan: Plan,
    preset: AgentPreset,
    on_line: Arc<dyn Fn(&str) + Send + Sync>,
) -> Result<Prepared> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("agent-install".into())
        .spawn(move || {
            let result = (|| -> Result<Prepared> {
                let node = resolve_command("node");
                if !node.is_file() {
                    bail!("node was not found on PATH");
                }
                let install = |dir: &Path, plan: &Plan, _refresh: bool| npm_install(dir, plan, &*on_line);
                prepare_with(&agents, &plan, &preset, &node, unix_now(), &install)
            })();
            let _ = tx.send(result);
        })
        .context("could not start the install")?;
    rx.await.context("the install was interrupted")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn preset(command: &str, args: &[&str]) -> AgentPreset {
        AgentPreset {
            command: command.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            env: Default::default(),
        }
    }

    fn plan_of(args: &[&str]) -> Plan {
        plan(&preset("npx", args)).expect("a plan")
    }

    #[test]
    fn only_the_simple_npx_shape_is_taken_over() {
        let p = plan_of(&["-y", "@agentclientprotocol/claude-agent-acp"]);
        assert_eq!(p.package, "@agentclientprotocol/claude-agent-acp");
        assert_eq!(p.spec, "@agentclientprotocol/claude-agent-acp");
        assert_eq!(p.version, None);
        assert!(p.rest.is_empty());
        assert!(!p.pinned());

        let p = plan_of(&["--yes", "codex-acp@1.2.3", "--flag", "x"]);
        assert_eq!((p.package.as_str(), p.version.as_deref()), ("codex-acp", Some("1.2.3")));
        assert_eq!(p.rest, ["--flag", "x"]);
        assert!(p.pinned());

        // Windows spells it npx.cmd, possibly with a folder in front.
        assert!(plan(&preset("npx.cmd", &["-y", "some-agent"])).is_some());
        assert!(plan(&preset(r"C:\Program Files\nodejs\npx.cmd", &["-y", "some-agent"])).is_some());

        for not_ours in [
            preset("gemini", &["--experimental-acp"]),
            preset("node", &["agent.js"]),
            preset("npx", &["some-agent"]),                     // no -y: npx would ask
            preset("npx", &["-y"]),                             // no package
            preset("npx", &["-y", "--package", "a", "b"]),      // a flag where the package goes
            preset("npx", &["-y", "./local-agent"]),            // a folder
            preset("npx", &["-y", "git+https://example.com/a.git"]),
            preset("npx", &["-y", "../escape"]),
            preset("npx", &["-y", "Upper"]),
            preset("npx", &["-y", "@scope"]),                   // a scope without a package
        ] {
            assert_eq!(plan(&not_ours), None, "{not_ours:?}");
        }
    }

    #[test]
    fn what_counts_as_a_pinned_version() {
        let pinned = |v: &str| plan_of(&["-y", &format!("pkg@{v}")]).pinned();
        assert!(pinned("1.2.3"));
        assert!(pinned("0.113.0"));
        assert!(pinned("1.0.0-beta.2"));
        for floating in ["latest", "preview", "^1.2.3", "~1.2", "1", "1.2", "1.x", ">=1"] {
            assert!(!pinned(floating), "{floating}");
        }
        assert!(!plan_of(&["-y", "pkg@"]).pinned(), "an empty version is no version");
    }

    #[test]
    fn each_package_gets_a_folder_of_its_own() {
        let agents = Path::new("agents");
        assert_eq!(plan_of(&["-y", "@scope/name@1.0.0"]).dir(agents), agents.join("scope-name"));
        assert_eq!(plan_of(&["-y", "name"]).dir(agents), agents.join("name"));
    }

    #[test]
    fn the_policy_installs_refreshes_or_uses() {
        let latest = plan_of(&["-y", "pkg"]);
        let exact = plan_of(&["-y", "pkg@1.0.0"]);
        let marker = |spec: &str, checked: u64| Marker { spec: spec.into(), checked };
        let day = REFRESH_EVERY_SECS;
        let now = 10 * day;

        // Nothing installed: install.
        assert_eq!(decide(false, None, &latest, now), Action::Install);
        assert_eq!(decide(false, Some(&marker("pkg", now)), &latest, now), Action::Install);
        // Checked recently: use. Checked a day ago or more: look for a newer one.
        assert_eq!(decide(true, Some(&marker("pkg", now - 60)), &latest, now), Action::Use);
        assert_eq!(decide(true, Some(&marker("pkg", now - day + 1)), &latest, now), Action::Use);
        assert_eq!(decide(true, Some(&marker("pkg", now - day)), &latest, now), Action::Refresh);
        // A copy nobody recorded: look once.
        assert_eq!(decide(true, None, &latest, now), Action::Refresh);
        // Another version was asked for since: install that one.
        assert_eq!(decide(true, Some(&marker("pkg@2", now)), &latest, now), Action::Install);
        // An exact version is installed once and kept, however old the check is.
        assert_eq!(decide(true, Some(&marker("pkg@1.0.0", 0)), &exact, now), Action::Use);
        assert_eq!(decide(true, None, &exact, now), Action::Install);
        // A clock that went backwards is not a reason to look again.
        assert_eq!(decide(true, Some(&marker("pkg", now + 5 * day)), &latest, now), Action::Use);
    }

    fn write_package(dir: &Path, package: &str, version: &str, bin: Value) {
        let root = package_root(dir, package);
        std::fs::create_dir_all(root.join("dist")).unwrap();
        std::fs::write(root.join("dist").join("index.js"), "// agent").unwrap();
        std::fs::write(
            root.join("package.json"),
            serde_json::json!({ "name": package, "version": version, "bin": bin }).to_string(),
        )
        .unwrap();
    }

    #[test]
    fn the_script_is_the_packages_javascript_bin() {
        let dir = tempfile::tempdir().unwrap();
        let package = "@scope/tool";
        let root = package_root(dir.path(), package);
        let script_for = |bin: Value| {
            write_package(dir.path(), package, "1.0.0", bin);
            let json = read_package(dir.path(), package).unwrap();
            script_of(&root, package, &json)
        };
        let expected = root.join("dist").join("index.js");
        assert_eq!(script_for(serde_json::json!("dist/index.js")).unwrap(), expected);
        assert_eq!(script_for(serde_json::json!("./dist/index.js")).unwrap(), root.join("./dist/index.js"));
        assert_eq!(script_for(serde_json::json!({ "tool": "dist/index.js" })).unwrap(), expected);
        // The only one, whatever it is called.
        assert_eq!(script_for(serde_json::json!({ "other": "dist/index.js" })).unwrap(), expected);
        // Several, none named like the package: no guessing.
        assert!(script_for(serde_json::json!({ "a": "dist/index.js", "b": "dist/index.js" })).is_err());
        assert!(script_for(serde_json::json!(null)).is_err());
        assert!(script_for(serde_json::json!("../../outside.js")).is_err());
        assert!(script_for(serde_json::json!("/etc/evil.js")).is_err());
        assert!(script_for(serde_json::json!("dist/native-binary")).is_err());
        assert!(script_for(serde_json::json!("dist/missing.js")).is_err());
    }

    #[test]
    fn a_marker_survives_a_round_trip_and_garbage_is_no_marker() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_marker(dir.path()), None);
        let marker = Marker { spec: "pkg".into(), checked: 42 };
        write_marker(dir.path(), &marker);
        assert_eq!(read_marker(dir.path()), Some(marker));
        std::fs::write(dir.path().join(MARKER), "not json").unwrap();
        assert_eq!(read_marker(dir.path()), None);
    }

    /// `prepare_with` against a stand-in for npm that writes a package of the given version, and
    /// counts how often it was asked to.
    struct Fake {
        version: RefCell<&'static str>,
        fail: Cell<bool>,
        calls: Cell<u32>,
    }

    impl Fake {
        fn new(version: &'static str) -> Self {
            Self { version: RefCell::new(version), fail: Cell::new(false), calls: Cell::new(0) }
        }

        fn run(&self, agents: &Path, plan: &Plan, now: u64) -> Result<Prepared> {
            let install = |dir: &Path, plan: &Plan, _refresh: bool| {
                self.calls.set(self.calls.get() + 1);
                if self.fail.get() {
                    bail!("no network");
                }
                write_package(dir, &plan.package, *self.version.borrow(), serde_json::json!({ "x": "dist/index.js" }));
                Ok(())
            };
            let node = Path::new("the-node");
            prepare_with(agents, plan, &preset("npx", &["-y", &plan.spec, "--arg"]), node, now, &install)
        }
    }

    #[test]
    fn first_start_installs_then_starts_use_the_copy_until_it_is_a_day_old() {
        let agents = tempfile::tempdir().unwrap();
        let plan = plan_of(&["-y", "pkg", "--arg"]);
        let fake = Fake::new("1.0.0");
        let day = REFRESH_EVERY_SECS;
        let t0 = 1_000_000;

        let first = fake.run(agents.path(), &plan, t0).unwrap();
        assert_eq!(fake.calls.get(), 1);
        assert!(first.summary.starts_with("installed 1.0.0"), "{}", first.summary);
        // What is started: node, the script, then the command's own arguments; its environment kept.
        assert_eq!(first.preset.command, "the-node");
        assert_eq!(first.preset.args.len(), 2);
        assert!(first.preset.args[0].ends_with("index.js"), "{:?}", first.preset.args);
        assert_eq!(first.preset.args[1], "--arg");
        assert_eq!(first.dir, agents.path().join("pkg"));

        // Again within a day: no npm at all.
        let again = fake.run(agents.path(), &plan, t0 + day - 1).unwrap();
        assert_eq!(fake.calls.get(), 1);
        assert_eq!(again.summary, "already installed (1.0.0)");

        // A day on: looks for a newer version, finds one, says so.
        *fake.version.borrow_mut() = "1.1.0";
        let refreshed = fake.run(agents.path(), &plan, t0 + day).unwrap();
        assert_eq!(fake.calls.get(), 2);
        assert_eq!(refreshed.summary, "updated 1.0.0 to 1.1.0");
        // ...and does not look again straight away.
        fake.run(agents.path(), &plan, t0 + day + 5).unwrap();
        assert_eq!(fake.calls.get(), 2);
    }

    #[test]
    fn a_failed_look_for_a_newer_version_keeps_the_copy_and_waits_an_hour() {
        let agents = tempfile::tempdir().unwrap();
        let plan = plan_of(&["-y", "pkg"]);
        let fake = Fake::new("1.0.0");
        let t0 = 5_000_000;
        fake.run(agents.path(), &plan, t0).unwrap();

        fake.fail.set(true);
        let later = t0 + REFRESH_EVERY_SECS;
        let offline = fake.run(agents.path(), &plan, later).unwrap();
        assert!(offline.summary.contains("couldn’t check") && offline.summary.contains("using 1.0.0"), "{}", offline.summary);
        assert_eq!(fake.calls.get(), 2);

        // Not on every start: the next try is an hour on.
        fake.run(agents.path(), &plan, later + RETRY_AFTER_FAILURE_SECS - 1).unwrap();
        assert_eq!(fake.calls.get(), 2);
        fake.run(agents.path(), &plan, later + RETRY_AFTER_FAILURE_SECS).unwrap();
        assert_eq!(fake.calls.get(), 3);
    }

    #[test]
    fn a_first_install_that_fails_is_an_error_so_the_caller_can_use_npx() {
        let agents = tempfile::tempdir().unwrap();
        let fake = Fake::new("1.0.0");
        fake.fail.set(true);
        let err = fake.run(agents.path(), &plan_of(&["-y", "pkg"]), 1).unwrap_err();
        assert!(format!("{err:#}").contains("no network"));
        assert!(!agents.path().join("pkg").exists(), "no empty folder is left behind");

        // Trying again later, with a network, works from scratch.
        fake.fail.set(false);
        assert!(fake.run(agents.path(), &plan_of(&["-y", "pkg"]), 2).unwrap().summary.starts_with("installed"));
    }

    #[test]
    fn npm_failures_are_summed_up_by_their_code_and_first_real_line() {
        // What npm printed for a package that does not exist (seen live).
        let e404 = [
            "npm error code E404",
            "npm error 404 Not Found - GET https://registry.npmjs.org/@a%2fb - Not found",
            "npm error 404",
            "npm error 404  '@a/b@*' is not in this registry.",
            "npm error A complete log of this run can be found in: C:\\logs\\x.log",
        ];
        assert_eq!(
            why_npm_failed(&e404),
            "E404: 404 Not Found - GET https://registry.npmjs.org/@a%2fb - Not found"
        );
        // Only a bare number after the code, then a real line.
        assert_eq!(why_npm_failed(&["npm error code ENOTFOUND", "npm error 404", "npm error network request failed"]), "ENOTFOUND: network request failed");
        // No code, no npm prefix: the last line, or a plain fallback.
        assert_eq!(why_npm_failed(&["something odd happened"]), "something odd happened");
        assert_eq!(why_npm_failed(&[]), "no reason given");
    }

    #[test]
    fn asking_for_another_exact_version_installs_it() {
        let agents = tempfile::tempdir().unwrap();
        let fake = Fake::new("1.0.0");
        let one = plan_of(&["-y", "pkg@1.0.0"]);
        fake.run(agents.path(), &one, 1).unwrap();
        fake.run(agents.path(), &one, 1_000_000_000).unwrap();
        assert_eq!(fake.calls.get(), 1, "an exact version is installed once and kept");

        *fake.version.borrow_mut() = "2.0.0";
        let two = plan_of(&["-y", "pkg@2.0.0"]);
        let moved = fake.run(agents.path(), &two, 2).unwrap();
        assert_eq!(fake.calls.get(), 2);
        assert_eq!(moved.summary, "updated 1.0.0 to 2.0.0");
    }
}
