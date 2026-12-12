use albox_launcher::model::{
    activation_message, build_tiles, default_apps_dirs, default_tiles, filter_hidden,
    hidden_file_path, load_hidden, load_tiles, move_focus, network_status, save_hidden,
    Direction, Tile, TileAction,
};
use albox_launcher::process::{self, AppStatus, RuntimePaths};
use albox_launcher::{hero_glow, tile_view, GlowView, MainWindow, TileView};
use slint::{ComponentHandle, Model, SharedString};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::rc::Rc;
use std::{fs, time::Duration};

const MODE_BROWSE: i32 = 0;
const MODE_LAUNCHING: i32 = 1;
pub const HOLD_MS: u64 = 500;
pub const TOAST_MS: u64 = 4000;
/// Fallback when the window is gone; the live count is `MainWindow.columns`.
const COLUMNS: usize = 6;

pub fn view_at(views: &slint::VecModel<TileView>, index: usize) -> Option<TileView> {
    views.row_data(index)
}

pub fn set_hero(
    window: &MainWindow,
    tiles: &[Tile],
    views: &slint::VecModel<TileView>,
    index: usize,
    force: bool,
) {
    let (Some(tile), Some(view)) = (tiles.get(index), view_at(views, index)) else {
        window.set_hero_a(TileView::default());
        window.set_hero_b(TileView::default());
        window.set_splash_data(TileView::default());
        return;
    };
    if !force && window.get_focused_index() == index as i32 && window.get_hero_a().label == view.label {
        return;
    }
    let glow: GlowView = hero_glow(tile, &view);
    if window.get_hero_a_front() {
        window.set_hero_b(view.clone());
        window.set_hero_b_glow(glow);
        window.set_hero_a_front(false);
    } else {
        window.set_hero_a(view.clone());
        window.set_hero_a_glow(glow);
        window.set_hero_a_front(true);
    }
    window.set_splash_data(view);
}

pub fn show_toast(window: &MainWindow, toast_timer: &Rc<slint::Timer>, message: &str) {
    window.set_toast(message.into());
    toast_timer.restart();
}

pub struct LauncherHandles {
    pub tiles: Rc<RefCell<Vec<Tile>>>,
    pub views: Rc<slint::VecModel<TileView>>,
    pub state: Rc<Cell<usize>>,
    pub hold_timer: Rc<slint::Timer>,
    pub toast_timer: Rc<slint::Timer>,
    pub hidden: Rc<RefCell<HashSet<String>>>,
    pub hidden_path: PathBuf,
}

fn menu_items(tile: &Tile) -> Vec<String> {
    match tile.action {
        TileAction::Builtin => ["Status", "Hide"].map(str::to_string).to_vec(),
        TileAction::Launch { .. } => ["Start", "Stop", "Status", "Hide"]
            .map(str::to_string)
            .to_vec(),
    }
}

