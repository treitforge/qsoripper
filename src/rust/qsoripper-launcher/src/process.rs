//! Track each launched child until it exits or the operator stops it.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use std::time::UNIX_EPOCH;

use anyhow::{bail, Context, Result};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, Signal, System, UpdateKind};

use crate::catalog::{ComponentId, ComponentSpec};

const MINIMUM_CATHUB_VERSION: (u32, u32, u32) = (0, 2, 0);
const MAXIMUM_CATHUB_VERSION: (u32, u32, u32) = (0, 3, 0);
const SUPPORTED_CATHUB_RANGE: &str = ">=0.2.0 <0.3.0";

/// One launch. Unix terminal emulators can hand off to a separate process.
#[derive(Debug)]
pub(crate) struct LaunchedProcess {
    component: ComponentId,
    child: Child,
    #[cfg(unix)]
    terminal: Option<TerminalLaunch>,
}

#[cfg(unix)]
#[derive(Debug)]
struct TerminalLaunch {
    executable: PathBuf,
    id: String,
    started: std::time::Instant,
}

/// Records launched-process PIDs by component id.
#[derive(Debug, Default)]
pub(crate) struct ProcessRegistry {
    inner: Vec<LaunchedProcess>,
}

impl ProcessRegistry {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn insert(&mut self, p: LaunchedProcess) {
        self.inner.push(p);
    }

    pub(crate) fn latest_pid(&self, id: ComponentId) -> Option<u32> {
        self.inner
            .iter()
            .rev()
            .find(|p| p.component == id)
            .map(|p| p.child.id())
    }

    /// Keep failed entries so a later Stop can retry them.
    pub(crate) fn stop_with(
        &mut self,
        mut stop: impl FnMut(&mut LaunchedProcess) -> bool,
    ) -> BTreeMap<ComponentId, bool> {
        let mut results = BTreeMap::new();
        self.inner.retain_mut(|process| {
            let stopped = stop(process);
            *results.entry(process.component).or_insert(true) &= stopped;
            !stopped
        });
        results
    }
}

/// Build the [`Command`] used to launch `spec` from its published artifact.
///
/// `env` entries are applied after the parent environment so callers can
/// inject `QSORIPPER_ENGINE` and `QSORIPPER_ENDPOINT` per-UI.
pub(crate) fn build_command<I, K, V>(
    spec: &ComponentSpec,
    exe: &Path,
    args: &[&OsStr],
    env: I,
) -> Command
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    if spec.wants_console {
        return build_console_command(exe, args, env);
    }

    let mut cmd = Command::new(exe);
    cmd.args(args);
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    // Don't let child stdio inherit the launcher's raw-mode terminal.
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::null());

    apply_detach_flags(&mut cmd);

    cmd
}

/// Spawn a terminal app into its own visible terminal window so its TUI has
/// somewhere to render. On Windows that means `CREATE_NEW_CONSOLE` and
/// inherited stdio; on Unix we wrap with the user's terminal emulator.
fn build_console_command<I, K, V>(exe: &Path, args: &[&OsStr], env: I) -> Command
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_CONSOLE | CREATE_NEW_PROCESS_GROUP
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

        // Let Windows choose its default console host. An explicit wt.exe
        // wrapper returns its own short-lived PID instead of the TUI PID.
        let mut cmd = Command::new(exe);
        cmd.args(args);
        cmd.creation_flags(CREATE_NEW_CONSOLE | CREATE_NEW_PROCESS_GROUP);
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::process::CommandExt;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let (terminal, terminal_args) = pick_terminal(&path);

        let mut cmd = Command::new(terminal);
        cmd.args(terminal_args);
        cmd.arg(exe);
        cmd.args(args);
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.process_group(0);
        cmd
    }
}

