use albox_launcher::model::{
    activation_message, build_tiles, default_apps_dirs, default_tiles, load_tiles, move_focus,
    network_status, Direction, Tile, TileAction,
};
use albox_launcher::process::{self, RuntimePaths};
use albox_launcher::{hero_glow, tile_view, GlowView, MainWindow, TileView};
use slint::{ComponentHandle, Model};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::rc::Rc;
use std::{fs, time::Duration};

const MODE_BROWSE: i32 = 0;
const MODE_LAUNCHING: i32 = 1;

fn view_at(views: &slint::VecModel<TileView>, index: usize) -> Option<TileView> {
    views.row_data(index)
}

fn set_hero(
    window: &MainWindow,
    tiles: &[Tile],
    views: &slint::VecModel<TileView>,
    index: usize,
    force: bool,
) {
    let (Some(tile), Some(view)) = (tiles.get(index), view_at(views, index)) else {
        return;
    };
    if !force && window.get_focused_index() == index as i32 && window.get_hero_a().label == view.label {
        return;
    }
    let glow: GlowView = hero_glow(tile, &view);
    if window.get_hero_a_front() {
        window.set_hero_b(view);
        window.set_hero_b_glow(glow);
        window.set_hero_a_front(false);
    } else {
        window.set_hero_a(view);
        window.set_hero_a_glow(glow);
        window.set_hero_a_front(true);
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let builtin_tiles = fs::read_to_string("/usr/share/albox-launcher/tiles.toml")
        .or_else(|_| fs::read_to_string("data/tiles.toml"))
        .map(|contents| load_tiles(&contents))
        .unwrap_or_else(|_| default_tiles());
    let apps_roots: Vec<PathBuf> = default_apps_dirs()
        .iter()
        .map(|path| path.to_path_buf())
        .collect();
    let roots: Vec<&Path> = apps_roots.iter().map(PathBuf::as_path).collect();
    let tiles = Rc::new(RefCell::new(build_tiles(builtin_tiles.clone(), &roots)));
    let window = MainWindow::new()?;
    let views = Rc::new(slint::VecModel::from(
        tiles.borrow().iter().map(tile_view).collect::<Vec<_>>(),
    ));
    window.set_tiles(views.clone().into());
    window.set_network_text(format!("Network: {}", network_status(None)).into());
    set_hero(&window, &tiles.borrow(), &views, 0, true);
    window.set_splash_data(view_at(&views, 0).unwrap_or_default());
    let state = Rc::new(std::cell::Cell::new(0usize));
    let child: Rc<RefCell<Option<(String, Child)>>> = Rc::new(RefCell::new(None));
    let builtin_for_refresh = builtin_tiles.clone();
    let paths = RuntimePaths::from_env();

    {
        let window = window.as_weak();
        let state = state.clone();
        let tiles = tiles.clone();
        let views = views.clone();
        window.unwrap().on_move_focus(move |direction| {
            let direction = match direction {
                0 => Direction::Left,
                1 => Direction::Right,
                2 => Direction::Up,
                _ => Direction::Down,
            };
            let count = tiles.borrow().len();
            let previous = state.get();
            let next = move_focus(previous, count, 6, direction);
            state.set(next);
            if let Some(window) = window.upgrade() {
                window.set_focused_index(next as i32);
                window.set_idle_phase(0);
                if next != previous {
                    set_hero(&window, &tiles.borrow(), &views, next, false);
                }
            }
        });
    }
    let activate_at = {
        let window = window.as_weak();
        let tiles = tiles.clone();
        let child = child.clone();
        let paths = paths.clone();
        move |index: usize| {
            let Some(window) = window.upgrade() else {
                return;
            };
            window.set_idle_phase(0);
            let Some(tile) = tiles.borrow().get(index).cloned() else {
                return;
            };
            match &tile.action {
                TileAction::Builtin => window.set_feedback(activation_message(&tile).into()),
                TileAction::Launch { .. } => {
                    if let Some((_, previous)) = child.borrow_mut().take() {
                        let mut previous = previous;
                        let _ = previous.try_wait();
                    }
                    window.set_mode(MODE_LAUNCHING);
                    window.set_pressed(false);
                    match process::start_app(&tile, &paths, process::DEFAULT_STOP_GRACE) {
                        Ok(result) => {
                            let message = match result {
                                process::StartResult::Started { .. } => {
                                    format!("Started {}", tile.label)
                                }
                                process::StartResult::AlreadyRunning { .. } => {
                                    window.set_mode(MODE_BROWSE);
                                    format!("{} is already running", tile.label)
                                }
                            };
                            window.set_feedback(message.into());
                        }
                        Err(error) => {
                            window.set_mode(MODE_BROWSE);
                            window.set_feedback(
                                format!("Failed to start {}: {}", tile.label, error).into(),
                            );
                        }
                    }
                }
            }
        }
    };
    {
        let window = window.as_weak();
        let activate = activate_at.clone();
        let state = state.clone();
        let views = views.clone();
        window.unwrap().on_activate(move || {
            if let Some(window) = window.upgrade() {
                window.set_idle_phase(0);
                if let Some(view) = view_at(&views, state.get()) {
                    window.set_splash_data(view.clone());
                }
            }
            activate(state.get());
        });
    }
    {
        let window = window.as_weak();
        let tiles = tiles.clone();
        let views = views.clone();
        window.unwrap().on_tile_hovered(move |index| {
            if let Some(window) = window.upgrade() {
                let index = index.max(0) as usize;
                if window.get_focused_index() != index as i32 {
                    window.set_focused_index(index as i32);
                    set_hero(&window, &tiles.borrow(), &views, index, false);
                }
                window.set_idle_phase(0);
            }
        });
    }
    {
        let window = window.as_weak();
        let state = state.clone();
        let activate = activate_at;
        let tiles = tiles.clone();
        let views = views.clone();
        window.unwrap().on_tile_clicked(move |index| {
            let index = index.max(0) as usize;
            state.set(index);
            if let Some(window) = window.upgrade() {
                window.set_focused_index(index as i32);
                set_hero(&window, &tiles.borrow(), &views, index, false);
                if let Some(view) = view_at(&views, index) {
                    window.set_splash_data(view.clone());
                }
            }
            activate(index);
        });
    }
    {
        let window = window.as_weak();
        let state = state.clone();
        let tiles = tiles.clone();
        let views = views.clone();
        window.unwrap().on_tile_scrolled(move |delta| {
            let direction = if delta > 0.0 { Direction::Down } else { Direction::Up };
            let previous = state.get();
            let next = move_focus(previous, tiles.borrow().len(), 6, direction);
            state.set(next);
            if let Some(window) = window.upgrade() {
                window.set_focused_index(next as i32);
                window.set_idle_phase(0);
                if next != previous {
                    set_hero(&window, &tiles.borrow(), &views, next, false);
                }
            }
        });
    }
    {
        let window = window.as_weak();
        window.unwrap().on_go_back(move || {
            if let Some(window) = window.upgrade() {
                window.set_mode(MODE_BROWSE);
                window.set_feedback("".into());
            }
        });
    }

    let clock = window.as_weak();
    let clock_tick = move || {
        if let Some(window) = clock.upgrade() {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let minutes = (now / 60) % (24 * 60);
            window.set_clock_text(format!("{:02}:{:02}", minutes / 60, minutes % 60).into());
        }
    };
    let idle_window = window.as_weak();
    let idle_timer = slint::Timer::default();
    idle_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(2),
        move || {
            if let Some(window) = idle_window.upgrade() {
                window.set_idle_phase(1);
            }
        },
    );
    let initial_mtimes = apps_root_mtimes(&apps_roots);
    let (_clock_timer, _child_timer) = start_timers(
        apps_roots,
        builtin_for_refresh.clone(),
        tiles.clone(),
        views.clone(),
        child.clone(),
        Some(state.clone()),
        Rc::new(RefCell::new(initial_mtimes)),
        clock_tick,
        Some(window.as_weak()),
        paths.clone(),
    );
    let _idle_timer = idle_timer;

    window.run()
}