pub fn wire_window(
    window: &MainWindow,
    builtin_tiles: Vec<Tile>,
    apps_roots: Vec<PathBuf>,
    paths: RuntimePaths,
) -> LauncherHandles {
    let roots: Vec<&Path> = apps_roots.iter().map(PathBuf::as_path).collect();
    let hidden_path = hidden_file_path(&paths.data_root);
    let hidden = Rc::new(RefCell::new(load_hidden(&hidden_path)));
    let initial = filter_hidden(build_tiles(builtin_tiles.clone(), &roots), &hidden.borrow());
    let tiles = Rc::new(RefCell::new(initial));
    let views = Rc::new(slint::VecModel::from(
        tiles.borrow().iter().map(tile_view).collect::<Vec<_>>(),
    ));
    window.set_tiles(views.clone().into());
    window.set_network_text(format!("Network: {}", network_status(None)).into());
    set_hero(window, &tiles.borrow(), &views, 0, true);
    let state = Rc::new(Cell::new(0usize));
    let child: Rc<RefCell<Option<(String, Child)>>> = Rc::new(RefCell::new(None));
    let hold_timer = Rc::new(slint::Timer::default());
    let toast_timer = Rc::new(slint::Timer::default());
    let held = Rc::new(Cell::new(false));
    let hold_fired = Rc::new(Cell::new(false));

    let toast_window = window.as_weak();
    toast_timer.start(
        slint::TimerMode::SingleShot,
        Duration::from_millis(TOAST_MS),
        move || {
            if let Some(window) = toast_window.upgrade() {
                window.set_toast("".into());
            }
        },
    );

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
            let columns = window.upgrade().map_or(COLUMNS, |w| w.get_columns() as usize);
            let next = move_focus(previous, count, columns, direction);
            state.set(next);
            if next != previous && smoke_mode() {
                println!("LAUNCHER_FOCUS_MOVED {previous}->{next}");
            }
            if let Some(window) = window.upgrade() {
                window.set_focused_index(next as i32);
                window.set_idle_phase(0);
                if next != previous {
                    set_hero(&window, &tiles.borrow(), &views, next, false);
                }
            }
        });
    }

    let refresh = {
        let builtin = builtin_tiles.clone();
        let apps_roots = apps_roots.clone();
        let tiles = tiles.clone();
        let views = views.clone();
        let state = state.clone();
        let hidden = hidden.clone();
        let hidden_path = hidden_path.clone();
        let window = window.as_weak();
        move || {
            let visible = filter_hidden(
                build_tiles(builtin.clone(), &apps_roots.iter().map(PathBuf::as_path).collect::<Vec<_>>()),
                &load_hidden(&hidden_path),
            );
            *hidden.borrow_mut() = load_hidden(&hidden_path);
            *tiles.borrow_mut() = visible;
            let fresh = tiles.borrow().iter().map(tile_view).collect::<Vec<_>>();
            views.set_vec(fresh);
            let clamped = state.get().min(tiles.borrow().len().saturating_sub(1));
            state.set(clamped);
            if let Some(window) = window.upgrade() {
                window.set_focused_index(clamped as i32);
                set_hero(&window, &tiles.borrow(), &views, clamped, true);
                window.set_menu_items(empty_menu());
                window.set_menu_selected(0);
            }
        }
    };

    let activate_at = {
        let window = window.as_weak();
        let tiles = tiles.clone();
        let child = child.clone();
        let paths = paths.clone();
        let toast = toast_timer.clone();
        move |index: usize| {
            let Some(window) = window.upgrade() else {
                return;
            };
            window.set_idle_phase(0);
            let Some(tile) = tiles.borrow().get(index).cloned() else {
                return;
            };
            match tile.action {
                TileAction::Builtin => {
                    if smoke_mode() {
                        println!("LAUNCHER_TILE_ACTIVATED id={}", tile.id);
                    }
                    show_toast(&window, &toast, &activation_message(&tile));
                }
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
                            show_toast(&window, &toast, &message);
                        }
                        Err(error) => {
                            window.set_mode(MODE_BROWSE);
                            show_toast(
                                &window,
                                &toast,
                                &format!("Failed to start {}: {}", tile.label, error),
                            );
                        }
                    }
                }
            }
        }
    };

    {
        let window = window.as_weak();
        let state = state.clone();
        let views = views.clone();
        let activate = activate_at.clone();
        window.unwrap().on_activate(move || {
            if let Some(window) = window.upgrade() {
                window.set_idle_phase(0);
                if let Some(view) = view_at(&views, state.get()) {
                    window.set_splash_data(view);
                }
            }
            let index = state.get();
            if let Some(window) = window.upgrade() {
                window.set_menu_items(empty_menu());
            }
            activate(index);
        });
    }

    {
        let window = window.as_weak();
        let state = state.clone();
        let views = views.clone();
        let held = held.clone();
        let hold_fired = hold_fired.clone();
        let hold_restart = hold_timer.clone();
        window.unwrap().on_ok_pressed(move || {
            held.set(true);
            hold_fired.set(false);
            hold_restart.restart();
            let Some(window) = window.upgrade() else {
                return;
            };
            window.set_pressed(true);
            window.set_idle_phase(0);
            if let Some(view) = view_at(&views, state.get()) {
                window.set_splash_data(view);
            }
        });
    }

    {
        let window = window.as_weak();
        let state = state.clone();
        let activate = activate_at.clone();
        let held = held.clone();
        let hold_fired = hold_fired.clone();
        window.unwrap().on_ok_released(move || {
            held.set(false);
            if hold_fired.replace(false) {
                return;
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
        let tiles = tiles.clone();
        let views = views.clone();
        let activate = activate_at.clone();
        window.unwrap().on_tile_clicked(move |index| {
            let index = index.max(0) as usize;
            state.set(index);
            if let Some(window) = window.upgrade() {
                window.set_focused_index(index as i32);
                set_hero(&window, &tiles.borrow(), &views, index, false);
                if let Some(view) = view_at(&views, index) {
                    window.set_splash_data(view);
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
            let columns = window.upgrade().map_or(COLUMNS, |w| w.get_columns() as usize);
            let next = move_focus(previous, tiles.borrow().len(), columns, direction);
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
        let state = state.clone();
        let tiles = tiles.clone();
        window.unwrap().on_tile_context_menu(move |index| {
            let index = index.max(0) as usize;
            state.set(index);
            if let Some(window) = window.upgrade() {
                window.set_focused_index(index as i32);
                window.set_pressed(false);
                if let Some(tile) = tiles.borrow().get(index) {
                    let items = menu_items(tile);
                    window.set_menu_items(menu_model(items));
                }
                window.set_menu_selected(0);
            }
        });
    }

    {
        let window = window.as_weak();
        window.unwrap().on_menu_hovered(move |index| {
            if let Some(window) = window.upgrade() {
                window.set_menu_selected(index.max(0));
            }
        });
    }

    {
        let window = window.as_weak();
        let state = state.clone();
        let tiles = tiles.clone();
        let paths = paths.clone();
        let toast = toast_timer.clone();
        let refresh = refresh.clone();
        let hidden_path = hidden_path.clone();
        let hidden = hidden.clone();
        window.unwrap().on_menu_clicked(move |index| {
            let index = index.max(0) as usize;
            let Some(window) = window.upgrade() else {
                return;
            };
            let selected = state.get();
            let Some(tile) = tiles.borrow().get(selected).cloned() else {
                return;
            };
            let action = window
                .get_menu_items()
                .row_data(index)
                .unwrap_or_default();
            window.set_menu_items(empty_menu());
            window.set_menu_selected(0);
            match action.as_str() {
                "Start" => activate_at(selected),
                "Stop" => {
                    let result = process::stop_app(&tile.id, &paths, process::DEFAULT_STOP_GRACE);
                    let message = match result {
                        Ok(true) => format!("Stopped {}", tile.label),
                        Ok(false) => format!("{} is not running", tile.label),
                        Err(error) => format!("Failed to stop {}: {}", tile.label, error),
                    };
                    show_toast(&window, &toast, &message);
                }
                "Status" => {
                    let message = match process::app_status(&tile.id, &paths) {
                        AppStatus::Running { pid } => {
                            format!("{}: Running (pid {pid})", tile.label)
                        }
                        AppStatus::Stopped => format!("{}: Stopped", tile.label),
                        AppStatus::Crashed { code } => {
                            format!("{}: Crashed (code {code})", tile.label)
                        }
                    };
                    show_toast(&window, &toast, &message);
                }
                "Hide" => {
                    hidden.borrow_mut().insert(tile.id.clone());
                    if let Err(error) = save_hidden(&hidden_path, &hidden.borrow()) {
                        show_toast(&window, &toast, &format!("Failed to hide: {error}"));
                        return;
                    }
                    refresh();
                    show_toast(&window, &toast, &format!("Hid {}", tile.label));
                }
                _ => {}
            }
        });
    }

    {
        let window = window.as_weak();
        let toast = toast_timer.clone();
        window.unwrap().on_go_back(move || {
            if let Some(window) = window.upgrade() {
                window.set_mode(MODE_BROWSE);
                window.set_toast("".into());
                window.set_menu_items(empty_menu());
                toast.stop();
            }
        });
    }

    {
        let window = window.as_weak();
        let tiles = tiles.clone();
        let state = state.clone();
        let held = held.clone();
        let hold_fired = hold_fired.clone();
        hold_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(HOLD_MS),
            move || {
                if !held.get() {
                    return;
                }
                hold_fired.set(true);
                if let Some(window) = window.upgrade() {
                    window.set_pressed(false);
                    window.set_pressed(true);
                    if let Some(tile) = tiles.borrow().get(state.get()) {
                        let items = menu_items(tile);
                        window.set_menu_items(menu_model(items));
                    }
                    window.set_menu_selected(0);
                }
            },
        );
    }

    LauncherHandles {
        tiles,
        views,
        state,
        hold_timer,
        toast_timer,
        hidden,
        hidden_path,
    }
}

fn menu_model(items: Vec<String>) -> slint::ModelRc<SharedString> {
    Rc::new(slint::VecModel::from(
        items.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
    .into()
}

fn empty_menu() -> slint::ModelRc<SharedString> {
    menu_model(Vec::new())
}

/// Controlled-test mode: builtin default tiles only, no app discovery, and
/// diagnostic markers on stdout. Never set in production.
fn smoke_mode() -> bool {
    std::env::var_os("ALBOX_WAYLAND_SMOKE").is_some()
}

fn main() -> Result<(), slint::PlatformError> {
    let smoke = smoke_mode();
    let builtin_tiles = if smoke {
        default_tiles()
    } else {
        fs::read_to_string("/usr/share/albox-launcher/tiles.toml")
            .or_else(|_| fs::read_to_string("data/tiles.toml"))
            .map(|contents| load_tiles(&contents))
            .unwrap_or_else(|_| default_tiles())
    };
    let apps_roots: Vec<PathBuf> = if smoke {
        Vec::new()
    } else {
        default_apps_dirs().iter().map(|path| path.to_path_buf()).collect()
    };
    // Report the renderer *request* only; it is not proof of the GPU in use.
    match std::env::var("SLINT_BACKEND") {
        Ok(request) if request.contains("software") => println!(
            "LAUNCHER_RENDERER_REQUEST software reason={}",
            std::env::var("ALBOX_SOFTWARE_REASON").unwrap_or_else(|_| "unspecified".into())
        ),
        Ok(request) => println!("LAUNCHER_RENDERER_REQUEST {request}"),
        Err(_) => println!("LAUNCHER_RENDERER_REQUEST gl-first"),
    }
    let paths = RuntimePaths::from_env();
    let window = MainWindow::new()?;
    let handles = wire_window(&window, builtin_tiles.clone(), apps_roots.clone(), paths.clone());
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
        builtin_tiles,
        handles,
        Rc::new(RefCell::new(initial_mtimes)),
        clock_tick,
        Some(window.as_weak()),
        paths,
    );
    let _idle_timer = idle_timer;

    window.run()
}

#[allow(clippy::too_many_arguments)]
fn start_timers(
    apps_roots: Vec<PathBuf>,
    builtin: Vec<Tile>,
    handles: LauncherHandles,
    last_mtime: Rc<RefCell<Vec<Option<std::time::SystemTime>>>>,
    clock_tick: impl FnMut() + 'static,
    window: Option<slint::Weak<MainWindow>>,
    paths: RuntimePaths,
) -> (slint::Timer, slint::Timer) {
    let LauncherHandles {
        tiles,
        views,
        state,
        toast_timer,
        ..
    } = handles;
    let clock_timer = slint::Timer::default();
    let child_timer = slint::Timer::default();
    let tick_apps_roots = apps_roots.clone();
    let tick_builtin = builtin.clone();
    let tick_tiles = tiles.clone();
    let tick_views = views.clone();
    let tick_window = window.clone();
    let tick_state = state.clone();
    let tick_hidden = hidden_file_path(&paths.data_root);
    let tick_toast = toast_timer.clone();
    let mut clock_tick = clock_tick;
    clock_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || {
            clock_tick();
            let mtime = apps_root_mtimes(&tick_apps_roots);
            if mtime != *last_mtime.borrow() {
                *last_mtime.borrow_mut() = mtime;
                refresh_tiles_at(
                    &tick_builtin,
                    &tick_apps_roots,
                    &tick_hidden,
                    &tick_tiles,
                    &tick_views,
                    Some(&tick_state),
                    tick_window.as_ref(),
                );
                if let Some(Some(window)) = tick_window.as_ref().map(|window| window.upgrade()) {
                    show_toast(&window, &tick_toast, "Apps updated");
                }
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
                refresh_tiles_at(
                    &builtin,
                    &apps_roots,
                    &hidden_file_path(&paths.data_root),
                    &tiles,
                    &views,
                    Some(&state),
                    window.as_ref(),
                );
                if let Some(Some(window)) = window.as_ref().map(|window| window.upgrade()) {
                    window.set_mode(MODE_BROWSE);
                    let failure = exited.iter().find_map(|(_, code)| match code {
                        Some(code) if *code != 0 => Some(*code),
                        _ => None,
                    });
                    match failure {
                        Some(code) => show_toast(
                            &window,
                            &toast_timer,
                            &format!("App exited with code {code}"),
                        ),
                        None => show_toast(&window, &toast_timer, "App exited"),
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
    apps_roots: &[PathBuf],
    hidden_path: &Path,
    tiles: &Rc<RefCell<Vec<Tile>>>,
    views: &slint::VecModel<TileView>,
    state: Option<&Rc<Cell<usize>>>,
    window: Option<&slint::Weak<MainWindow>>,
) {
    let hidden = load_hidden(hidden_path);
    let fresh_tiles = filter_hidden(
        build_tiles(builtin.to_vec(), &apps_roots.iter().map(PathBuf::as_path).collect::<Vec<_>>()),
        &hidden,
    );
    *tiles.borrow_mut() = fresh_tiles;
    let fresh = tiles.borrow().iter().map(tile_view).collect::<Vec<_>>();
    views.set_vec(fresh);
    let clamped = state.map(|state| {
        let clamped = state.get().min(tiles.borrow().len().saturating_sub(1));
        state.set(clamped);
        clamped
    });
    if let (Some(clamped), Some(Some(window))) = (clamped, window.map(|window| window.upgrade())) {
        window.set_focused_index(clamped as i32);
        set_hero(&window, &tiles.borrow(), views, clamped, true);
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
        let tiles = Rc::new(RefCell::new(build_tiles(default_tiles(), &[root.as_path()])));
        let views = Rc::new(slint::VecModel::from(
            tiles.borrow().iter().map(tile_view).collect::<Vec<_>>(),
        ));
        let state = Rc::new(Cell::new(0));
        let last_mtime = Rc::new(RefCell::new(apps_root_mtimes(&roots)));
        let clock_fired = Rc::new(Cell::new(0));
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
        let launch_tile = Tile {
            id: "live".into(),
            label: "First".into(),
            icon: "F".into(),
            color: "#123456".into(),
            kind: albox_launcher::model::TileKind::App,
            action: TileAction::Launch {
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
        let handles = LauncherHandles {
            tiles: tiles.clone(),
            views,
            state,
            hold_timer: Rc::new(slint::Timer::default()),
            toast_timer: Rc::new(slint::Timer::default()),
            hidden: Rc::new(RefCell::new(HashSet::new())),
            hidden_path: hidden_file_path(&paths.data_root),
        };
        let (_clock_timer, _child_timer) = start_timers(
            roots,
            default_tiles(),
            handles,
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
            AppStatus::Stopped,
            "child-exit timer did not reap CLI-style start"
        );
        assert_eq!(clock_fired.get(), 0, "1s clock timer fired early");

        MOCK_MILLIS.store(1100, Ordering::Relaxed);
        slint::platform::update_timers_and_animations();
        assert!(clock_fired.get() > 0, "1s clock timer did not fire");

        let _ = fs::remove_dir_all(&root);
    }
}