#[cfg(not(windows))]
fn pick_terminal(path: &OsStr) -> (&'static str, &'static [&'static str]) {
    // Probe a short list of well-known terminal emulators. We pick the first
    // one on PATH; user can override by symlinking `x-terminal-emulator`.
    const PTYXIS_ARGS: &[&str] = &["--standalone", "--new-window", "--"];
    const CANDIDATES: &[(&str, &[&str])] = &[
        ("x-terminal-emulator", &["-e"]),
        ("ptyxis", PTYXIS_ARGS),
        ("gnome-terminal", &["--"]),
        ("konsole", &["-e"]),
        ("xfce4-terminal", &["-e"]),
        ("alacritty", &["-e"]),
        ("kitty", &["--"]),
        ("xterm", &["-e"]),
    ];
    for (cmd, args) in CANDIDATES {
        for dir in std::env::split_paths(path) {
            let candidate = dir.join(cmd);
            if candidate.is_file() {
                // The system alternative can point to Ptyxis, which uses -- instead of -e.
                if *cmd == "x-terminal-emulator"
                    && candidate
                        .canonicalize()
                        .is_ok_and(|resolved| resolved.file_name() == Some(OsStr::new("ptyxis")))
                {
                    return (cmd, PTYXIS_ARGS);
                }
                return (cmd, args);
            }
        }
    }
    // Last resort: `xterm -e <cmd>` will surface a clear "not found" error if
    // none of the candidates are installed, instead of silently launching a
    // headless TUI.
    ("xterm", &["-e"])
}

#[cfg(windows)]
fn apply_detach_flags(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    // CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
}

#[cfg(not(windows))]
fn apply_detach_flags(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // Put the child in its own process group so a SIGINT delivered to the
    // launcher's foreground group does not propagate to UIs we launched.
    // `process_group(0)` is enough for cleanly-exiting launches; we do not
    // need a full new session for the TUI launcher use case.
    cmd.process_group(0);
}

/// Open `url` in the user's default browser. Returns an error if the OS
/// reports the open command failed to start; success of the launch is
/// best-effort beyond that.
pub(crate) fn open_url(url: &str) -> Result<()> {
    #[cfg(windows)]
    {
        // `cmd /C start "" "<url>"` honors the user's default browser and
        // does not require shell escaping the URL beyond the surrounding
        // quotes. The empty "" is start's window title argument.
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("failed to launch browser for {url}"))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("failed to launch browser for {url}"))?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("failed to launch browser for {url}"))?;
        Ok(())
    }
}

/// Spawn the executable behind `spec` and record its PID in `registry`.
pub(crate) fn spawn(
    spec: &ComponentSpec,
    exe: &Path,
    args: &[&OsStr],
    env: &[(String, String)],
    registry: &mut ProcessRegistry,
) -> Result<u32> {
    if !exe.exists() {
        bail!(
            "missing artifact for {}: {} (was the build run?)",
            spec.display_name,
            exe.display()
        );
    }
    let mut cmd = build_command(
        spec,
        exe,
        args,
        env.iter().map(|(k, v)| (k.as_str(), v.as_str())),
    );
    #[cfg(unix)]
    let terminal = spec.wants_console.then(|| {
        let id = qsoripper_core::domain::qso::new_local_id();
        cmd.arg("--launcher-id").arg(&id);
        TerminalLaunch {
            executable: exe.to_path_buf(),
            id,
            started: std::time::Instant::now(),
        }
    });
    let child = cmd
        .spawn()
        .with_context(|| format!("spawning {}", exe.display()))?;
    let pid = child.id();
    registry.insert(LaunchedProcess {
        component: spec.id,
        child,
        #[cfg(unix)]
        terminal,
    });
    Ok(pid)
}

/// Read and validate the standalone `CatHub` executable version before launch.
pub(crate) fn verify_cathub_version(exe: &Path) -> Result<String> {
    if !exe.exists() {
        bail!("CatHub executable is unavailable: {}", exe.display());
    }
    let output = Command::new(exe)
        .arg("--version")
        .output()
        .with_context(|| format!("reading CatHub version from {}", exe.display()))?;
    if !output.status.success() {
        bail!("CatHub executable did not report a version");
    }
    let reported = String::from_utf8_lossy(&output.stdout);
    let version = parse_cathub_version(&reported)
        .context("CatHub returned an unrecognized version response")?;
    if !is_supported_cathub_version(version) {
        bail!("incompatible CatHub version {version}; QsoRipper supports {SUPPORTED_CATHUB_RANGE}");
    }
    Ok(version.to_owned())
}