#[allow(clippy::too_many_arguments)]
fn start_timers(
    apps_roots: Vec<PathBuf>,
    builtin: Vec<Tile>,
    tiles: Rc<RefCell<Vec<Tile>>>,
    views: Rc<slint::VecModel<TileView>>,
    child: Rc<RefCell<Option<(String, Child)>>>,
    state: Option<Rc<std::cell::Cell<usize>>>,
    last_mtime: Rc<RefCell<Vec<Option<std::time::SystemTime>>>>,
    clock_tick: impl FnMut() + 'static,
    window: Option<slint::Weak<MainWindow>>,
    paths: RuntimePaths,
) -> (slint::Timer, slint::Timer) {
    let clock_timer = slint::Timer::default();
    let child_timer = slint::Timer::default();
    let tick_apps_roots = apps_roots.clone();
    let tick_builtin = builtin.clone();
    let tick_tiles = tiles.clone();
    let tick_views = views.clone();
    let tick_window = window.clone();
    let tick_state = state.clone();
    let mut clock_tick = clock_tick;
    clock_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || {
            clock_tick();
            let mtime = apps_root_mtimes(&tick_apps_roots);
            if mtime != *last_mtime.borrow() {
                *last_mtime.borrow_mut() = mtime;
                let roots: Vec<&Path> = tick_apps_roots.iter().map(PathBuf::as_path).collect();
                refresh_tiles_at(
                    &tick_builtin,
                    &roots,
                    &tick_tiles,
                    &tick_views,
                    tick_state.as_ref(),
                    tick_window.as_ref(),
                );
            }
        },
    );

    let mut previously_running: Vec<String> = Vec::new();
    child_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        move || {
            let mut exited = process::reap_exited_apps(&paths);
            let running: Vec<String> = process::running_apps(&paths)
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            for id in previously_running.iter().filter(|id| !running.contains(id)) {
                if !exited.iter().any(|(exited_id, _)| exited_id == id) {
                    exited.push((id.clone(), None));
                }
            }
            previously_running = running;
            if !exited.is_empty() {
                let mut owned = child.borrow_mut();
                for (id, _) in &exited {
                    if owned.as_ref().is_some_and(|(owned_id, _)| owned_id == id) {
                        *owned = None;
                    }
                }
                drop(owned);
                let roots: Vec<&Path> = apps_roots.iter().map(PathBuf::as_path).collect();
                refresh_tiles_at(
                    &builtin,
                    &roots,
                    &tiles,
                    &views,
                    state.as_ref(),
                    window.as_ref(),
                );
                if let Some(Some(window)) = window.as_ref().map(|window| window.upgrade()) {
                    window.set_mode(MODE_BROWSE);
                    let failure = exited.iter().find_map(|(_, code)| match code {
                        Some(code) if *code != 0 => Some(*code),
                        _ => None,
                    });
                    match failure {
                        Some(code) => {
                            window.set_feedback(format!("App exited with code {code}").into());
                        }
                        None => window.set_feedback("".into()),
                    }
                }
            }
        },
    );
    (clock_timer, child_timer)
}

