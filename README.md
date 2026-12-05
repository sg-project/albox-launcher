# Albox Launcher

A small fullscreen TV home screen written in Rust and Slint for Albox Linux. It
uses the `linuxsgc` Slint backend to display through simple-graphics-controller.
The initial screen contains configurable placeholder tiles, a local clock, and
a network status placeholder. It does not discover or launch applications.

## Build

The project pins the Slint fork and revision used by the Albox SGC backend.
Build with a Rust toolchain and network access for the initial dependency fetch:

```sh
cargo test --locked
cargo check --locked
```

The target image should install `tiles.toml` at
`/usr/share/albox-launcher/tiles.toml`. During local development the app also
looks for `data/tiles.toml` in its working directory. Missing or invalid data
uses built-in defaults.

## Tile data

`tiles.toml` contains a non-empty `[[tiles]]` array. Each entry has a unique
display `id`, `label`, `icon`, hexadecimal `color` (`#RRGGBB` or `#RRGGBBAA`),
and a `kind` of `app` or `settings`:

```toml
[[tiles]]
id = "video"
label = "Video"
icon = "▶"
color = "#315c9b"
kind = "app"
```

Use arrow keys or a D-pad to move focus, Enter/OK to show placeholder feedback,
and Escape/Backspace to dismiss it. A tile row has four columns; focus stops at
the grid edges. Clock and network indicators are read-only; network state is
reported as unknown until a source is provided.