fn is_supported_cathub_version(version: &str) -> bool {
    parse_version_triplet(version)
        .is_some_and(|parsed| parsed >= MINIMUM_CATHUB_VERSION && parsed < MAXIMUM_CATHUB_VERSION)
}

fn parse_version_triplet(version: &str) -> Option<(u32, u32, u32)> {
    let version = version.split_once('-').map_or(version, |(core, _)| core);
    let mut fields = version.split('.');
    let major = fields.next()?.parse().ok()?;
    let minor = fields.next()?.parse().ok()?;
    let patch = fields.next()?.parse().ok()?;
    fields.next().is_none().then_some((major, minor, patch))
}

fn parse_cathub_version(reported: &str) -> Option<&str> {
    let mut fields = reported.split_whitespace();
    fields
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("cathub"))
        .then(|| fields.next())
        .flatten()
}

/// Keep the OS child handle so a reused PID cannot target another session.
pub(crate) fn stop_process(launch: &mut LaunchedProcess) -> bool {
    let Ok(exit) = launch.child.try_wait() else {
        return false;
    };
    #[cfg(unix)]
    if let Some(terminal) = &launch.terminal {
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::Always)
                .with_cmd(UpdateKind::Always),
        );
        let child = sys.processes().values().find(|process| {
            process.exe().is_some_and(|exe| {
                matches_terminal_child(exe, process.cmd(), &terminal.executable, &terminal.id)
            })
        });
        if let Some(process) = child {
            return signal_process(process);
        }
        // The terminal may exit before it hands the command to a running host.
        return exit.is_some() && terminal.started.elapsed() >= std::time::Duration::from_secs(2);
    }
    if exit.is_some() {
        return true;
    }
    #[cfg(windows)]
    {
        launch.child.kill().is_ok()
    }
    #[cfg(unix)]
    {
        let pid = sysinfo::Pid::from_u32(launch.child.id());
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing(),
        );
        sys.process(pid).is_some_and(signal_process)
    }
}

#[cfg(unix)]
fn matches_terminal_child(
    exe: &Path,
    args: &[std::ffi::OsString],
    target: &Path,
    id: &str,
) -> bool {
    matches!(args, [.., flag, value] if flag == "--launcher-id" && value == id)
        && is_managed_published_copy(exe, target)
}

#[cfg(unix)]
fn signal_process(process: &sysinfo::Process) -> bool {
    process
        .kill_with(Signal::Term)
        .unwrap_or_else(|| process.kill())
}

/// Decide whether a running process is a stale copy of the published binary at
/// `target_exe`. "Stale" means: it is the same executable we manage (same
/// directory and either the same file name or its side-lined
/// `<name>.locked-*.old` variant left behind by a rebuild) AND it was started
/// before the binary on disk was last built (`built_secs`, seconds since the
/// Unix epoch). A process running a different executable, or one started after
/// the current build, is never considered stale.
fn is_stale_published_copy(
    proc_exe: &Path,
    proc_start_secs: u64,
    target_exe: &Path,
    built_secs: u64,
) -> bool {
    if proc_start_secs >= built_secs {
        return false;
    }
    is_managed_published_copy(proc_exe, target_exe)
}

/// Decide whether a running process uses the published executable managed by
/// this launcher. A side-lined locked copy also belongs to the launcher.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "comparing a known side-lined suffix, not a real file extension; casing is normalized on Windows and intentionally exact on Unix"
)]
fn is_managed_published_copy(proc_exe: &Path, target_exe: &Path) -> bool {
    let (Some(proc_parent), Some(target_parent)) = (proc_exe.parent(), target_exe.parent()) else {
        return false;
    };
    if canonical_or(proc_parent) != canonical_or(target_parent) {
        return false;
    }
    let (Some(proc_name), Some(target_name)) = (proc_exe.file_name(), target_exe.file_name())
    else {
        return false;
    };
    if proc_name == target_name {
        return true;
    }
    // A rebuild side-lines an in-use binary as "<name>.locked-<ts>.old" before
    // dropping the fresh file at the original path; the still-running stale
    // process keeps that side-lined image path.
    let proc_name = proc_name.to_string_lossy();
    let target_name = target_name.to_string_lossy();
    if cfg!(windows) {
        // Windows paths are case-insensitive and sysinfo may report different
        // casing than the catalog-derived path.
        if proc_name.eq_ignore_ascii_case(&target_name) {
            return true;
        }
        let prefix = format!("{}.locked-", target_name.to_ascii_lowercase());
        let lowered = proc_name.to_ascii_lowercase();
        lowered.starts_with(&prefix) && lowered.ends_with(".old")
    } else {
        proc_name.starts_with(&format!("{target_name}.locked-")) && proc_name.ends_with(".old")
    }
}

