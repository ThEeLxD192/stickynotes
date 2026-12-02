# stickynotes

Notas con texto e imágenes para Hyprland, en Rust con egui, dibujado directo
sobre Wayland (sin winit), así que también puede usar layer-shell para fijar
notas en el escritorio.

## Uso

```sh
cargo run --release            # abre la ventana de notas
cargo run --release -- --font-lab   # abre directo en la prueba de fuentes
```

Atajos: `Ctrl+N` nueva nota, `Ctrl+S` guardar ya (de todos modos se guarda
solo 0.8 s después de dejar de escribir).

La ventana usa el app id `stickynotes` para las reglas de Hyprland.

## Dónde quedan las notas

`$XDG_DATA_HOME/stickynotes/notes/<id>.md` (normalmente
`~/.local/share/stickynotes/notes/`). Son markdown normal: la carpeta se puede
abrir como vault de Obsidian o sincronizar con Syncthing o git. Las notas
borradas van a `notes/.trash/`.

## Colores

Toma la paleta que `set-wallpaper.sh` (config de Quickshell) escribe en
`$XDG_STATE_HOME/wallpaper-theme/colors.json` y se actualiza sola al cambiar
de wallpaper.

## Código

- `src/wayland/`: backend Wayland (smithay-client-toolkit + wgpu), adaptado de
  [wayapp](https://github.com/Ciantic/wayapp) 0.4.1, MIT
  (`third_party/wayapp-LICENSE.txt`).
- `src/store.rs`: notas en disco.
- `src/theme.rs`: colores del wallpaper.
- `src/fonts.rs`: fuentes del sistema y variantes de la prueba de fuentes.
- `src/ui.rs`: la ventana.
