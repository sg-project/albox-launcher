use crate::model::{expand_vars, Tile, TileAction};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const DEFAULT_STOP_GRACE: Duration = Duration::from_secs(5);
pub const DEFAULT_LOG_MAX_BYTES: u64 = 1_048_576;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePaths {
    pub pid_dir: PathBuf,
    pub log_dir: PathBuf,
    pub data_root: PathBuf,
}

impl Default for RuntimePaths {
    fn default() -> Self {
        Self {
            pid_dir: PathBuf::from("/run/albox/apps"),
            log_dir: PathBuf::from("/mnt/data/log/apps"),
            data_root: PathBuf::from("/mnt/data/appdata"),
        }
    }
}

impl RuntimePaths {
    pub fn from_env() -> Self {
        let defaults = Self::default();
        Self {
            pid_dir: env_path("ALBOX_PID_DIR", defaults.pid_dir),
            log_dir: env_path("ALBOX_LOG_DIR", defaults.log_dir),
            data_root: env_path("ALBOX_DATA_ROOT", defaults.data_root),
        }
    }

    fn pid_file(&self, id: &str) -> PathBuf {
        self.pid_dir.join(format!("{id}.pid"))
    }

    fn status_file(&self, id: &str) -> PathBuf {
        self.pid_dir.join(format!("{id}.status"))
    }
}