fn canonical_or(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Stop any process that is a stale copy of the published binary at `exe`
/// (see [`is_stale_published_copy`]). This frees a held engine/daemon port so
/// the next launch spawns fresh code instead of attaching to outdated code left
/// running by an earlier launcher session or rebuild. Genuinely external
/// engines (a different executable, or a build newer than what is on disk) are
/// left untouched. Best-effort: returns the number of stale copies stopped, or
/// `0` if the binary's build time cannot be read.
pub(crate) fn reap_stale_published_copies(exe: &Path) -> usize {
    let built_secs = match std::fs::metadata(exe).and_then(|m| m.modified()) {
        Ok(modified) => match modified.duration_since(UNIX_EPOCH) {
            Ok(delta) => delta.as_secs(),
            Err(_) => return 0,
        },
        Err(_) => return 0,
    };

    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );

    let mut stopped = 0usize;
    for proc_handle in sys.processes().values() {
        let Some(proc_exe) = proc_handle.exe() else {
            continue;
        };
        if !is_stale_published_copy(proc_exe, proc_handle.start_time(), exe, built_secs) {
            continue;
        }
        let killed = proc_handle
            .kill_with(Signal::Term)
            .unwrap_or_else(|| proc_handle.kill());
        if killed {
            stopped += 1;
        }
    }
    stopped
}

