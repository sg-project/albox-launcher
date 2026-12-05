mod model;

use model::{activation_message, default_tiles, load_tiles, move_focus, network_status, Direction, Tile};
use std::rc::Rc;
use std::{fs, time::Duration};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let tiles = fs::read_to_string("/usr/share/albox-launcher/tiles.toml")
        .or_else(|_| fs::read_to_string("data/tiles.toml"))
        .map(|contents| load_tiles(&contents))
        .unwrap_or_else(|_| default_tiles());
    let window = MainWindow::new()?;
    let views: Vec<TileView> = tiles.iter().map(tile_view).collect();
    window.set_tiles(Rc::new(slint::VecModel::from(views)).into());
    window.set_network_text(format!("Network: {}", network_status(None)).into());
    let state = std::rc::Rc::new(std::cell::Cell::new(0usize));

    {
        let window = window.as_weak();
        let state = state.clone();
        let count = tiles.len();
        window.unwrap().on_move_focus(move |direction| {
            let direction = match direction { 0 => Direction::Left, 1 => Direction::Right, 2 => Direction::Up, _ => Direction::Down };
            let next = move_focus(state.get(), count, 4, direction);
            state.set(next);
            if let Some(window) = window.upgrade() { window.set_focused_index(next as i32); }
        });
    }
    {
        let window = window.as_weak();
        let state = state.clone();
        let tiles = tiles.clone();
        window.unwrap().on_activate(move || {
            if let (Some(window), Some(tile)) = (window.upgrade(), tiles.get(state.get())) {
                window.set_feedback(activation_message(tile).into());
            }
        });
    }
    {
        let window = window.as_weak();
        window.unwrap().on_go_back(move || {
            if let Some(window) = window.upgrade() { window.set_feedback("".into()); }
        });
    }

    let clock = window.as_weak();
    slint::Timer::default().start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
        if let Some(window) = clock.upgrade() {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
            let minutes = (now / 60) % (24 * 60);
            window.set_clock_text(format!("{:02}:{:02}", minutes / 60, minutes % 60).into());
        }
    });

    window.run()
}

fn tile_view(tile: &Tile) -> TileView {
    let digits = tile.color.trim_start_matches('#');
    let color = u32::from_str_radix(digits.get(..6).unwrap_or("315c9b"), 16)
        .map(|rgb| slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
        .unwrap_or(slint::Color::from_rgb_u8(49, 92, 155));
    TileView { label: tile.label.clone().into(), icon: tile.icon.clone().into(), color }
}

