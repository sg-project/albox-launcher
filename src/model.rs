use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const USER_APPS_DIR: &str = "/mnt/data/apps";
pub const SYSTEM_APPS_DIR: &str = "/usr/apps";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TileKind {
    App,
    Settings,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TileAction {
    #[default]
    Builtin,
    Launch {
        argv: Vec<String>,
        env: BTreeMap<String, String>,
        app_dir: PathBuf,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Tile {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub color: String,
    pub kind: TileKind,
    #[serde(default, skip_deserializing)]
    pub action: TileAction,
    #[serde(skip)]
    pub icon_path: Option<PathBuf>,
}

impl Tile {
    pub fn action_app_dir(&self) -> &Path {
        match &self.action {
            TileAction::Launch { app_dir, .. } => app_dir,
            TileAction::Builtin => Path::new("-"),
        }
    }
}

#[derive(Deserialize)]
struct TileFile {
    tiles: Vec<Tile>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CommandField {
    Array(Vec<String>),
    Text(String),
}

#[derive(Deserialize)]
struct AppManifest {
    name: String,
    version: String,
    command: CommandField,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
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
        Tile {
            id: "video".into(),
            label: "Video".into(),
            icon: "▶".into(),
            color: "#315c9b".into(),
            kind: TileKind::App,
            action: TileAction::Builtin,
            icon_path: None,
        },
        Tile {
            id: "music".into(),
            label: "Music".into(),
            icon: "♫".into(),
            color: "#7353a6".into(),
            kind: TileKind::App,
            action: TileAction::Builtin,
            icon_path: None,
        },
        Tile {
            id: "settings".into(),
            label: "Settings".into(),
            icon: "⚙".into(),
            color: "#596575".into(),
            kind: TileKind::Settings,
            action: TileAction::Builtin,
            icon_path: None,
        },
    ]
}

pub fn split_command_line(input: &str) -> Option<Vec<String>> {
    let mut argv = Vec::new();
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    let mut quote: Option<char> = None;
    let mut started = false;
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (None, '\'' | '"') => {
                quote = Some(ch);
                started = true;
            }
            (Some(q), c) if c == q => quote = None,
            (None, '\\') => {
                started = true;
                match chars.next()? {
                    '\n' => {}
                    c => current.push(c),
                }
            }
            (Some('"'), '\\') => match chars.next()? {
                '"' | '\\' | '$' | '`' => current.push(chars.next().unwrap_or('?')),
                '\n' => {}
                c => {
                    current.push('\\');
                    current.push(c);
                }
            },
            (None, c) if c.is_whitespace() => {
                if started {
                    argv.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (_, c) => {
                started = true;
                current.push(c);
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if started {
        argv.push(current);
    }
    (!argv.is_empty() && argv.iter().all(|arg| !arg.is_empty() || argv.len() == 1)).then_some(argv)
}

fn valid_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

pub fn validate_expand_syntax(input: &str) -> Result<(), String> {
    let mut chars = input.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        match ch {
            '$' => {
                let Some((_, next)) = chars.next() else {
                    return Err("unclosed variable expansion".into());
                };
                match next {
                    '{' => {
                        let mut name = String::new();
                        let mut closed = false;
                        for (_, ch) in chars.by_ref() {
                            if ch == '}' {
                                closed = true;
                                break;
                            }
                            name.push(ch);
                        }
                        if !closed {
                            return Err("unclosed variable expansion".into());
                        }
                        if !valid_variable_name(&name) {
                            return Err(format!("invalid variable expansion: ${{{name}}}"));
                        }
                    }
                    '(' => return Err("command substitution is not supported".into()),
                    _ => return Err(format!("unsupported dollar syntax: ${next}")),
                }
            }
            '`' => return Err("command substitution is not supported".into()),
            _ => {}
        }
    }
    Ok(())
}

pub fn expand_vars(input: &str, vars: &BTreeMap<String, String>) -> Result<String, String> {
    validate_expand_syntax(input)?;
    let mut output = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '$' {
            output.push(ch);
            continue;
        }
        if chars.next() != Some('{') {
            return Err("unsupported dollar syntax".into());
        }
        let mut name = String::new();
        loop {
            match chars.next() {
                Some('}') => break,
                Some(ch) => name.push(ch),
                None => return Err("unclosed variable expansion".into()),
            }
        }
        let value = vars
            .get(&name)
            .cloned()
            .or_else(|| std::env::var(&name).ok())
            .unwrap_or_default();
        output.push_str(&value);
    }
    Ok(output)
}

fn resolve_icon(app_dir: &Path, icon: Option<&str>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(icon) = icon {
        if icon.starts_with('/') || icon.contains("..") {
            return None;
        }
        let path = app_dir.join(icon);
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("png") || ext.eq_ignore_ascii_case("svg"))
            .unwrap_or(false)
        {
            candidates.push(path);
        }
    }
    candidates.push(app_dir.join("icon.png"));
    candidates.push(app_dir.join("icon.svg"));
    candidates.into_iter().find(|path| path.is_file())
}

type ParsedManifest = (
    String,
    Vec<String>,
    BTreeMap<String, String>,
    Option<PathBuf>,
    Option<String>,
);

fn parse_app_manifest(app_dir: &Path) -> Option<ParsedManifest> {
    let contents = fs::read_to_string(app_dir.join("app.toml")).ok()?;
    let manifest: AppManifest = toml::from_str(&contents).ok()?;
    let name = manifest.name.trim();
    let version = manifest.version.trim();
    if name.is_empty() || version.is_empty() {
        return None;
    }
    let argv = match manifest.command {
        CommandField::Array(argv) => argv,
        CommandField::Text(text) => split_command_line(&text)?,
    };
    if argv.is_empty()
        || argv.iter().any(|arg| arg.is_empty())
        || argv.iter().any(|arg| validate_expand_syntax(arg).is_err())
        || manifest
            .env
            .values()
            .any(|value| validate_expand_syntax(value).is_err())
    {
        return None;
    }
    let color = manifest.color.filter(|color| valid_tile_color(color));
    let icon_path = resolve_icon(app_dir, manifest.icon.as_deref());
    Some((name.to_string(), argv, manifest.env, icon_path, color))
}

fn valid_tile_color(color: &str) -> bool {
    color.starts_with('#')
        && (color.len() == 7 || color.len() == 9)
        && color[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

pub fn default_apps_dirs() -> [&'static Path; 2] {
    [Path::new(USER_APPS_DIR), Path::new(SYSTEM_APPS_DIR)]
}

pub fn scan_apps_dirs(roots: &[&Path]) -> Vec<Tile> {
    let mut tiles = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() || entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let app_dir = entry.path();
            let id = entry.file_name().to_string_lossy().into_owned();
            if seen.contains(&id) {
                continue;
            }
            let Some((name, argv, env, icon_path, color)) = parse_app_manifest(&app_dir) else {
                eprintln!(
                    "skipping app {}: missing or invalid app.toml",
                    app_dir.display()
                );
                continue;
            };
            let icon = icon_path
                .as_ref()
                .and_then(|path| path.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| name.chars().next().unwrap_or('?').to_string());
            seen.insert(id.clone());
            tiles.push(Tile {
                id,
                label: name,
                icon,
                color: color.unwrap_or_else(|| "#315c9b".into()),
                kind: TileKind::App,
                action: TileAction::Launch { argv, env, app_dir },
                icon_path,
            });
        }
    }
    tiles.sort_by(|a, b| (a.label.to_lowercase(), &a.id).cmp(&(b.label.to_lowercase(), &b.id)));
    tiles
}

pub fn scan_apps_dir(root: &Path) -> Vec<Tile> {
    scan_apps_dirs(&[root])
}

pub fn build_tiles(builtin: Vec<Tile>, apps_roots: &[&Path]) -> Vec<Tile> {
    let mut tiles = builtin;
    tiles.extend(scan_apps_dirs(apps_roots));
    tiles
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

pub fn move_focus(index: usize, count: usize, columns: usize, direction: Direction) -> usize {
    if count == 0 || columns == 0 {
        return 0;
    }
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
    match connected {
        Some(true) => "Connected",
        Some(false) => "Disconnected",
        None => "Unknown",
    }
}

pub fn hidden_file_path(data_root: &Path) -> PathBuf {
    data_root.join("hidden.toml")
}

pub fn load_hidden(path: &Path) -> HashSet<String> {
    #[derive(Deserialize)]
    struct HiddenFile {
        #[serde(default)]
        hidden: Vec<String>,
    }
    fs::read_to_string(path)
        .ok()
        .and_then(|contents| toml::from_str::<HiddenFile>(&contents).ok())
        .map(|file| file.hidden.into_iter().collect())
        .unwrap_or_default()
}

pub fn save_hidden(path: &Path, hidden: &HashSet<String>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut ids: Vec<&String> = hidden.iter().collect();
    ids.sort();
    #[derive(Serialize)]
    struct HiddenFile<'a> {
        hidden: Vec<&'a String>,
    }
    let contents = toml::to_string(&HiddenFile { hidden: ids }).map_err(|error| error.to_string())?;
    fs::write(path, contents).map_err(|error| error.to_string())
}

pub fn filter_hidden(tiles: Vec<Tile>, hidden: &HashSet<String>) -> Vec<Tile> {
    tiles
        .into_iter()
        .filter(|tile| !hidden.contains(&tile.id))
        .collect()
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

    fn write_app(dir: &Path, manifest: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("app.toml"), manifest).unwrap();
    }

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "albox-launcher-apps-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn app(&self, id: &str, manifest: &str) -> PathBuf {
            let dir = self.root.join(id);
            write_app(&dir, manifest);
            dir
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn manifest(name: &str, command: &str, extra: &str) -> String {
        format!(
            "name = \"{}\"\nversion = \"1\"\ncommand = {}\n{}",
            name, command, extra
        )
    }

    #[test]
    fn parses_valid_tile_data() {
        let tiles = load_tiles(VALID);
        assert_eq!(tiles[0].id, "demo");
        assert_eq!(tiles[0].action, TileAction::Builtin);
    }

    #[test]
    fn invalid_or_empty_data_uses_safe_fallback() {
        assert_eq!(load_tiles("[[tiles]]\nid='broken'")[0].id, "video");
        assert_eq!(
            load_tiles("[[tiles]]\nid=' '\nlabel='x'\nicon='x'\ncolor='#123456'\nkind='app'")[0].id,
            "video"
        );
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
    fn six_column_grid_wraps_rows() {
        assert_eq!(move_focus(0, 12, 6, Direction::Right), 1);
        assert_eq!(move_focus(5, 12, 6, Direction::Right), 5);
        assert_eq!(move_focus(5, 12, 6, Direction::Down), 11);
        assert_eq!(move_focus(7, 12, 6, Direction::Up), 1);
        assert_eq!(move_focus(0, 12, 6, Direction::Left), 0);
    }

    #[test]
    fn activation_and_status_fallback_are_visible() {
        assert_eq!(
            activation_message(&default_tiles()[0]),
            "Video — Not installed yet"
        );
        assert_eq!(network_status(None), "Unknown");
        assert_eq!(network_status(Some(true)), "Connected");
        assert_eq!(network_status(Some(false)), "Disconnected");
    }

    #[test]
    fn shlex_string_command_is_split() {
        assert_eq!(
            split_command_line("/usr/bin/app --label 'hello world' x\\ y"),
            Some(vec![
                "/usr/bin/app".into(),
                "--label".into(),
                "hello world".into(),
                "x y".into()
            ])
        );
        assert_eq!(split_command_line("'unterminated"), None);
    }

    #[test]
    fn scanner_uses_explicit_icon_and_fallbacks() {
        let fixture = Fixture::new();
        let explicit = fixture.app(
            "explicit",
            &manifest("Zeta", "[\"run\"]", "icon = \"assets/z.png\"\n"),
        );
        fs::create_dir_all(explicit.join("assets")).unwrap();
        fs::write(explicit.join("assets/z.png"), b"png").unwrap();
        let png = fixture.app("png", &manifest("Alpha", "[\"run\"]", ""));
        fs::write(png.join("icon.png"), b"png").unwrap();
        let svg = fixture.app("svg", &manifest("Beta", "[\"run\"]", ""));
        fs::write(svg.join("icon.svg"), b"<svg/>").unwrap();
        fixture.app("plain", &manifest("Gamma", "[\"run\"]", ""));

        let tiles = scan_apps_dir(&fixture.root);
        assert_eq!(
            tiles
                .iter()
                .map(|tile| tile.label.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Beta", "Gamma", "Zeta"]
        );
        assert_eq!(
            tiles[0].icon_path.as_deref(),
            Some(png.join("icon.png").as_path())
        );
        assert_eq!(
            tiles[1].icon_path.as_deref(),
            Some(svg.join("icon.svg").as_path())
        );
        assert_eq!(tiles[2].icon, "G");
        assert_eq!(tiles[2].icon_path, None);
        assert_eq!(
            tiles[3].icon_path.as_deref(),
            Some(explicit.join("assets/z.png").as_path())
        );
        assert_eq!(tiles[2].color, "#315c9b");
        assert_eq!(
            tiles[0].action,
            TileAction::Launch {
                argv: vec!["run".into()],
                env: BTreeMap::new(),
                app_dir: png
            }
        );
    }

    #[test]
    fn scanner_skips_broken_manifests_and_hides_dot_entries() {
        let fixture = Fixture::new();
        fs::write(fixture.root.join("app.toml"), b"not a dir").unwrap();
        write_app(
            &fixture.root.join(".hidden"),
            &manifest("Hidden", "[\"run\"]", ""),
        );
        fixture.app("no-manifest", "name = \"No manifest\"\n");
        fixture.app(
            "broken",
            "name = \"Broken\"\nversion = \"1\"\ncommand = ['\"unterminated\n",
        );
        fixture.app("blank", &manifest("  ", "[\"run\"]", ""));
        fixture.app(
            "bad-command-syntax",
            &manifest("Bad", "[\"$(touch /tmp/pwned)\"]", ""),
        );
        fixture.app(
            "bad-env-syntax",
            &manifest("BadEnv", "[\"run\"]", "[env]\nX = \"`id`\"\n"),
        );
        fixture.app(
            "good",
            &manifest("Good", "\"/bin/app --flag\"", "color = \"#abcdef\"\n[env]\nLD_LIBRARY_PATH = \"${APP_DIR}/lib:${LD_LIBRARY_PATH}\"\n"),
        );

        let tiles = scan_apps_dir(&fixture.root);
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].label, "Good");
        assert_eq!(tiles[0].color, "#abcdef");
        assert_eq!(
            tiles[0].action,
            TileAction::Launch {
                argv: vec!["/bin/app".into(), "--flag".into()],
                env: BTreeMap::from([(
                    "LD_LIBRARY_PATH".into(),
                    "${APP_DIR}/lib:${LD_LIBRARY_PATH}".into()
                )]),
                app_dir: fixture.root.join("good"),
            }
        );
    }

    #[test]
    fn scanner_handles_empty_and_missing_root() {
        let fixture = Fixture::new();
        assert!(scan_apps_dir(&fixture.root).is_empty());
        assert!(scan_apps_dir(&fixture.root.join("missing")).is_empty());
        assert_eq!(build_tiles(default_tiles(), &[&fixture.root]).len(), 3);
    }

    #[test]
    fn user_apps_are_appended_after_builtins() {
        let fixture = Fixture::new();
        fixture.app("user", &manifest("User App", "[\"run\"]", ""));
        let builtin = load_tiles(&fs::read_to_string("data/tiles.toml").unwrap_or_default());
        let tiles = build_tiles(builtin.clone(), &[&fixture.root]);
        assert_eq!(tiles.len(), builtin.len() + 1);
        assert_eq!(tiles[..builtin.len()], builtin[..]);
        assert_eq!(tiles.last().unwrap().label, "User App");
    }

    #[test]
    fn expansion_accepts_literals_and_rejects_shell_syntax() {
        let vars = BTreeMap::from([("ALBOX_APP_DIR".into(), "/usr/apps/demo".into())]);
        assert_eq!(
            expand_vars("${ALBOX_APP_DIR}/bin --flag", &vars).unwrap(),
            "/usr/apps/demo/bin --flag"
        );
        assert_eq!(expand_vars("${MISSING}", &vars).unwrap(), "");
        for input in ["$(id)", "`id`", "$VAR", "${}", "${A:-B}", "${A B}", "${A"] {
            assert!(
                validate_expand_syntax(input).is_err(),
                "{input} should be refused"
            );
            assert!(
                expand_vars(input, &vars).is_err(),
                "{input} should be refused"
            );
        }
    }

    #[test]
    fn hidden_list_round_trips_and_filters_tiles() {
        let fixture = Fixture::new();
        let path = hidden_file_path(&fixture.root);
        assert_eq!(path, fixture.root.join("hidden.toml"));
        assert!(load_hidden(&path).is_empty());

        let hidden = HashSet::from(["video".to_string(), "quoted\"id".to_string()]);
        save_hidden(&path, &hidden).unwrap();
        assert_eq!(load_hidden(&path), hidden);
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.starts_with("hidden = ["), "{contents}");

        let tiles = vec![
            default_tiles()[0].clone(),
            default_tiles()[1].clone(),
            Tile {
                id: "quoted\"id".into(),
                ..default_tiles()[0].clone()
            },
        ];
        let visible = filter_hidden(tiles, &load_hidden(&path));
        assert_eq!(
            visible.iter().map(|tile| tile.id.as_str()).collect::<Vec<_>>(),
            ["music"]
        );
    }

    #[test]
    fn duplicate_ids_use_first_valid_root_and_sort_by_label() {
        let fixture = Fixture::new();
        let system = fixture.root.join("system");
        let user = fixture.root.join("user");
        fs::create_dir_all(&system).unwrap();
        fs::create_dir_all(&user).unwrap();
        write_app(
            &system.join("demo"),
            &manifest("System", "[\"system-bin\"]", ""),
        );
        write_app(
            &user.join("demo"),
            &manifest("User", "[\"${APP_DIR}/user-bin\"]", ""),
        );
        write_app(&system.join("extra"), &manifest("Extra", "[\"x\"]", ""));

        let tiles = scan_apps_dirs(&[&user, &system]);
        assert_eq!(
            tiles
                .iter()
                .map(|tile| tile.label.as_str())
                .collect::<Vec<_>>(),
            ["Extra", "User"]
        );
        let TileAction::Launch { argv, app_dir, .. } = &tiles[1].action else {
            panic!("user app should be launchable");
        };
        assert_eq!(argv, &["${APP_DIR}/user-bin"]);
        assert_eq!(app_dir, &user.join("demo"));
    }
}