/// Stop processes that use the launcher's published engine executable.
///
/// A new launcher session cannot recover its previous in-memory registry. It
/// uses this executable match to reclaim engines that it started earlier. A
/// process from a different executable remains external and is not stopped.
pub(crate) fn reap_managed_published_copies(exe: &Path) -> usize {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );

    let mut stopped = 0usize;
    for proc_handle in sys.processes().values() {
        let Some(proc_exe) = proc_handle.exe() else {
            continue;
        };
        if !is_managed_published_copy(proc_exe, exe) {
            continue;
        }
        let killed = proc_handle
            .kill_with(Signal::Term)
            .unwrap_or_else(|| proc_handle.kill());
        if killed {
            stopped += 1;
        }
    }
    stopped
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    use crate::catalog::{find, ENGINE_RUST, UI_TUI};

    #[test]
    fn build_command_sets_args_and_env() {
        let spec = find(ENGINE_RUST).expect("rust engine");
        let exe = PathBuf::from("/no/such/path/qsoripper-server");
        let arg1: OsString = "--listen".into();
        let arg2: OsString = "127.0.0.1:50051".into();
        let args = [arg1.as_os_str(), arg2.as_os_str()];
        let cmd = build_command(&spec, &exe, &args, [("FOO", "bar")]);
        let argv: Vec<&OsStr> = cmd.get_args().collect();
        assert_eq!(argv, vec![arg1.as_os_str(), arg2.as_os_str()]);
        let env_pairs: Vec<(&OsStr, Option<&OsStr>)> = cmd.get_envs().collect();
        assert!(env_pairs
            .iter()
            .any(|(k, v)| *k == OsStr::new("FOO")
                && v.map(OsStr::to_os_string) == Some("bar".into())));
    }

    #[cfg(windows)]
    #[test]
    fn windows_launcher_tracks_the_tui_executable_even_with_windows_terminal_installed() {
        let spec = find(UI_TUI).expect("tui");
        assert!(spec.wants_console, "TUI must request a console");
        let exe = PathBuf::from("C:/no/such/path/qsoripper-tui.exe");
        let args = [OsStr::new("--engine"), OsStr::new("rust")];
        let cmd = build_command(&spec, &exe, &args, [("QSORIPPER_ENGINE", "rust")]);
        assert_eq!(cmd.get_program(), exe.as_os_str());
        assert!(cmd.get_args().eq(args));
        assert_eq!(cmd.get_current_dir(), exe.parent());
        assert!(cmd
            .get_envs()
            .any(|(key, value)| key == "QSORIPPER_ENGINE" && value == Some(OsStr::new("rust"))));
    }

    #[cfg(not(windows))]
    #[test]
    fn build_command_for_tui_wraps_with_terminal_on_unix() {
        let spec = find(UI_TUI).expect("tui");
        assert!(spec.wants_console, "TUI must request a console");
        let exe = PathBuf::from("/no/such/path/qsoripper-tui");
        let cmd = build_command(&spec, &exe, &[], std::iter::empty::<(&str, &str)>());
        // The terminal program should be the first argv, and the exe should
        // appear later in the argument list (after the emulator's separator).
        assert_ne!(cmd.get_program(), exe.as_os_str());
        let args: Vec<&OsStr> = cmd.get_args().collect();
        assert!(args.iter().any(|a| *a == exe.as_os_str()));
    }

    #[cfg(not(windows))]
    #[test]
    fn terminal_handoff_requires_the_exact_tui_and_launch_id() {
        let tui = Path::new("/publish/qsoripper-tui");
        let args = ["qsoripper-tui", "--launcher-id", "one"].map(OsString::from);
        assert!(matches_terminal_child(tui, &args, tui, "one"));
        assert!(!matches_terminal_child(tui, &args, tui, "two"));
        assert!(!matches_terminal_child(tui, &[], tui, "one"));
        assert!(!matches_terminal_child(
            Path::new("/usr/bin/xterm"),
            &args,
            tui,
            "one"
        ));
        assert!(!matches_terminal_child(
            Path::new("/other/qsoripper-tui"),
            &args,
            tui,
            "one"
        ));
    }

    #[cfg(not(windows))]
    #[test]
    fn ptyxis_system_alternative_uses_its_argument_separator() {
        let directory = tempfile::tempdir().expect("terminal directory");
        let ptyxis = directory.path().join("ptyxis");
        std::fs::write(&ptyxis, "").expect("terminal executable");
        std::os::unix::fs::symlink(ptyxis, directory.path().join("x-terminal-emulator"))
            .expect("system terminal alternative");

        let (program, args) = pick_terminal(directory.path().as_os_str());

        assert_eq!(program, "x-terminal-emulator");
        assert_eq!(args, ["--standalone", "--new-window", "--"]);
    }

    fn test_launch(component: ComponentId) -> LaunchedProcess {
        let child = Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        LaunchedProcess {
            component,
            child,
            #[cfg(unix)]
            terminal: None,
        }
    }

    #[test]
    fn repeated_tui_launches_remain_tracked_for_stop() {
        let mut reg = ProcessRegistry::new();
        let first = test_launch(UI_TUI);
        let second = test_launch(UI_TUI);
        let pids = [first.child.id(), second.child.id()];
        reg.insert(first);
        reg.insert(second);
        assert_eq!(reg.latest_pid(UI_TUI), Some(pids[1]));
        let mut signaled = Vec::new();
        let results = reg.stop_with(|p| {
            signaled.push(p.child.id());
            p.child.wait().unwrap();
            p.child.id() != pids[0]
        });
        assert_eq!(signaled, pids);
        assert!(!results[UI_TUI]);
        assert_eq!(reg.latest_pid(UI_TUI), Some(pids[0]));
        assert!(reg.stop_with(stop_process)[UI_TUI]);
        assert!(reg.latest_pid(UI_TUI).is_none());
    }

    #[test]
    fn already_exited_child_needs_no_signal() {
        let mut reg = ProcessRegistry::new();
        let mut process = test_launch(ENGINE_RUST);
        process.child.wait().unwrap();
        let pid = process.child.id();
        reg.insert(process);
        assert_eq!(reg.latest_pid(ENGINE_RUST), Some(pid));
        assert!(reg.stop_with(stop_process)[ENGINE_RUST]);
        assert!(reg.latest_pid(ENGINE_RUST).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn terminal_handoff_retries_during_startup_then_recognizes_an_exited_tui() {
        let mut launch = test_launch(UI_TUI);
        launch.child.wait().unwrap();
        launch.terminal = Some(TerminalLaunch {
            executable: PathBuf::from("/no/such/tui"),
            id: qsoripper_core::domain::qso::new_local_id(),
            started: std::time::Instant::now(),
        });
        assert!(!stop_process(&mut launch));
        launch.terminal.as_mut().unwrap().started -= std::time::Duration::from_secs(3);
        assert!(stop_process(&mut launch));
    }

    #[test]
    fn parses_cathub_version_output() {
        assert_eq!(parse_cathub_version("cathub 0.1.0\n"), Some("0.1.0"));
        assert_eq!(parse_cathub_version("other 0.1.0"), None);
        assert_eq!(parse_cathub_version("cathub"), None);
    }

    #[test]
    fn accepts_only_supported_cathub_version_series() {
        assert!(!is_supported_cathub_version("0.1"));
        assert!(!is_supported_cathub_version("0.1.0"));
        assert!(is_supported_cathub_version("0.2.0"));
        assert!(is_supported_cathub_version("0.2.12"));
        assert!(!is_supported_cathub_version("0.0.9"));
        assert!(!is_supported_cathub_version("0.3.0"));
        assert!(!is_supported_cathub_version("0.10.0"));
    }

    #[test]
    fn stale_copy_matches_same_exe_started_before_build() {
        let target = PathBuf::from("/publish/Release/qsoripper-server.exe");
        // Started at t=100, binary built at t=200 -> stale.
        assert!(is_stale_published_copy(&target, 100, &target, 200));
    }

    #[test]
    fn managed_copy_matches_same_exe_without_build_time_check() {
        let target = PathBuf::from("/publish/Release/qsoripper-server.exe");
        assert!(is_managed_published_copy(&target, &target));
    }

    #[test]
    fn managed_copy_rejects_same_name_from_another_directory() {
        let target = PathBuf::from("/publish/Release/qsoripper-server.exe");
        let external = PathBuf::from("/debug/qsoripper-server.exe");
        assert!(!is_managed_published_copy(&external, &target));
    }

    #[test]
    fn fresh_copy_started_after_build_is_not_stale() {
        let target = PathBuf::from("/publish/Release/qsoripper-server.exe");
        // Started at t=300, binary built at t=200 -> current, keep it.
        assert!(!is_stale_published_copy(&target, 300, &target, 200));
        // Started exactly at the build second -> treat as current (keep).
        assert!(!is_stale_published_copy(&target, 200, &target, 200));
    }

    #[test]
    fn side_lined_locked_variant_in_same_dir_is_stale() {
        let target = PathBuf::from("/publish/Release/qsoripper-server.exe");
        let side_lined = PathBuf::from("/publish/Release/qsoripper-server.exe.locked-20260530.old");
        assert!(is_stale_published_copy(&side_lined, 100, &target, 200));
    }

    #[test]
    fn different_executable_is_never_stale() {
        let target = PathBuf::from("/publish/Release/qsoripper-server.exe");
        // Different file name in the same directory.
        let other_name = PathBuf::from("/publish/Release/unrelated-cathub.exe");
        assert!(!is_stale_published_copy(&other_name, 100, &target, 200));
        // Same file name but a different directory (e.g. a dev `cargo run`).
        let other_dir = PathBuf::from("/debug/qsoripper-server.exe");
        assert!(!is_stale_published_copy(&other_dir, 100, &target, 200));
    }

    #[test]
    fn unrelated_locked_prefix_is_not_matched() {
        let target = PathBuf::from("/publish/Release/qsoripper-server.exe");
        // A file that merely starts with the same stem but is not the
        // "<name>.locked-...old" side-lined form must not match.
        let unrelated = PathBuf::from("/publish/Release/qsoripper-server.exe.bak");
        assert!(!is_stale_published_copy(&unrelated, 100, &target, 200));
        // The ".locked-" prefix without the ".old" suffix is also rejected.
        let no_old = PathBuf::from("/publish/Release/qsoripper-server.exe.locked-20260530");
        assert!(!is_stale_published_copy(&no_old, 100, &target, 200));
    }
}