fn apps_root_mtimes(roots: &[PathBuf]) -> Vec<Option<std::time::SystemTime>> {
    roots
        .iter()
        .map(|root| {
            fs::metadata(root)
                .and_then(|metadata| metadata.modified())
                .ok()
        })
        .collect()
}

fn refresh_tiles_at(
    builtin: &[Tile],
    apps_roots: &[&Path],
    tiles: &Rc<RefCell<Vec<Tile>>>,
    views: &Rc<slint::VecModel<TileView>>,
    state: Option<&Rc<std::cell::Cell<usize>>>,
    window: Option<&slint::Weak<MainWindow>>,
) {
    *tiles.borrow_mut() = build_tiles(builtin.to_vec(), apps_roots);
    let fresh = tiles.borrow().iter().map(tile_view).collect::<Vec<_>>();
    views.set_vec(fresh);
    let clamped = state.map(|state| {
        let clamped = state.get().min(tiles.borrow().len().saturating_sub(1));
        state.set(clamped);
        clamped
    });
    if let (Some(clamped), Some(Some(window))) = (clamped, window.map(|window| window.upgrade())) {
        window.set_focused_index(clamped as i32);
        let fresh = tiles.borrow();
        set_hero(&window, &fresh, views, clamped, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static MOCK_MILLIS: AtomicU64 = AtomicU64::new(0);

    struct MockPlatform;

    impl slint::platform::Platform for MockPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Err(slint::PlatformError::NoEventLoopProvider)
        }

        fn duration_since_start(&self) -> Duration {
            Duration::from_millis(MOCK_MILLIS.load(Ordering::Relaxed))
        }
    }

    fn app(root: &Path, id: &str, name: &str) {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("app.toml"),
            format!(
                "name = \"{}\"\nversion = \"1\"\ncommand = [\"/bin/true\"]\n",
                name
            ),
        )
        .unwrap();
    }

    #[test]
    fn timers_stay_alive_and_reap_cli_started_apps() {
        let _ = slint::platform::set_platform(Box::new(MockPlatform));
        let root = std::env::temp_dir().join(format!("albox-t665-timers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        app(&root, "first", "First");

        let roots = vec![root.clone()];
        let root_refs: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
        let tiles = Rc::new(RefCell::new(build_tiles(default_tiles(), &root_refs)));
        let views = Rc::new(slint::VecModel::from(
            tiles.borrow().iter().map(tile_view).collect::<Vec<_>>(),
        ));
        let state = Rc::new(std::cell::Cell::new(0));
        let last_mtime = Rc::new(RefCell::new(apps_root_mtimes(&roots)));
        let clock_fired = Rc::new(std::cell::Cell::new(0));
        let clock_count = clock_fired.clone();
        let paths = RuntimePaths {
            pid_dir: root.join("run"),
            log_dir: root.join("log"),
            data_root: root.join("data"),
        };
        let live = root.join("live-app.toml");
        fs::write(
            &live,
            "name = \"First\"\nversion = \"1\"\ncommand = [\"/bin/sh\", \"-c\", \"sleep 0.2\"]\n",
        )
        .unwrap();
        let live_dir = root.join("live");
        fs::create_dir_all(&live_dir).unwrap();
        fs::copy(&live, live_dir.join("app.toml")).unwrap();
        let launch_tile = albox_launcher::model::Tile {
            id: "live".into(),
            label: "First".into(),
            icon: "F".into(),
            color: "#123456".into(),
            kind: albox_launcher::model::TileKind::App,
            action: albox_launcher::model::TileAction::Launch {
                argv: vec!["/bin/sh".into(), "-c".into(), "sleep 0.2".into()],
                env: std::collections::BTreeMap::new(),
                app_dir: live_dir.clone(),
            },
            icon_path: None,
        };
        assert!(matches!(
            process::start_app(&launch_tile, &paths, process::DEFAULT_STOP_GRACE).unwrap(),
            process::StartResult::Started { .. }
        ));
        let child = Rc::new(RefCell::new(None));
        let (_clock_timer, _child_timer) = start_timers(
            roots,
            default_tiles(),
            tiles.clone(),
            views,
            child.clone(),
            Some(state),
            last_mtime.clone(),
            move || clock_count.set(clock_count.get() + 1),
            None,
            paths.clone(),
        );
        assert_eq!(clock_fired.get(), 0);

        MOCK_MILLIS.store(120, Ordering::Relaxed);
        slint::platform::update_timers_and_animations();

        app(&root, "second", "Second");
        std::thread::sleep(Duration::from_millis(250));
        MOCK_MILLIS.store(150, Ordering::Relaxed);
        slint::platform::update_timers_and_animations();
        assert_eq!(
            process::app_status("live", &paths),
            albox_launcher::process::AppStatus::Stopped,
            "child-exit timer did not reap CLI-style start"
        );
        assert_eq!(clock_fired.get(), 0, "1s clock timer fired early");

        MOCK_MILLIS.store(1100, Ordering::Relaxed);
        slint::platform::update_timers_and_animations();
        assert!(clock_fired.get() > 0, "1s clock timer did not fire");

        let _ = fs::remove_dir_all(&root);
    }
}