fn env_path(name: &str, fallback: PathBuf) -> PathBuf {
    std::env::var_os(name)
        .map(PathBuf::from)
        .unwrap_or(fallback)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppStatus {
    Running { pid: u32 },
    Crashed { code: i32 },
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartResult {
    Started { pid: u32 },
    AlreadyRunning { pid: u32 },
}

pub fn resolve_program(program: &str, app_dir: &Path) -> PathBuf {
    let path = Path::new(program);
    if path.components().count() > 1 && path.is_relative() {
        app_dir.join(path)
    } else {
        path.to_path_buf()
    }
}

pub type ResolvedAppEnv = (Vec<String>, BTreeMap<String, String>, PathBuf);

pub fn resolve_app_env(
    id: &str,
    app_dir: &Path,
    manifest_env: &BTreeMap<String, String>,
    argv: &[String],
    paths: &RuntimePaths,
) -> Result<ResolvedAppEnv, String> {
    let data_dir = paths.data_root.join(id);
    let mut vars = BTreeMap::new();
    for (name, value) in [
        ("ALBOX_APP_DIR", app_dir.to_string_lossy().into_owned()),
        ("ALBOX_APP_ID", id.to_string()),
        ("ALBOX_DATA_DIR", data_dir.to_string_lossy().into_owned()),
        ("APP_DIR", app_dir.to_string_lossy().into_owned()),
        ("APP_ID", id.to_string()),
        ("DATA_DIR", data_dir.to_string_lossy().into_owned()),
    ] {
        vars.insert(name.to_string(), value);
    }
    let expanded_argv = argv
        .iter()
        .map(|arg| expand_vars(arg, &vars))
        .collect::<Result<Vec<_>, _>>()?;
    if expanded_argv.is_empty() || expanded_argv[0].is_empty() {
        return Err("empty command after expansion".into());
    }

    let mut child_env = BTreeMap::new();
    for (key, value) in std::env::vars() {
        child_env.insert(key, value);
    }
    for (key, value) in [
        ("ALBOX_APP_DIR", app_dir.to_string_lossy().into_owned()),
        ("ALBOX_APP_ID", id.to_string()),
        ("ALBOX_DATA_DIR", data_dir.to_string_lossy().into_owned()),
    ] {
        child_env.insert(key.to_string(), value.to_string());
    }
    for (key, template) in manifest_env {
        let value = expand_vars(template, &vars)?;
        child_env.insert(key.clone(), value);
    }
    Ok((expanded_argv, child_env, data_dir))
}

pub fn open_app_log(log_dir: &Path, id: &str, max_bytes: u64) -> io::Result<File> {
    fs::create_dir_all(log_dir)?;
    let path = log_dir.join(format!("{id}.log"));
    if fs::metadata(&path)
        .map(|meta| meta.len() >= max_bytes)
        .unwrap_or(false)
    {
        fs::rename(&path, log_dir.join(format!("{id}.log.1")))?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

fn process_is_alive(pid: u32) -> bool {
    let Ok(mut stat) = File::open(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let mut contents = String::new();
    if stat.read_to_string(&mut contents).is_err() {
        return false;
    }
    let Some(after_comm) = contents.rfind(')') else {
        return false;
    };
    contents[after_comm + 1..]
        .split_whitespace()
        .next()
        .is_some_and(|state| state != "Z")
}

fn process_state(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rfind(')')?;
    stat[after_comm + 1..]
        .split_whitespace()
        .next()?
        .chars()
        .next()
}

fn parse_zombie_exit_code_from_stat(stat: &str) -> Option<i32> {
    let after_comm = stat.rfind(')')?;
    let fields: Vec<&str> = stat[after_comm + 1..].split_whitespace().collect();
    if fields.first().copied() != Some("Z") {
        return None;
    }
    let raw: i32 = fields.get(49)?.parse().ok()?;
    if libc::WIFEXITED(raw) {
        Some(libc::WEXITSTATUS(raw))
    } else if libc::WIFSIGNALED(raw) {
        Some(128 + libc::WTERMSIG(raw))
    } else {
        None
    }
}

fn zombie_exit_code(pid: u32) -> Option<i32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_zombie_exit_code_from_stat(&stat)
}

fn read_pid(path: &Path) -> Option<u32> {
    let contents = fs::read_to_string(path).ok()?;
    let pid = contents.trim().parse::<u32>().ok()?;
    (pid > 1 && pid <= i32::MAX as u32).then_some(pid)
}

pub fn app_status(id: &str, paths: &RuntimePaths) -> AppStatus {
    let pid_file = paths.pid_file(id);
    let Some(pid) = read_pid(&pid_file) else {
        let _ = fs::remove_file(&pid_file);
        return crash_status(id, paths);
    };
    if process_is_alive(pid) {
        return AppStatus::Running { pid };
    }
    if let Some(code) = zombie_exit_code(pid) {
        if code != 0 {
            let _ = fs::write(paths.status_file(id), format!("{code}\n"));
        }
    }
    let _ = fs::remove_file(&pid_file);
    crash_status(id, paths)
}

fn crash_status(id: &str, paths: &RuntimePaths) -> AppStatus {
    match fs::read_to_string(paths.status_file(id))
        .ok()
        .and_then(|text| text.trim().parse::<i32>().ok())
    {
        Some(code) if code != 0 => AppStatus::Crashed { code },
        _ => AppStatus::Stopped,
    }
}

pub fn reap_exited_apps(paths: &RuntimePaths) -> Vec<(String, Option<i32>)> {
    let Ok(entries) = fs::read_dir(&paths.pid_dir) else {
        return Vec::new();
    };
    let mut exited = Vec::new();
    for entry in entries.flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_suffix(".pid"))
            .map(str::to_string)
        else {
            continue;
        };
        let Some(pid) = read_pid(&entry.path()) else {
            let _ = fs::remove_file(entry.path());
            continue;
        };
        match process_state(pid) {
            Some('Z') => {
                // SAFETY: waitpid only reaps the validated pid from this
                // launcher's own process group; WNOHANG never blocks.
                let mut status = 0;
                let result = unsafe { libc::waitpid(pid as i32, &mut status, libc::WNOHANG) };
                let code = if result > 0 {
                    if libc::WIFEXITED(status) {
                        Some(libc::WEXITSTATUS(status))
                    } else if libc::WIFSIGNALED(status) {
                        Some(128 + libc::WTERMSIG(status))
                    } else {
                        None
                    }
                } else {
                    None
                };
                record_exit_status(&id, code, paths);
                exited.push((id, code));
            }
            None => {
                record_exit_status(&id, None, paths);
                exited.push((id, None));
            }
            _ => {}
        }
    }
    exited
}

pub fn running_apps(paths: &RuntimePaths) -> Vec<(String, u32)> {
    let Ok(entries) = fs::read_dir(&paths.pid_dir) else {
        return Vec::new();
    };
    let mut apps = Vec::new();
    for entry in entries.flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_suffix(".pid"))
            .map(str::to_string)
        else {
            continue;
        };
        if let AppStatus::Running { pid } = app_status(&id, paths) {
            apps.push((id, pid));
        }
    }
    apps.sort();
    apps
}

