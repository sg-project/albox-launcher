#![cfg(feature = "renderer-software")]

use albox_launcher::model::{Tile, TileAction, TileKind};
use albox_launcher::process::{AppStatus, RuntimePaths};
use albox_launcher::{hero_glow, tile_view, MainWindow};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Key, Platform, WindowEvent, WindowAdapter};
use slint::{ComponentHandle, Model};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[allow(dead_code)]
mod bin_controller {
    include!("../src/main.rs");
}

static MOCK_MILLIS: AtomicU64 = AtomicU64::new(0);

struct SwPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for SwPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(MOCK_MILLIS.load(Ordering::Relaxed))
    }
}

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from("/home/kiewn/scratch").join(format!(
            "t699-menu-toast-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn paths(&self) -> RuntimePaths {
        RuntimePaths {
            pid_dir: self.root.join("run"),
            log_dir: self.root.join("log"),
            data_root: self.root.join("data"),
        }
    }

    fn app(&self, id: &str, label: &str) -> Tile {
        let dir = self.root.join("apps").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("app.toml"),
            format!(
                "name = \"{label}\"\nversion = \"1\"\ncommand = [\"/bin/sh\", \"-c\", \"sleep 30\"]\n"
            ),
        )
        .unwrap();
        Tile {
            id: id.into(),
            label: label.into(),
            icon: "A".into(),
            color: "#315c9b".into(),
            kind: TileKind::App,
            action: TileAction::Launch {
                argv: vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()],
                env: BTreeMap::new(),
                app_dir: dir,
            },
            icon_path: None,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::write(self.root.join("run/demo.pid"), "99999999\n").ok();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn advance(millis: u64) {
    slint::platform::update_timers_and_animations();
    MOCK_MILLIS.fetch_add(millis, Ordering::Relaxed);
    slint::platform::update_timers_and_animations();
}

fn key(window: &MinimalSoftwareWindow, event: WindowEvent) {
    window.dispatch_event(event);
}

fn ok(window: &MinimalSoftwareWindow) {
    key(
        window,
        WindowEvent::KeyPressed {
            text: Key::Return.into(),
        },
    );
}

fn release_ok(window: &MinimalSoftwareWindow) {
    key(
        window,
        WindowEvent::KeyReleased {
            text: Key::Return.into(),
        },
    );
}

fn arrow(window: &MinimalSoftwareWindow, key_code: Key) {
    key(
        window,
        WindowEvent::KeyPressed {
            text: key_code.into(),
        },
    );
}

fn draw(window: &MinimalSoftwareWindow, width: usize, height: usize) -> Vec<PremultipliedRgbaColor> {
    let mut buffer = vec![PremultipliedRgbaColor::default(); width * height];
    window.draw_if_needed(|renderer| { renderer.render(&mut buffer, width); });
    buffer
}

fn save_ppm(buffer: &[PremultipliedRgbaColor], width: usize, height: usize, path: &Path) {
    let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
    for pixel in buffer {
        ppm.push(pixel.red);
        ppm.push(pixel.green);
        ppm.push(pixel.blue);
    }
    std::fs::write(path, ppm).unwrap();
}

fn menu(ui: &MainWindow) -> Vec<String> {
    (0..ui.get_menu_items().row_count())
        .filter_map(|index| ui.get_menu_items().row_data(index).map(String::from))
        .collect()
}

fn count_text_pixels(buffer: &[PremultipliedRgbaColor], width: usize, rect: (usize, usize, usize, usize)) -> usize {
    let (left, top, right, bottom) = rect;
    (top..bottom)
        .flat_map(|y| (left..right).map(move |x| buffer[y * width + x]))
        .filter(|pixel| pixel.red > 120 && pixel.green > 120 && pixel.blue > 120)
        .count()
}

fn count_surface_pixels(buffer: &[PremultipliedRgbaColor], width: usize, rect: (usize, usize, usize, usize)) -> usize {
    let (left, top, right, bottom) = rect;
    (top..bottom)
        .flat_map(|y| (left..right).map(move |x| buffer[y * width + x]))
        .filter(|pixel| (24..40).contains(&pixel.red) && (24..45).contains(&pixel.green) && (30..50).contains(&pixel.blue))
        .count()
}

fn check_geometry(ui: &MainWindow, window: &MinimalSoftwareWindow, width: usize, height: usize, label: &str, expected_menu_y: f32) -> Vec<PremultipliedRgbaColor> {
    let u = ui.get_u();
    let gx = ui.get_grid_x();
    let dy = if expected_menu_y > 100.0 { ui.get_bottom_dy() } else { 0.0 };
    let status_x = ui.get_status_x();
    let status_y = ui.get_status_y();
    assert!(
        (status_x - (width as f32 - 348.0 * u)).abs() < 1.0,
        "{label}: status corner x={status_x}, expected top right"
    );
    assert!(
        (status_y - 48.0 * u).abs() < 1.0,
        "{label}: status corner y={status_y}"
    );
    let menu_x = ui.get_menu_x();
    let menu_y = ui.get_menu_y();
    assert!(
        (menu_y - (expected_menu_y * u + dy)).abs() < 1.0,
        "{label}: menu y={menu_y}, expected {expected_menu_y}u beside the focused tile"
    );
    assert!(
        (menu_x - (gx + 250.0 * u)).abs() < 1.0,
        "{label}: menu x={menu_x}, expected right of column 0"
    );
    let buffer = draw(window, width, height);
    let status_left = status_x as usize;
    let status_top = status_y as usize;
    let status_right = (status_x + 300.0 * u) as usize;
    let status_bottom = (status_y + 70.0 * u) as usize;
    let status_pixels = count_text_pixels(
        &buffer,
        width,
        (status_left, status_top, status_right.min(width), status_bottom.min(height)),
    );
    assert!(status_pixels > 20, "{label}: status corner has no text pixels ({status_pixels})");
    let left_of_status = count_text_pixels(
        &buffer,
        width,
        (status_left.saturating_sub(100), status_top, status_left, status_bottom.min(height)),
    );
    assert!(
        left_of_status < status_pixels,
        "{label}: status corner text is not in the right corner ({left_of_status} vs {status_pixels})"
    );
    let menu_left = menu_x as usize;
    let menu_top = menu_y as usize;
    let menu_right = (menu_x + 250.0 * u) as usize;
    let menu_bottom = (menu_y + 112.0 * u) as usize;
    let menu_pixels = count_surface_pixels(
        &buffer,
        width,
        (menu_left, menu_top, menu_right.min(width), menu_bottom.min(height)),
    );
    assert!(menu_pixels > 100, "{label}: menu card is not at the focused tile ({menu_pixels})");
    let old_menu_pixels = count_surface_pixels(
        &buffer,
        width,
        (menu_left, 0, menu_right.min(width), (112.0 * u) as usize),
    );
    assert!(old_menu_pixels < 20, "{label}: menu card still drawn at y=0 ({old_menu_pixels} pixels)");
    buffer
}

#[test]
fn long_press_and_right_click_open_menu_and_drive_status_hide_toast() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(SwPlatform {
        window: window.clone(),
    }))
    .ok();
    let (width, height) = (1920usize, 1080usize);
    window.set_size(slint::PhysicalSize::new(width as u32, height as u32));
    let fixture = Fixture::new();
    let paths = fixture.paths();
    let apps_root = fixture.root.join("apps");
    let demo = fixture.app("demo", "Demo App");

    let ui = MainWindow::new().unwrap();
    let builtins = vec![Tile {
        id: "video".into(),
        label: "Video".into(),
        icon: "V".into(),
        color: "#7353a6".into(),
        kind: TileKind::App,
        action: TileAction::Builtin,
        icon_path: None,
    }];
    let hero_view = tile_view(&demo);
    let glow = hero_glow(&demo, &hero_view);
    ui.set_hero_a(hero_view.clone());
    ui.set_hero_b(hero_view.clone());
    ui.set_hero_a_glow(glow.clone());
    ui.set_hero_b_glow(glow);
    ui.set_splash_data(hero_view.clone());
    ui.show().unwrap();
    let handles = bin_controller::wire_window(
        &ui,
        builtins,
        vec![apps_root.clone()],
        paths.clone(),
    );

    assert_eq!(handles.tiles.borrow().len(), 2, "builtin + user tile");
    assert_eq!(ui.get_focused_index(), 0);
    assert_eq!(ui.get_toast(), "");

    let clock = ui.get_clock_text().to_string();
    let network = ui.get_network_text().to_string();
    assert_eq!(clock, "--:--", "status clock must be set by main only");
    assert_eq!(network, "Network: Unknown", "status network missing");

    ok(&window);
    advance(550);
    assert_eq!(
        menu(&ui),
        ["Status", "Hide"],
        "500ms hold on a builtin must open its menu"
    );
    release_ok(&window);
    assert_eq!(menu(&ui), ["Status", "Hide"], "release must not activate after hold");
    key(
        &window,
        WindowEvent::KeyPressed {
            text: Key::Escape.into(),
        },
    );
    assert!(menu(&ui).is_empty(), "Back must close the menu");
    assert_eq!(handles.state.get(), 0, "closing menu kept tile focus");

    window.dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(ui.get_grid_x() + 100.0 * ui.get_u(), 870.0 * ui.get_u() + ui.get_bottom_dy()),
        button: slint::platform::PointerEventButton::Right,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(ui.get_grid_x() + 100.0 * ui.get_u(), 870.0 * ui.get_u() + ui.get_bottom_dy()),
        button: slint::platform::PointerEventButton::Right,
    });
    assert_eq!(handles.state.get(), 0);
    assert_eq!(menu(&ui), ["Status", "Hide"], "right-click opens menu");

    arrow(&window, Key::DownArrow);
    assert_eq!(ui.get_menu_selected(), 1, "Down moves menu selection");
    arrow(&window, Key::UpArrow);
    assert_eq!(ui.get_menu_selected(), 0, "Up moves menu selection");
    arrow(&window, Key::LeftArrow);
    assert_eq!(ui.get_menu_selected(), 0, "Left ignored while menu open");
    ok(&window);
    release_ok(&window);
    assert!(ui.get_toast().contains("Stopped"), "Status toast: {}", ui.get_toast());
    assert!(menu(&ui).is_empty(), "menu closes after an action");

    ok(&window);
    advance(550);
    release_ok(&window);
    assert_eq!(menu(&ui), ["Status", "Hide"]);
    arrow(&window, Key::DownArrow);
    assert_eq!(ui.get_menu_selected(), 1, "Down clamps at last builtin menu item");
    ok(&window);
    release_ok(&window);
    assert_eq!(ui.get_toast(), "Hid Video", "Hide toast: {}", ui.get_toast());
    assert_eq!(handles.tiles.borrow().len(), 1, "hidden tile removed immediately");
    assert_eq!(handles.tiles.borrow()[0].id, "demo");
    let hidden = std::fs::read_to_string(albox_launcher::model::hidden_file_path(&fixture.root.join("data"))).unwrap();
    assert!(hidden.contains("video"), "hidden.toml must persist the id: {hidden}");

    let toast_before = ui.get_toast().to_string();
    ok(&window);
    advance(550);
    assert_eq!(
        menu(&ui),
        ["Start", "Stop", "Status", "Hide"],
        "launch tile has all four menu actions"
    );
    release_ok(&window);
    arrow(&window, Key::DownArrow);
    arrow(&window, Key::DownArrow);
    assert_eq!(ui.get_menu_selected(), 2);
    ok(&window);
    release_ok(&window);
    assert!(
        ui.get_toast().starts_with("Demo App: "),
        "Status toast: {}",
        ui.get_toast()
    );
    assert_ne!(ui.get_toast().to_string(), toast_before);

    key(
        &window,
        WindowEvent::KeyPressed {
            text: Key::Escape.into(),
        },
    );
    assert!(menu(&ui).is_empty());
    key(
        &window,
        WindowEvent::KeyPressed {
            text: Key::Escape.into(),
        },
    );
    assert_eq!(ui.get_toast(), "", "Back dismisses toast immediately");

    ok(&window);
    release_ok(&window);
    assert!(ui.get_toast().starts_with("Started Demo App"), "short OK activates: {}", ui.get_toast());
    assert!(matches!(
        albox_launcher::process::app_status("demo", &paths),
        AppStatus::Running { .. }
    ));
    advance(4100);
    assert_eq!(ui.get_toast(), "", "toast auto-dismisses after 4s");

    ui.set_mode(0);
    ok(&window);
    advance(550);
    release_ok(&window);
    ui.set_toast("Demo App: Stopped".into());
    advance(100);
    let buffer = draw(&window, width, height);
    save_ppm(&buffer, width, height, &PathBuf::from("/home/kiewn/scratch/t699-menu-toast.ppm"));

    assert_eq!(handles.hidden_path, fixture.root.join("data/hidden.toml"));
    assert!(Path::new("/home/kiewn/scratch/t699-menu-toast.ppm").is_file());
}

