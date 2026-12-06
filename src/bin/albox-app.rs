use albox_launcher::model::{default_apps_dirs, scan_apps_dirs};
use albox_launcher::process::{self, AppStatus, RuntimePaths, StartResult};
use std::path::{Path, PathBuf};

fn apps_roots() -> Vec<PathBuf> {
    let from_env: Vec<PathBuf> = std::env::var("ALBOX_APPS_DIRS")
        .unwrap_or_default()
        .split(':')
        .filter(|part| !part.is_empty())
        .map(PathBuf::from)
        .collect();
    if from_env.is_empty() {
        default_apps_dirs()
            .iter()
            .map(|path| path.to_path_buf())
            .collect()
    } else {
        from_env
    }
}

fn find_app(id: &str, roots: &[&Path]) -> Option<albox_launcher::model::Tile> {
    scan_apps_dirs(roots).into_iter().find(|tile| tile.id == id)
}

fn status_text(status: AppStatus) -> &'static str {
    match status {
        AppStatus::Running { .. } => "running",
        AppStatus::Crashed { .. } => "crashed",
        AppStatus::Stopped => "stopped",
    }
}

fn status_detail(id: &str, paths: &RuntimePaths) -> String {
    match process::app_status(id, paths) {
        AppStatus::Running { pid } => format!("running (pid {pid})"),
        AppStatus::Crashed { code } => format!("crashed (exit {code})"),
        AppStatus::Stopped => "stopped".into(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut rest = args.as_slice();
    let mut explicit_roots = Vec::new();
    while rest.first().map(String::as_str) == Some("--apps-dir") {
        rest = &rest[1..];
        if let Some((dir, tail)) = rest.split_first() {
            explicit_roots.push(PathBuf::from(dir));
            rest = tail;
        }
    }
    let mut args = rest.iter().cloned();
    let Some(verb) = args.next() else {
        eprintln!("usage: albox-app [--apps-dir DIR] start|stop|status|list [<id>]");
        std::process::exit(2);
    };
    let id = args.next();
    let roots = if explicit_roots.is_empty() {
        apps_roots()
    } else {
        explicit_roots
    };
    let root_refs: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
    let paths = RuntimePaths::from_env();

    match verb.as_str() {
        "list" => {
            for tile in scan_apps_dirs(&root_refs) {
                let status = status_text(process::app_status(&tile.id, &paths));
                println!(
                    "{}\t{}\t{}\t{}",
                    tile.id,
                    tile.label,
                    status,
                    tile.action_app_dir().display()
                );
            }
        }
        "status" => {
            if let Some(id) = id {
                println!("{id}\t{}", status_detail(&id, &paths));
            } else {
                let mut ids: Vec<String> = scan_apps_dirs(&root_refs)
                    .into_iter()
                    .map(|tile| tile.id)
                    .collect();
                ids.extend(process::running_apps(&paths).into_iter().map(|(id, _)| id));
                ids.sort();
                ids.dedup();
                for id in ids {
                    println!("{id}\t{}", status_detail(&id, &paths));
                }
            }
        }
        "start" => {
            let Some(id) = id else {
                eprintln!("start needs an app id");
                std::process::exit(2);
            };
            let Some(tile) = find_app(&id, &root_refs) else {
                eprintln!("unknown app: {id}");
                std::process::exit(1);
            };
            match process::start_app(&tile, &paths, process::DEFAULT_STOP_GRACE) {
                Ok(StartResult::Started { pid }) => {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    println!("started {id} (pid {pid})")
                }
                Ok(StartResult::AlreadyRunning { pid }) => {
                    println!("{id} already running (pid {pid})")
                }
                Err(error) => {
                    eprintln!("failed to start {id}: {error}");
                    std::process::exit(1);
                }
            }
        }
        "stop" => {
            let target = match id {
                Some(id) => id,
                None => match process::running_apps(&paths).first() {
                    Some((id, _)) => id.clone(),
                    None => {
                        println!("no app running");
                        return;
                    }
                },
            };
            match process::stop_app(&target, &paths, process::DEFAULT_STOP_GRACE) {
                Ok(true) => println!("stopped {target}"),
                Ok(false) => println!("{target} not running"),
                Err(error) => {
                    eprintln!("failed to stop {target}: {error}");
                    std::process::exit(1);
                }
            }
        }
        other => {
            eprintln!("unknown command: {other}");
            std::process::exit(2);
        }
    }
}