pub fn start_app(
    tile: &Tile,
    paths: &RuntimePaths,
    stop_grace: Duration,
) -> Result<StartResult, String> {
    let TileAction::Launch { argv, env, app_dir } = &tile.action else {
        return Err("tile is not launchable".into());
    };
    if let AppStatus::Running { pid } = app_status(&tile.id, paths) {
        return Ok(StartResult::AlreadyRunning { pid });
    }
    for (other_id, _) in running_apps(paths) {
        if other_id != tile.id {
            stop_app(&other_id, paths, stop_grace)?;
        }
    }

    let (expanded_argv, child_env, data_dir) =
        resolve_app_env(&tile.id, app_dir, env, argv, paths)?;
    fs::create_dir_all(&paths.pid_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    let log =
        open_app_log(&paths.log_dir, &tile.id, DEFAULT_LOG_MAX_BYTES).map_err(|e| e.to_string())?;
    let log_clone = log.try_clone().map_err(|e| e.to_string())?;

    // SAFETY: setsid and setpgid are process-level syscalls with no memory
    // invariants; their return values are checked below.
    let mut command = Command::new(resolve_program(&expanded_argv[0], app_dir));
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command
        .args(&expanded_argv[1..])
        .current_dir(app_dir)
        .envs(&child_env)
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_clone))
        .spawn()
        .map_err(|e| e.to_string())?;
    let pid = child.id();
    let _ = fs::remove_file(paths.status_file(&tile.id));
    fs::write(paths.pid_file(&tile.id), format!("{pid}\n")).map_err(|e| e.to_string())?;
    let reaper_paths = paths.clone();
    let reaper_id = tile.id.clone();
    let quick_paths = paths.clone();
    let quick_id = tile.id.clone();
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_millis(50);
        while Instant::now() < deadline {
            if let Some(code) = zombie_exit_code(pid) {
                if code != 0 {
                    let _ = fs::write(quick_paths.status_file(&quick_id), format!("{code}\n"));
                }
                break;
            }
            if !process_is_alive(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut child = child;
        if let Ok(status) = child.wait() {
            let code = status.code().unwrap_or_else(|| {
                use std::os::unix::process::ExitStatusExt;
                status.signal().map_or(-1, |signal| 128 + signal)
            });
            record_exit_status(&reaper_id, Some(code), &reaper_paths);
        }
    });
    Ok(StartResult::Started { pid })
}

pub fn stop_app(id: &str, paths: &RuntimePaths, grace: Duration) -> Result<bool, String> {
    let pid_file = paths.pid_file(id);
    let Some(pid) = read_pid(&pid_file) else {
        let _ = fs::remove_file(&pid_file);
        return Ok(false);
    };
    if !process_is_alive(pid) {
        let _ = fs::remove_file(&pid_file);
        return Ok(false);
    }
    // SAFETY: kill only sends a signal; pid was validated above and is this
    // app's session leader, so -pgid targets that app's own process group.
    let signalled = unsafe { libc::kill(-(pid as i32), libc::SIGTERM) };
    if signalled != 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    let deadline = Instant::now() + grace;
    while process_is_alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if process_is_alive(pid) {
        // SAFETY: same validated process group as the SIGTERM above.
        let signalled = unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
        if signalled != 0 {
            return Err(io::Error::last_os_error().to_string());
        }
    }
    let _ = fs::remove_file(&pid_file);
    let _ = fs::remove_file(paths.status_file(id));
    Ok(true)
}