fn check_layout_at(width: usize, height: usize) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(SwPlatform {
        window: window.clone(),
    }))
    .ok();
    window.set_size(slint::PhysicalSize::new(width as u32, height as u32));
    let fixture = Fixture::new();
    let paths = fixture.paths();
    let demo = fixture.app("demo", "Demo App");
    let ui = MainWindow::new().unwrap();
    let hero = tile_view(&demo);
    let glow = hero_glow(&demo, &hero);
    ui.set_hero_a(hero.clone());
    ui.set_hero_b(hero.clone());
    ui.set_hero_a_glow(glow.clone());
    ui.set_hero_b_glow(glow);
    ui.set_splash_data(hero);
    ui.show().unwrap();
    let _handles = bin_controller::wire_window(
        &ui,
        vec![Tile {
            id: "video".into(),
            label: "Video".into(),
            icon: "V".into(),
            color: "#7353a6".into(),
            kind: TileKind::App,
            action: TileAction::Builtin,
            icon_path: None,
        }],
        vec![fixture.root.join("apps")],
        paths,
    );
    ok(&window);
    advance(550);
    release_ok(&window);
    assert_eq!(menu(&ui), ["Status", "Hide"]);

    let buffer = check_geometry(&ui, &window, width, height, &format!("{width}x{height}"), 800.0);
    save_ppm(
        &buffer,
        width,
        height,
        &PathBuf::from(format!("/home/kiewn/scratch/t699-geometry-{width}x{height}.ppm")),
    );
}

