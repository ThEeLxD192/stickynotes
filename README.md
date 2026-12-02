# stickynotes

Notas con texto e imágenes para Hyprland, en Rust con egui, dibujado directo
sobre Wayland (sin winit), así que también puede usar layer-shell para fijar
notas en el escritorio.

## Uso

```sh
cargo build --release
install -Dm755 target/release/stickynotes ~/.local/bin/stickynotes
```

```sh
stickynotes                # abre la ventana de notas
stickynotes new            # crea una nota y la abre
stickynotes open <id>      # abre la nota <id> (el nombre del archivo sin .md)
stickynotes list --json    # lista las notas: [{id, title, modified}]
stickynotes --font-lab     # abre la prueba de fuentes
```

Solo corre una ventana: si ya está abierta, `stickynotes`, `new` y `open`
le pasan el comando por `$XDG_RUNTIME_DIR/stickynotes.sock` en vez de abrir
otra. Así la usa la barra de Quickshell (píldora de notas, y
`qs ipc call notes toggle` para un atajo).

El texto se escribe en markdown y se ve con estilo al vuelo (títulos,
**negritas**, *cursivas*, `código`, listas, tareas `- [ ]`, citas, enlaces);
los símbolos quedan atenuados.

Imágenes:

- `Ctrl+V` con una imagen copiada (captura, navegador) o con imágenes
  copiadas en el gestor de archivos la pega donde está el cursor.
- Arrastrar imágenes desde el gestor de archivos las suelta donde apunta el
  cursor del ratón.
- Arrastrar una imagen la mueve a otro lugar de la nota.
- La manija de la esquina inferior derecha cambia su tamaño. El ancho se
  guarda como en Obsidian (`![|300](archivo.png)`); clic derecho → "Tamaño
  original" lo quita.
- Clic en una imagen la selecciona: `Supr`/`Backspace` la quita, `Ctrl+C` la
  copia, las flechas o `Enter` vuelven al texto. Clic derecho: copiar, abrir
  o quitar.
- Las flechas, `Backspace` y `Supr` en el borde de un bloque de texto pasan a
  la imagen de al lado.

Atajos: `Ctrl+N` nueva nota, `Ctrl+S` guardar ya (de todos modos se guarda
solo 0.8 s después de dejar de escribir).

La ventana usa el app id `stickynotes` para las reglas de Hyprland, por
ejemplo para que abra flotante:

```lua
hl.window_rule({
    name  = "stickynotes",
    match = { class = "^stickynotes$" },
    float = true, size = "960 640", center = true,
})
```

## Dónde quedan las notas

`$XDG_DATA_HOME/stickynotes/notes/<id>.md` (normalmente
`~/.local/share/stickynotes/notes/`). Son markdown normal: la carpeta se puede
abrir como vault de Obsidian o sincronizar con Syncthing o git. Las imágenes
se copian a `notes/attachments/<id>/` y la nota las enlaza con
`![](attachments/<id>/archivo.png)`. Las notas borradas (con sus imágenes) van
a `notes/.trash/`.

## Colores

Toma la paleta que `set-wallpaper.sh` (config de Quickshell) escribe en
`$XDG_STATE_HOME/wallpaper-theme/colors.json` y se actualiza sola al cambiar
de wallpaper.

## Código

- `src/wayland/`: backend Wayland (smithay-client-toolkit + wgpu), adaptado de
  [wayapp](https://github.com/Ciantic/wayapp) 0.4.1, MIT
  (`third_party/wayapp-LICENSE.txt`).
- `src/store.rs`: notas e imágenes en disco.
- `src/doc.rs`: la nota como bloques de texto e imagen, y su markdown.
- `src/editor.rs`: el editor por bloques.
- `src/markdown.rs`: estilo markdown al vuelo.
- `src/images.rs`, `src/clipboard.rs`: carga de imágenes y portapapeles de
  imágenes (`wl-paste`/`wl-copy`). El texto se copia y pega por el mismo
  `wl_data_device` que recibe los archivos arrastrados: el compositor entrega
  el arrastre a uno solo por cliente.
- `src/ipc.rs`: instancia única y comandos desde otra invocación.
- `src/theme.rs`: colores del wallpaper.
- `src/fonts.rs`: fuentes del sistema y variantes de la prueba de fuentes.
- `src/ui.rs`: la ventana.