pub fn record_exit_status(id: &str, code: Option<i32>, paths: &RuntimePaths) {
    let _ = fs::remove_file(paths.pid_file(id));
    let status_file = paths.status_file(id);
    match code {
        Some(code) if code != 0 => {
            let _ = fs::write(&status_file, format!("{code}\n"));
        }
        _ => {
            let _ = fs::remove_file(&status_file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TileKind;

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "albox-process-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn paths(&self) -> RuntimePaths {
            RuntimePaths {
                pid_dir: self.root.join("run"),
                log_dir: self.root.join("log"),
                data_root: self.root.join("data"),
            }
        }

        fn tile(&self, id: &str, command: &str, env: BTreeMap<String, String>) -> Tile {
            Tile {
                id: id.into(),
                label: id.into(),
                icon: "x".into(),
                color: "#123456".into(),
                kind: TileKind::App,
                action: TileAction::Launch {
                    argv: vec![command.into(), "{marker}".into()],
                    env,
                    app_dir: self.root.clone(),
                },
                icon_path: None,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn expands_app_paths_in_argv_and_env_and_creates_data_dir() {
        let fixture = Fixture::new();
        let paths = fixture.paths();
        let dir = fixture.root.join("app");
        fs::create_dir_all(&dir).unwrap();
        let (argv, env, data_dir) = resolve_app_env(
            "demo",
            &dir,
            &BTreeMap::from([(
                "LD_LIBRARY_PATH".into(),
                "${ALBOX_APP_DIR}/lib:${LD_LIBRARY_PATH}".into(),
            )]),
            &[String::from("${ALBOX_APP_DIR}/bin/app")],
            &paths,
        )
        .unwrap();
        assert_eq!(argv[0], format!("{}/bin/app", dir.display()));
        assert_eq!(env["ALBOX_APP_ID"], "demo");
        assert_eq!(env["ALBOX_DATA_DIR"], data_dir.to_string_lossy());
        assert!(env["LD_LIBRARY_PATH"].starts_with(&format!("{}/lib:", dir.display())));
        assert_eq!(data_dir, paths.data_root.join("demo"));
    }

    #[test]
    fn start_status_and_stop_track_a_process_group() {
        let fixture = Fixture::new();
        let paths = fixture.paths();
        let script = fixture.root.join("fixture.sh");
        fs::write(
            &script,
            "#!/bin/sh\necho child-$1\n(sleep 30 &) \nwhile :; do sleep 1; done\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&script).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&script, permissions).unwrap();
        let tile = fixture.tile("alive", script.to_str().unwrap(), BTreeMap::new());

        let StartResult::Started { pid } =
            start_app(&tile, &paths, Duration::from_millis(200)).unwrap()
        else {
            panic!("app should start");
        };
        assert_eq!(app_status("alive", &paths), AppStatus::Running { pid });
        assert!(paths.data_root.join("alive").is_dir());
        let log_path = paths.log_dir.join("alive.log");
        let deadline = Instant::now() + Duration::from_secs(2);
        while !fs::read_to_string(&log_path)
            .unwrap_or_default()
            .contains("child-")
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(stop_app("alive", &paths, Duration::from_millis(200)).unwrap());
        assert_eq!(app_status("alive", &paths), AppStatus::Stopped);

        let log = fs::read_to_string(log_path).unwrap();
        assert!(
            log.contains("child-"),
            "app stdout/stderr was not logged: {log}"
        );
    }

    #[test]
    fn starting_another_app_stops_the_running_foreground_app() {
        let fixture = Fixture::new();
        let paths = fixture.paths();
        let script = fixture.root.join("fixture.sh");
        fs::write(&script, "#!/bin/sh\nwhile :; do sleep 1; done\n").unwrap();
        let mut permissions = fs::metadata(&script).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o755);
        fs::set_permissions(&script, permissions).unwrap();
        let command = script.to_str().unwrap();
        let first = fixture.tile("first", command, BTreeMap::new());
        let second = fixture.tile("second", command, BTreeMap::new());

        assert!(matches!(
            start_app(&first, &paths, Duration::from_millis(200)).unwrap(),
            StartResult::Started { .. }
        ));
        assert!(matches!(
            start_app(&second, &paths, Duration::from_millis(200)).unwrap(),
            StartResult::Started { .. }
        ));
        assert_eq!(app_status("first", &paths), AppStatus::Stopped);
        assert!(matches!(
            app_status("second", &paths),
            AppStatus::Running { .. }
        ));
        assert_eq!(running_apps(&paths).len(), 1);
    }

    #[test]
    fn stale_and_invalid_pidfiles_are_cleaned_and_exit_status_recorded() {
        let fixture = Fixture::new();
        let paths = fixture.paths();
        fs::create_dir_all(&paths.pid_dir).unwrap();
        fs::write(paths.pid_dir.join("stale.pid"), "99999999\n").unwrap();
        fs::write(paths.pid_dir.join("invalid.pid"), "not-a-pid\n").unwrap();
        assert_eq!(app_status("stale", &paths), AppStatus::Stopped);
        assert_eq!(app_status("invalid", &paths), AppStatus::Stopped);
        assert!(!paths.pid_dir.join("stale.pid").exists());
        assert!(!paths.pid_dir.join("invalid.pid").exists());

        record_exit_status("crashed", Some(7), &paths);
        assert_eq!(
            app_status("crashed", &paths),
            AppStatus::Crashed { code: 7 }
        );
        record_exit_status("clean", Some(0), &paths);
        assert_eq!(app_status("clean", &paths), AppStatus::Stopped);
    }

    fn zombie_stat(state: &str, raw_status: i32) -> String {
        let mut tail = format!("42 (my (odd) comm) {state}");
        for index in 3..=51 {
            let value = if index == 51 {
                raw_status.to_string()
            } else {
                "0".to_string()
            };
            tail.push(' ');
            tail.push_str(&value);
        }
        tail
    }

    #[test]
    fn zombie_wait_status_decodes_to_exit_code() {
        assert_eq!(
            parse_zombie_exit_code_from_stat(&zombie_stat("Z", 1792)),
            Some(7)
        );
        assert_eq!(
            parse_zombie_exit_code_from_stat(&zombie_stat("Z", 0)),
            Some(0)
        );
        assert_eq!(
            parse_zombie_exit_code_from_stat(&zombie_stat("Z", 9)),
            Some(137)
        );
        assert_eq!(
            parse_zombie_exit_code_from_stat(&zombie_stat("S", 1792)),
            None
        );
    }

    #[test]
    fn app_status_reports_crashed_for_unreaped_zombie() {
        let fixture = Fixture::new();
        let paths = fixture.paths();
        fs::create_dir_all(&paths.pid_dir).unwrap();
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 7")
            .spawn()
            .unwrap();
        let pid = child.id();
        let deadline = Instant::now() + Duration::from_secs(2);
        while process_state(pid) != Some('Z') && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            process_state(pid),
            Some('Z'),
            "child did not become a zombie"
        );
        fs::write(paths.pid_file("zapp"), format!("{pid}\n")).unwrap();
        assert_eq!(app_status("zapp", &paths), AppStatus::Crashed { code: 7 });
        child.wait().unwrap();
    }

    #[test]
    fn reaper_records_a_crashed_apps_exit_code() {
        let fixture = Fixture::new();
        let paths = fixture.paths();
        let script = fixture.root.join("crash.sh");
        fs::write(&script, "#!/bin/sh\nexit 7\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&script).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&script, permissions).unwrap();
        let tile = fixture.tile("crash", script.to_str().unwrap(), BTreeMap::new());
        assert!(matches!(
            start_app(&tile, &paths, Duration::from_millis(50)).unwrap(),
            StartResult::Started { .. }
        ));
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut status = AppStatus::Stopped;
        while matches!(status, AppStatus::Running { .. }) || status == AppStatus::Stopped {
            status = app_status("crash", &paths);
            if Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(status, AppStatus::Crashed { code: 7 });
    }

    #[test]
    fn log_rotation_keeps_the_current_log_within_the_cap() {
        let fixture = Fixture::new();
        let log = open_app_log(&fixture.root.join("log"), "demo", 8).unwrap();
        std::io::Write::write_all(&mut { log }, b"0123456789").unwrap();
        let log = open_app_log(&fixture.root.join("log"), "demo", 8).unwrap();
        assert_eq!(
            fs::metadata(fixture.root.join("log/demo.log"))
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            fs::read(fixture.root.join("log/demo.log.1")).unwrap(),
            b"0123456789"
        );
        drop(log);
    }
}