#[test]
fn status_corner_and_menu_are_placed_correctly_at_1280x720() {
    check_layout_at(1280, 720);
}

#[test]
fn status_corner_and_menu_are_placed_correctly_at_1920x1080() {
    check_layout_at(1920, 1080);
}

#[test]
fn menu_beside_second_row_tile_uses_tile_offset() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(SwPlatform {
        window: window.clone(),
    }))
    .ok();
    let (width, height) = (1920usize, 1080usize);
    window.set_size(slint::PhysicalSize::new(width as u32, height as u32));
    let fixture = Fixture::new();
    let paths = fixture.paths();
    let builtin = Tile {
        id: "video".into(),
        label: "Video".into(),
        icon: "V".into(),
        color: "#7353a6".into(),
        kind: TileKind::App,
        action: TileAction::Builtin,
        icon_path: None,
    };
    for index in 0..7 {
        fixture.app(&format!("app{index}"), &format!("App {index}"));
    }
    let ui = MainWindow::new().unwrap();
    let hero = tile_view(&builtin);
    let glow = hero_glow(&builtin, &hero);
    ui.set_hero_a(hero.clone());
    ui.set_hero_b(hero.clone());
    ui.set_hero_a_glow(glow.clone());
    ui.set_hero_b_glow(glow);
    ui.set_splash_data(hero);
    ui.show().unwrap();
    let handles = bin_controller::wire_window(
        &ui,
        vec![builtin],
        vec![fixture.root.join("apps")],
        paths,
    );
    assert_eq!(handles.tiles.borrow().len(), 8);

    arrow(&window, Key::DownArrow);
    assert_eq!(ui.get_focused_index(), 6, "focus reaches the second row");
    window.dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(ui.get_grid_x() + 100.0 * ui.get_u(), 160.0 * ui.get_u()),
        button: slint::platform::PointerEventButton::Right,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(ui.get_grid_x() + 100.0 * ui.get_u(), 160.0 * ui.get_u()),
        button: slint::platform::PointerEventButton::Right,
    });
    assert_eq!(menu(&ui), ["Start", "Stop", "Status", "Hide"], "right-click opens the row-1 tile menu");
    assert_eq!(ui.get_focused_index(), 6);

    let buffer = check_geometry(&ui, &window, width, height, "row-1", 90.0);
    save_ppm(
        &buffer,
        width,
        height,
        &PathBuf::from("/home/kiewn/scratch/t699-menu-row1.ppm"),
    );
}
