use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TileKind {
    App,
    Settings,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Tile {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub color: String,
    pub kind: TileKind,
}

#[derive(Deserialize)]
struct TileFile {
    tiles: Vec<Tile>,
}

pub fn load_tiles(contents: &str) -> Vec<Tile> {
    toml::from_str::<TileFile>(contents)
        .ok()
        .filter(|file| !file.tiles.is_empty() && file.tiles.iter().all(valid_tile))
        .map(|file| file.tiles)
        .unwrap_or_else(default_tiles)
}

fn valid_tile(tile: &Tile) -> bool {
    !tile.id.trim().is_empty()
        && !tile.label.trim().is_empty()
        && !tile.icon.trim().is_empty()
        && tile.color.starts_with('#')
        && (tile.color.len() == 7 || tile.color.len() == 9)
}

pub fn default_tiles() -> Vec<Tile> {
    vec![
        Tile { id: "video".into(), label: "Video".into(), icon: "▶".into(), color: "#315c9b".into(), kind: TileKind::App },
        Tile { id: "music".into(), label: "Music".into(), icon: "♫".into(), color: "#7353a6".into(), kind: TileKind::App },
        Tile { id: "settings".into(), label: "Settings".into(), icon: "⚙".into(), color: "#596575".into(), kind: TileKind::Settings },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction { Left, Right, Up, Down }

pub fn move_focus(index: usize, count: usize, columns: usize, direction: Direction) -> usize {
    if count == 0 || columns == 0 { return 0; }
    let index = index.min(count - 1);
    let row = index / columns;
    let col = index % columns;
    match direction {
        Direction::Left if col > 0 => index - 1,
        Direction::Right if col + 1 < columns && index + 1 < count => index + 1,
        Direction::Up if row > 0 => (index - columns).min(count - 1),
        Direction::Down if index + columns < count => index + columns,
        _ => index,
    }
}

pub fn activation_message(tile: &Tile) -> String {
    format!("{} — Not installed yet", tile.label)
}

pub fn network_status(connected: Option<bool>) -> &'static str {
    match connected { Some(true) => "Connected", Some(false) => "Disconnected", None => "Unknown" }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r##"[[tiles]]
id="demo"
label="Demo"
icon="D"
color="#123456"
kind="app"
"##;

    #[test]
    fn parses_valid_tile_data() {
        assert_eq!(load_tiles(VALID)[0].id, "demo");
    }

    #[test]
    fn invalid_or_empty_data_uses_safe_fallback() {
        assert_eq!(load_tiles("[[tiles]]\nid='broken'")[0].id, "video");
        assert_eq!(load_tiles("[[tiles]]\nid=' '\nlabel='x'\nicon='x'\ncolor='#123456'\nkind='app'")[0].id, "video");
    }

    #[test]
    fn focus_stays_inside_grid_edges_and_short_last_row() {
        assert_eq!(move_focus(0, 5, 3, Direction::Left), 0);
        assert_eq!(move_focus(2, 5, 3, Direction::Right), 2);
        assert_eq!(move_focus(1, 5, 3, Direction::Down), 4);
        assert_eq!(move_focus(4, 5, 3, Direction::Down), 4);
        assert_eq!(move_focus(4, 5, 3, Direction::Up), 1);
    }

    #[test]
    fn activation_and_status_fallback_are_visible() {
        assert_eq!(activation_message(&default_tiles()[0]), "Video — Not installed yet");
        assert_eq!(network_status(None), "Unknown");
        assert_eq!(network_status(Some(true)), "Connected");
        assert_eq!(network_status(Some(false)), "Disconnected");
    }
}
